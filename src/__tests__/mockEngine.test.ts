import { describe, expect, it } from 'vitest';
import { MockIpc } from '../lib/mockIpc';
import type { BudgetMonthSummary, CategoryMonthSummary } from '../types';

async function setupCats(ipc: MockIpc, bid: string) {
  const tree = await ipc.listCategoryTree(bid);
  const inc = tree.categories.find((c) => c.isIncome === 1)!;
  const groc = tree.categories.find((c) => c.name === 'Groceries')!;
  const dine = tree.categories.find((c) => c.name === 'Dining Out')!;
  return { inc, groc, dine };
}

function cat(s: BudgetMonthSummary, id: string): CategoryMonthSummary {
  return s.categories.find((c) => c.categoryId === id)!;
}

describe('MockIpc envelope engine golden parity (docs/ACCOUNTING.md §10)', () => {
  it('Example 1: income, allocations, cash spending, positive carryover', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const { inc, groc, dine } = await setupCats(ipc, bid);
    const chk = await ipc.createAccount({
      budgetId: bid,
      type: 'checking',
      name: 'Checking',
      startingBalanceMinor: 200000,
      startingBalanceDate: '2027-01-01',
    });
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-15', amountMinor: 350000, payeeName: 'Employer', categoryId: inc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-15', amountMinor: -12000, categoryId: groc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-15', amountMinor: -4000, categoryId: dine.id });
    await ipc.setAllocation(bid, '2027-01', groc.id, 40000);
    await ipc.setAllocation(bid, '2027-01', dine.id, 15000);
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-02-01', amountMinor: 350000, categoryId: inc.id });
    await ipc.setAllocation(bid, '2027-02', groc.id, 20000);
    await ipc.setAllocation(bid, '2027-02', dine.id, 10000);

    const jan = await ipc.getBudgetMonth(bid, '2027-01');
    expect(jan.cashInMinor).toBe(550000);
    expect(jan.budgetedTotalMinor).toBe(55000);
    expect(jan.rtaMinor).toBe(495000);
    expect(cat(jan, groc.id).availableMinor).toBe(28000);
    expect(cat(jan, dine.id).availableMinor).toBe(11000);
    expect(jan.cashTotalMinor).toBe(534000);
    expect(jan.masterIdentityOk).toBe(true);

    const feb = await ipc.getBudgetMonth(bid, '2027-02');
    expect(feb.rtaMinor).toBe(815000);
    expect(cat(feb, groc.id).carryInMinor).toBe(28000);
    expect(cat(feb, groc.id).availableMinor).toBe(48000);
    expect(cat(feb, dine.id).availableMinor).toBe(21000);
    expect(feb.cashTotalMinor).toBe(884000);
    expect(feb.masterIdentityOk).toBe(true);
  });

  it('Example 2 & 3: CC purchases, refunds, partial card payments', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const { groc, dine } = await setupCats(ipc, bid);
    const chk = await ipc.createAccount({ budgetId: bid, type: 'checking', name: 'Checking', startingBalanceMinor: 100000, startingBalanceDate: '2027-01-01' });
    const cc = await ipc.createAccount({ budgetId: bid, type: 'credit_card', name: 'Card', startingBalanceMinor: 0, startingBalanceDate: '2027-01-01' });
    const ccpay = (await ipc.listCategoryTree(bid)).categories.find((c) => c.isCreditCardPayment === 1 && c.accountId === cc.id)!;

    await ipc.setAllocation(bid, '2027-01', groc.id, 20000);
    await ipc.setAllocation(bid, '2027-01', dine.id, 10000);
    await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-01-10', amountMinor: -6000, categoryId: groc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-01-11', amountMinor: -4000, categoryId: dine.id });
    await ipc.createTransfer({ budgetId: bid, fromAccountId: chk.id, toAccountId: cc.id, amountMinor: 7000, postedDate: '2027-01-20' });

    const s2 = await ipc.getBudgetMonth(bid, '2027-01');
    expect(cat(s2, ccpay.id).activityMinor).toBe(3000);
    expect(s2.rtaMinor).toBe(70000);
    expect(cat(s2, groc.id).availableMinor).toBe(14000);
    expect(cat(s2, dine.id).availableMinor).toBe(6000);
    expect(s2.cashTotalMinor).toBe(93000);
    expect(s2.masterIdentityOk).toBe(true);
  });

  it('Example 4 & 5: cash overspending under Policy A vs Policy B', async () => {
    for (const [policy, febRta, febDineAvail] of [
      ['subtract-from-next-month-to-budget', 82000, 0],
      ['rollover-negative', 85000, -3000],
    ] as const) {
      const ipc = new MockIpc();
      const bid = (await ipc.listBudgets())[0].id;
      if (policy === 'rollover-negative') {
        await ipc.setOverspendingPolicy(bid, policy, '2026-12');
      }
      const { inc, groc, dine } = await setupCats(ipc, bid);
      const chk = await ipc.createAccount({ budgetId: bid, type: 'checking', name: 'Checking', startingBalanceMinor: 50000, startingBalanceDate: '2027-01-01' });
      await ipc.setAllocation(bid, '2027-01', dine.id, 5000);
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-10', amountMinor: -8000, categoryId: dine.id });
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-02-01', amountMinor: 60000, categoryId: inc.id });
      await ipc.setAllocation(bid, '2027-02', groc.id, 20000);

      const jan = await ipc.getBudgetMonth(bid, '2027-01');
      expect(jan.rtaMinor).toBe(45000);
      expect(cat(jan, dine.id).availableMinor).toBe(-3000);
      expect(jan.cashTotalMinor).toBe(42000);

      const feb = await ipc.getBudgetMonth(bid, '2027-02');
      expect(feb.rtaMinor).toBe(febRta);
      expect(cat(feb, dine.id).availableMinor).toBe(febDineAvail);
      expect(feb.cashTotalMinor).toBe(102000);
      expect(feb.masterIdentityOk).toBe(true);
    }
  });

  it('Example 3: CC return and cash refund restore envelopes rather than income', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const { groc } = await setupCats(ipc, bid);
    const chk = await ipc.createAccount({ budgetId: bid, type: 'checking', name: 'Checking', startingBalanceMinor: 100000, startingBalanceDate: '2027-01-01' });
    const cc = await ipc.createAccount({ budgetId: bid, type: 'credit_card', name: 'Card', startingBalanceMinor: 0, startingBalanceDate: '2027-01-01' });
    const ccpay = (await ipc.listCategoryTree(bid)).categories.find((c) => c.isCreditCardPayment === 1 && c.accountId === cc.id)!;

    await ipc.setAllocation(bid, '2027-01', groc.id, 20000);
    await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-01-05', amountMinor: -6000, categoryId: groc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-01-08', amountMinor: 1500, categoryId: groc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-10', amountMinor: -5000, categoryId: groc.id });
    await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-01-12', amountMinor: 2000, categoryId: groc.id });

    const s = await ipc.getBudgetMonth(bid, '2027-01');
    expect(cat(s, groc.id).activityMinor).toBe(-7500);
    expect(cat(s, ccpay.id).activityMinor).toBe(4500);
    expect(s.cashInMinor).toBe(100000);
    expect(s.rtaMinor).toBe(80000);
    expect(cat(s, groc.id).availableMinor).toBe(12500);
    expect(cat(s, ccpay.id).availableMinor).toBe(4500);
    expect(s.cashTotalMinor).toBe(97000);
    expect(s.masterIdentityOk).toBe(true);
  });

  it('Example 6: March->April with CC, holds, transfers, off-budget inflow (both policies)', async () => {
    for (const [policy, aprRta, aprDine] of [
      ['subtract-from-next-month-to-budget', 734500, 0],
      ['rollover-negative', 740000, -5500],
    ] as const) {
      const ipc = new MockIpc();
      const bid = (await ipc.listBudgets())[0].id;
      await ipc.setOverspendingPolicy(bid, policy, '2027-02');
      const { inc, groc, dine } = await setupCats(ipc, bid);
      const chk = await ipc.createAccount({ budgetId: bid, type: 'checking', name: 'Checking', startingBalanceMinor: 200000, startingBalanceDate: '2027-03-01' });
      const sav = await ipc.createAccount({ budgetId: bid, type: 'savings', name: 'Savings', startingBalanceMinor: 50000, startingBalanceDate: '2027-03-01' });
      const cc = await ipc.createAccount({ budgetId: bid, type: 'credit_card', name: 'Card', startingBalanceMinor: -20000, startingBalanceDate: '2027-03-01' });
      const off = await ipc.createAccount({ budgetId: bid, type: 'checking', name: 'External', startingBalanceMinor: 0, startingBalanceDate: '2027-03-01', includeInBudget: false });
      const ccpay = (await ipc.listCategoryTree(bid)).categories.find((c) => c.isCreditCardPayment === 1 && c.accountId === cc.id)!;

      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-03-05', amountMinor: 300000, categoryId: inc.id });
      await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-03-06', amountMinor: -12000, categoryId: groc.id });
      await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-03-07', amountMinor: 3000, categoryId: groc.id });
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-03-08', amountMinor: -9000, categoryId: dine.id });
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-03-09', amountMinor: -6500, categoryId: dine.id });
      await ipc.createTransfer({ budgetId: bid, fromAccountId: chk.id, toAccountId: cc.id, amountMinor: 18000, postedDate: '2027-03-10' });
      await ipc.createTransfer({ budgetId: bid, fromAccountId: chk.id, toAccountId: sav.id, amountMinor: 10000, postedDate: '2027-03-10' });
      await ipc.createTransfer({ budgetId: bid, fromAccountId: off.id, toAccountId: chk.id, amountMinor: 15000, postedDate: '2027-03-11', categoryId: inc.id });
      await ipc.setAllocation(bid, '2027-03', groc.id, 30000);
      await ipc.setAllocation(bid, '2027-03', dine.id, 10000);
      await ipc.setAllocation(bid, '2027-03', ccpay.id, 20000);
      await ipc.setHold(bid, '2027-03', 40000);

      // April events
      await ipc.createTransaction({ budgetId: bid, accountId: chk.id, postedDate: '2027-04-01', amountMinor: 300000, categoryId: inc.id });
      await ipc.createTransaction({ budgetId: bid, accountId: cc.id, postedDate: '2027-04-03', amountMinor: -5000, categoryId: groc.id });
      await ipc.createTransfer({ budgetId: bid, fromAccountId: chk.id, toAccountId: cc.id, amountMinor: 6000, postedDate: '2027-04-05' });
      await ipc.setAllocation(bid, '2027-04', groc.id, 40000);
      await ipc.holdForNextMonth(bid, '2027-04', -15000);

      const mar = await ipc.getBudgetMonth(bid, '2027-03');
      expect(mar.cashInMinor).toBe(565000);
      expect(mar.rtaMinor).toBe(465000);
      expect(mar.heldMinor).toBe(40000);
      expect(cat(mar, groc.id).availableMinor).toBe(21000);
      expect(cat(mar, dine.id).availableMinor).toBe(-5500);
      expect(cat(mar, ccpay.id).availableMinor).toBe(11000);
      expect(mar.cashTotalMinor).toBe(531500);
      expect(mar.masterIdentityOk).toBe(true);

      const apr = await ipc.getBudgetMonth(bid, '2027-04');
      expect(apr.cashInMinor).toBe(300000);
      expect(apr.rtaMinor).toBe(aprRta);
      expect(apr.heldMinor).toBe(25000);
      expect(apr.priorOverspendDeductionMinor).toBe(policy === 'subtract-from-next-month-to-budget' ? 5500 : 0);
      expect(cat(apr, groc.id).availableMinor).toBe(56000);
      expect(cat(apr, dine.id).availableMinor).toBe(aprDine);
      expect(cat(apr, ccpay.id).availableMinor).toBe(10000);
      expect(apr.cashTotalMinor).toBe(825500);
      expect(apr.masterIdentityOk).toBe(true);
    }
  });
});
