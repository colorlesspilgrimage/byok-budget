import { describe, expect, it } from 'vitest';
import { MockIpc } from '../lib/mockIpc';

describe('MockIpc floor, hold inheritance, prospective policy, and undo', () => {
  async function seedBudget() {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const tree = await ipc.listCategoryTree(bid);
    const inc = tree.categories.find((c) => c.isIncome === 1)!;
    const groc = tree.categories.find((c) => c.name === 'Groceries')!;
    const dine = tree.categories.find((c) => c.name === 'Dining Out')!;
    const chk = await ipc.createAccount({
      budgetId: bid,
      type: 'checking',
      name: 'Checking',
      startingBalanceMinor: 100000,
      startingBalanceDate: '2027-01-01',
    });
    return { ipc, bid, inc, groc, dine, chk };
  }

  it('enforces §7 RTA and Available floors and rolls back failed ops cleanly', async () => {
    const { ipc, bid, groc, dine, chk } = await seedBudget();
    const m0 = await ipc.getBudgetMonth(bid, '2027-01');
    expect(m0.rtaMinor).toBe(100000);

    await ipc.setAllocation(bid, '2027-01', groc.id, 60000);
    await ipc.setAllocation(bid, '2027-01', dine.id, 40000);
    const full = await ipc.getBudgetMonth(bid, '2027-01');
    expect(full.rtaMinor).toBe(0);

    // Cannot assign more than positive RTA when RTA is 0 and non-negative before.
    await expect(ipc.setAllocation(bid, '2027-01', groc.id, 70000)).rejects.toThrow(/Ready to Assign/i);
    // Failed op must not leave partial state or increment revision/batches.
    const afterFailed = await ipc.getBudgetMonth(bid, '2027-01');
    expect(afterFailed.budgetedTotalMinor).toBe(100000);
    const batchesBefore = await ipc.listChangeBatches(bid);

    // Overspend dine in cash to -5000, then try to lower its budgeted further.
    await ipc.createTransaction({
      budgetId: bid,
      accountId: chk.id,
      postedDate: '2027-01-10',
      amountMinor: -45000,
      categoryId: dine.id,
    });
    const ov = await ipc.getBudgetMonth(bid, '2027-01');
    expect(ov.categories.find((c) => c.categoryId === dine.id)!.availableMinor).toBe(-5000);
    // Available_before is -5000 -> min allowed -5000; budget drop by 1 breaks floor.
    await expect(
      ipc.setAllocation(bid, '2027-01', dine.id, 39999),
    ).rejects.toThrow();
    expect((await ipc.listChangeBatches(bid)).length).toBe(batchesBefore.length + 1);
    expect(ov.masterIdentityOk).toBe(true);
  });

  it('inherits held reserve dynamically and applies policy changes prospectively from M+1', async () => {
    const { ipc, bid, inc, chk } = await seedBudget();
    await ipc.createTransaction({
      budgetId: bid,
      accountId: chk.id,
      postedDate: '2027-01-15',
      amountMinor: 50000,
      categoryId: inc.id,
    });
    await ipc.setHold(bid, '2027-01', 20000);
    // Feb has no explicit hold -> inherits 20000.
    expect((await ipc.getBudgetMonth(bid, '2027-02')).heldMinor).toBe(20000);

    // Policy change in 2027-01 is effective 2027-02, not 2027-01.
    const info = await ipc.setOverspendingPolicy(bid, 'rollover-negative', '2027-01');
    expect(info.overspendingPolicy).toBe('subtract-from-next-month-to-budget');
    expect(info.pendingOverspendingPolicy).toBe('rollover-negative');
    expect(info.pendingOverspendingPolicyMonth).toBe('2027-02');
    expect((await ipc.getBudgetMonth(bid, '2027-01')).overspendingPolicy).toBe(
      'subtract-from-next-month-to-budget',
    );
    expect((await ipc.getBudgetMonth(bid, '2027-02')).overspendingPolicy).toBe('rollover-negative');
    expect((await ipc.getBudgetMonth(bid, '2027-03')).overspendingPolicy).toBe('rollover-negative');
  });

  it('undoes batches exactly, bumps revision on mutations and undo, and detects conflicts', async () => {
    const { ipc, bid, groc, dine } = await seedBudget();
    const rev0 = await ipc.getBudgetRevision(bid);
    await ipc.setAllocation(bid, '2027-01', groc.id, 10000);
    const rev1 = await ipc.getBudgetRevision(bid);
    expect(rev1).toBeGreaterThan(rev0);

    await ipc.setAllocation(bid, '2027-01', groc.id, 25000);
    // Undo latest restores 10000.
    const undone = await ipc.undoChangeBatch(bid);
    expect(undone.description).toMatch(/budgeted/i);
    expect((await ipc.getBudgetMonth(bid, '2027-01')).categories.find((c) => c.categoryId === groc.id)!.budgetedMinor).toBe(10000);
    expect(await ipc.getBudgetRevision(bid)).toBe(rev1 + 2); // +1 for 25000 mutation, +1 for undo

    // Non-overlapping older batch undo works.
    await ipc.setAllocation(bid, '2027-01', dine.id, 5000);
    const batches = await ipc.listChangeBatches(bid);
    const dineBatch = batches.find((b) => !b.undoneAt && b.description.includes('budgeted'))!;
    await ipc.undoChangeBatch(bid, dineBatch.id);

    // Create two sequential edits to the SAME category, then attempt undoing the older one by id -> undo_conflict.
    await ipc.setAllocation(bid, '2027-02', groc.id, 5000);
    await ipc.setAllocation(bid, '2027-02', groc.id, 7000);
    const febBatches = (await ipc.listChangeBatches(bid)).filter(
      (b) => !b.undoneAt && b.description.includes('2027-02'),
    );
    expect(febBatches.length).toBeGreaterThanOrEqual(2);
    await expect(
      ipc.undoChangeBatch(bid, febBatches[febBatches.length - 1].id),
    ).rejects.toMatchObject({ code: 'undo_conflict' });
  });

  it('computes trailing 3-month average quick-fill and move money between envelopes', async () => {
    const { ipc, bid, chk, groc, dine } = await seedBudget();
    const baseMonth = '2027-06';
    // Create expenses in Mar, Apr, May (5000, 3000, 1000 -> sum 9000 -> avg (9000+1)/3 = 3000).
    for (const [m, amt] of [['2027-03', 5000], ['2027-04', 3000], ['2027-05', 1000]] as const) {
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: `${m}-05`, amountMinor: -amt, categoryId: groc.id });
    }
    await ipc.setHold(bid, '2027-01', 0);
    // Replenish RTA by adding income or clearing hold so trailing average budget (3000) fits RTA floor.
    const jan = await ipc.getBudgetMonth(bid, '2027-01');
    if (jan.rtaMinor < 3000) {
      await ipc.setHold(bid, '2027-01', 0);
    }
    // Make sure current RTA is >= 3000: starting balance 100000 covers expenses 9000, so RTA in June is >= 3000.
    const after = await ipc.quickFill(bid, baseMonth, 'trailing_3_month_average', [groc.id]);
    expect(after.categories.find((c) => c.categoryId === groc.id)!.budgetedMinor).toBe(3000);

    await ipc.setAllocation(bid, baseMonth, groc.id, 10000);
    await ipc.moveBudgetMoney(bid, baseMonth, groc.id, dine.id, 2500);
    const moved = await ipc.getBudgetMonth(bid, baseMonth);
    expect(moved.categories.find((c) => c.categoryId === groc.id)!.budgetedMinor).toBe(7500);
    expect(moved.categories.find((c) => c.categoryId === dine.id)!.budgetedMinor).toBe(2500);
    expect(moved.masterIdentityOk).toBe(true);

  });
});
