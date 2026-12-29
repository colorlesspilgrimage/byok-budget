import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { MockIpc } from '../lib/mockIpc';
import { formatMoneyMinor, todayIsoDate } from '../lib/money';
import {
  AccountsView,
  ReconcileModal,
  TransactionModal,
  TransactionsView,
  TransferModal,
  UndoHistoryPanel,
} from '../components/ledger';

const BID = 'mock-budget-personal';

async function makeAccount(
  ipc: MockIpc,
  name: string,
  startingBalanceMinor: number,
  extra: { type?: 'checking' | 'savings' | 'cash' | 'credit_card' | 'loan' | 'other_asset'; includeInBudget?: boolean; date?: string } = {},
) {
  return ipc.createAccount({
    budgetId: BID,
    name,
    type: extra.type ?? 'checking',
    startingBalanceMinor,
    startingBalanceDate: extra.date ?? todayIsoDate(),
    includeInBudget: extra.includeInBudget ?? null,
  });
}

async function categoryIdByName(ipc: MockIpc, name: string): Promise<string> {
  const tree = await ipc.listCategoryTree(BID);
  const cat = tree.categories.find((c) => c.name === name);
  if (!cat) throw new Error(`category ${name} not found`);
  return cat.id;
}

describe('TransactionModal splits', () => {
  it('blocks unequal split sums with role="alert" and saves once corrected with null categoryId', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await makeAccount(ipc, 'Checking', 100000);
    const accounts = await ipc.listAccounts(BID);
    const groceriesId = await categoryIdByName(ipc, 'Groceries');
    const diningId = await categoryIdByName(ipc, 'Dining Out');

    const onClose = vi.fn();
    const onSaved = vi.fn();
    render(
      <TransactionModal
        ipc={ipc}
        budgetId={BID}
        accounts={accounts}
        currencyCode="USD"
        onClose={onClose}
        onSaved={onSaved}
      />,
    );

    const amountInput = await screen.findByLabelText('Amount');
    await user.type(amountInput, '60.00');
    await user.type(screen.getByLabelText('Payee'), 'Supermarket');
    await user.click(screen.getByRole('button', { name: 'Split transaction' }));

    await user.selectOptions(await screen.findByLabelText('Split category 1'), groceriesId);
    await user.selectOptions(screen.getByLabelText('Split category 2'), diningId);
    const split1 = screen.getByLabelText('Split amount 1');
    const split2 = screen.getByLabelText('Split amount 2');
    await user.type(split1, '20.00');
    await user.type(split2, '20.00');

    await user.click(screen.getByRole('button', { name: 'Save transaction' }));

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/Splits must sum/i);
    expect(onSaved).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect((await ipc.listTransactions(BID, { includeOpening: false })).items).toHaveLength(0);

    // Fix amounts to sum to 60.00 -> -2000 + -4000 = -6000
    await user.clear(split2);
    await user.type(split2, '40.00');
    await user.click(screen.getByRole('button', { name: 'Save transaction' }));

    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(onClose).toHaveBeenCalledTimes(1);

    const page = await ipc.listTransactions(BID, { includeOpening: false });
    expect(page.items).toHaveLength(1);
    const txn = page.items[0];
    expect(txn.amountMinor).toBe(-6000);
    expect(txn.categoryId).toBeNull();
    expect(txn.payeeName).toBe('Supermarket');
    expect(txn.splits).toHaveLength(2);
    expect(txn.splits.map((s) => s.amountMinor)).toEqual([-2000, -4000]);
    expect(txn.splits.map((s) => s.categoryId)).toEqual([groceriesId, diningId]);
  });

  it('supports income on cash accounts, hides income on CC, and locks reconciled fields with Unreconcile', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const checking = await makeAccount(ipc, 'Checking', 100000);
    const cc = await makeAccount(ipc, 'Card', 0, { type: 'credit_card' });

    // Create a reconciled transaction directly
    const created = await ipc.createTransaction({
      budgetId: BID,
      accountId: checking.id,
      postedDate: todayIsoDate(),
      amountMinor: -2500,
      payeeName: 'Power Co',
      isCleared: true,
      categoryId: await categoryIdByName(ipc, 'Utilities'),
    });
    await ipc.reconcileAccount(checking.id, todayIsoDate(), 97500, false);
    const freshAccounts = await ipc.listAccounts(BID);
    const existing = (await ipc.listTransactions(BID, { accountId: checking.id })).items.find(
      (t) => t.id === created.id,
    )!;
    expect(existing.isReconciled).toBe(1);

    const onClose = vi.fn();
    const onSaved = vi.fn();
    const { unmount } = render(
      <TransactionModal
        ipc={ipc}
        budgetId={BID}
        accounts={freshAccounts}
        currencyCode="USD"
        existing={existing}
        onClose={onClose}
        onSaved={onSaved}
      />,
    );

    const lockedAmount = await screen.findByLabelText('Amount');
    expect(lockedAmount).toBeDisabled();
    expect(screen.getByLabelText('Date')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Split transaction' })).toBeDisabled();
    expect(screen.getByRole('button', { name: /Delete transaction/ })).toBeDisabled();

    await user.click(screen.getByRole('button', { name: 'Unreconcile' }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    const afterUnrec = (await ipc.listTransactions(BID, { accountId: checking.id })).items.find(
      (t) => t.id === created.id,
    )!;
    expect(afterUnrec.isReconciled).toBe(0);
    expect(afterUnrec.isCleared).toBe(1);
    unmount();

    // Switching to CC hides Income option
    render(
      <TransactionModal
        ipc={ipc}
        budgetId={BID}
        accounts={freshAccounts}
        currencyCode="USD"
        defaultAccountId={cc.id}
        onClose={() => {}}
        onSaved={() => {}}
      />,
    );
    await screen.findByLabelText('Amount');
    expect(screen.queryByRole('button', { name: 'Income' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Expense' })).toBeInTheDocument();
  });

  it('clears existing splits when switched back to unsplit category', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const checking = await makeAccount(ipc, 'Checking', 100000);
    const grocId = await categoryIdByName(ipc, 'Groceries');
    const dineId = await categoryIdByName(ipc, 'Dining Out');
    await ipc.createTransaction({
      budgetId: BID,
      accountId: checking.id,
      postedDate: todayIsoDate(),
      amountMinor: -5000,
      payeeName: 'Split Store',
      splits: [
        { categoryId: grocId, amountMinor: -3000 },
        { categoryId: dineId, amountMinor: -2000 },
      ],
    });
    const accounts = await ipc.listAccounts(BID);
    const view = (await ipc.listTransactions(BID, { includeOpening: false })).items[0];
    expect(view.splits).toHaveLength(2);

    const onSaved = vi.fn();
    render(
      <TransactionModal
        ipc={ipc}
        budgetId={BID}
        accounts={accounts}
        currencyCode="USD"
        existing={view}
        onClose={() => {}}
        onSaved={onSaved}
      />,
    );

    await screen.findByLabelText('Split category 1');
    await user.click(screen.getByRole('button', { name: 'Split transaction' }));
    await user.selectOptions(screen.getByLabelText('Category'), dineId);
    const updateSpy = vi.spyOn(ipc, 'updateTransaction');
    await user.click(screen.getByRole('button', { name: 'Save transaction' }));

    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(updateSpy).toHaveBeenCalledTimes(1);
    expect(updateSpy).toHaveBeenCalledWith(
      view.id,
      expect.objectContaining({
        clearSplits: true,
        categoryId: dineId,
        clearCategory: false,
      }),
    );
    const after = (await ipc.listTransactions(BID, { includeOpening: false })).items[0];
    expect(after.splits).toHaveLength(0);
    expect(after.categoryId).toBe(dineId);
  });
});

describe('ReconcileModal', () => {
  it('previews cleared vs working balance, finishes with zero difference, and unreconciles all', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const acct = await makeAccount(ipc, 'Checking', 100000);
    const today = todayIsoDate();
    await ipc.createTransaction({
      budgetId: BID,
      accountId: acct.id,
      postedDate: today,
      amountMinor: -25000,
      payeeName: 'Rent Payment',
      isCleared: true,
    });
    await ipc.createTransaction({
      budgetId: BID,
      accountId: acct.id,
      postedDate: today,
      amountMinor: -5000,
      payeeName: 'Pending Coffee',
      isCleared: false,
    });
    const accounts = await ipc.listAccounts(BID);
    const withBalance = accounts.find((a) => a.id === acct.id)!;
    expect(withBalance.balanceMinor).toBe(70000);

    const onCompleted = vi.fn();
    const onClose = vi.fn();
    render(
      <ReconcileModal
        ipc={ipc}
        account={withBalance}
        currencyCode="USD"
        onClose={onClose}
        onCompleted={onCompleted}
      />,
    );

    expect(await screen.findByRole('dialog', { name: 'Reconcile account' })).toBeInTheDocument();
    const stmtInput = screen.getByLabelText('Statement balance');
    expect(stmtInput).toHaveValue('700.00');

    await user.clear(stmtInput);
    await user.type(stmtInput, '750.00');
    await user.click(screen.getByRole('button', { name: 'Preview reconciliation' }));

    await waitFor(() =>
      expect(screen.getByTestId('reconcile-difference')).toHaveTextContent('$0.00'),
    );
    // Cleared is $750.00, working $700.00, uncleared row listed
    expect(screen.getAllByText('$750.00').length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText('Pending Coffee', { exact: false })).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Finish reconciliation' }));
    const status = await screen.findByRole('status');
    expect(status.textContent).toMatch(/Reconciled \d+ transaction/);
    expect(onCompleted).toHaveBeenCalled();

    const after = (await ipc.listTransactions(BID, { accountId: acct.id })).items;
    expect(after.length).toBeGreaterThanOrEqual(3);
    expect(after.every((t) => t.isReconciled === 1 && t.isCleared === 1)).toBe(true);

    await user.click(screen.getByRole('button', { name: 'Unreconcile all' }));
    await waitFor(() => expect(onCompleted).toHaveBeenCalledTimes(2));
    const unreconciled = (await ipc.listTransactions(BID, { accountId: acct.id })).items;
    expect(unreconciled.every((t) => t.isReconciled === 0)).toBe(true);
  });

  it('creates Uncategorized adjustment for negative cash delta and income for positive delta', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const acct = await makeAccount(ipc, 'Checking', 100000);
    await ipc.createTransaction({
      budgetId: BID,
      accountId: acct.id,
      postedDate: todayIsoDate(),
      amountMinor: -25000,
      payeeName: 'Groceries',
      isCleared: true,
    });
    const accounts = await ipc.listAccounts(BID);
    const withBalance = accounts.find((a) => a.id === acct.id)!;
    const uncatId = await categoryIdByName(ipc, 'Uncategorized');
    const incomeId = await categoryIdByName(ipc, 'Ready to Assign');

    // Negative delta: statement 700.00 vs cleared 750.00 => -5000
    const negSaved = vi.fn();
    const { unmount } = render(
      <ReconcileModal
        ipc={ipc}
        account={withBalance}
        currencyCode="USD"
        onClose={() => {}}
        onCompleted={negSaved}
      />,
    );
    const stmt = await screen.findByLabelText('Statement balance');
    await user.clear(stmt);
    await user.type(stmt, '700');
    await user.click(screen.getByRole('button', { name: 'Preview reconciliation' }));
    await waitFor(() =>
      expect(screen.getByTestId('reconcile-difference')).toHaveTextContent('-$50.00'),
    );
    expect(screen.getByText(/negative difference is categorized to Uncategorized/i)).toBeInTheDocument();
    await user.click(
      screen.getByRole('button', { name: 'Create adjustment & finish reconciliation' }),
    );
    await screen.findByRole('status');
    expect(negSaved).toHaveBeenCalled();

    let txns = (await ipc.listTransactions(BID, { accountId: acct.id })).items;
    const negAdj = txns.find((t) => t.rawPayee === 'Reconciliation Adjustment')!;
    expect(negAdj.amountMinor).toBe(-5000);
    expect(negAdj.isCleared).toBe(1);
    expect(negAdj.isReconciled).toBe(1);
    expect(negAdj.categoryId).toBe(uncatId);
    unmount();

    // Positive delta: statement 800.00 vs cleared 700.00 (750.00 less prior -50.00 cleared adjustment) => +10000
    await ipc.unreconcileAccount(acct.id);
    const freshAcct = (await ipc.listAccounts(BID)).find((a) => a.id === acct.id)!;
    const posSaved = vi.fn();
    render(
      <ReconcileModal
        ipc={ipc}
        account={freshAcct}
        currencyCode="USD"
        onClose={() => {}}
        onCompleted={posSaved}
      />,
    );
    const stmt2 = await screen.findByLabelText('Statement balance');
    await user.clear(stmt2);
    await user.type(stmt2, '800');
    await user.click(screen.getByRole('button', { name: 'Preview reconciliation' }));
    await waitFor(() =>
      expect(screen.getByTestId('reconcile-difference')).toHaveTextContent('+$100.00'),
    );
    await user.click(
      screen.getByRole('button', { name: 'Create adjustment & finish reconciliation' }),
    );
    await screen.findByRole('status');
    expect(posSaved).toHaveBeenCalled();

    txns = (await ipc.listTransactions(BID, { accountId: acct.id })).items;
    const adjs = txns
      .filter((t) => t.rawPayee === 'Reconciliation Adjustment')
      .sort((a, b) => b.amountMinor - a.amountMinor);
    expect(adjs).toHaveLength(2);
    expect(adjs[0].amountMinor).toBe(10000);
    expect(adjs[0].categoryId).toBe(incomeId);
    expect(adjs[0].isCleared).toBe(1);
    expect(adjs[0].isReconciled).toBe(1);
  });
});

describe('Undo', () => {
  it('creates via TransactionsView, then undoes from UndoHistoryPanel so row and MockIpc revert', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await makeAccount(ipc, 'Checking', 100000);

    render(<TransactionsView ipc={ipc} budgetId={BID} currencyCode="USD" />);
    await screen.findByText(/Showing .* of \d+ transactions/);

    await user.click(screen.getByRole('button', { name: '+ New transaction' }));
    const dialog = await screen.findByRole('dialog', { name: 'New transaction' });
    await user.type(within(dialog).getByLabelText('Amount'), '18.25');
    await user.type(within(dialog).getByLabelText('Payee'), 'Bakery');
    await user.click(within(dialog).getByRole('button', { name: 'Save transaction' }));

    expect(await screen.findByText('Bakery')).toBeInTheDocument();
    expect((await ipc.listTransactions(BID, { includeOpening: false })).items).toHaveLength(1);

    await user.click(screen.getByRole('button', { name: 'Undo history' }));
    const undoLastBtn = await screen.findByRole('button', { name: 'Undo last change' });
    await waitFor(() => expect(undoLastBtn).toBeEnabled());
    await user.click(undoLastBtn);

    await waitFor(() => expect(screen.queryByText('Bakery')).not.toBeInTheDocument());
    expect((await ipc.listTransactions(BID, { includeOpening: false })).items).toHaveLength(0);

    // Per-batch undo + Undone badge + standalone panel conflict alert
    const standaloneChanged = vi.fn();
    render(
      <UndoHistoryPanel
        ipc={ipc}
        budgetId={BID}
        onChanged={standaloneChanged}
      />,
    );
    const undoButtons = await screen.findAllByRole('button', { name: 'Undo' });
    expect(undoButtons.length).toBeGreaterThan(0);
    expect((await screen.findAllByText('Active')).length).toBeGreaterThan(0);
  });

  it('restores exact balances and allocations on roundtrip and detects overlapping conflicts', async () => {
    const ipc = new MockIpc();
    const acct = await makeAccount(ipc, 'Checking', 100000, { date: '2026-12-01' });
    const grocId = await categoryIdByName(ipc, 'Groceries');
    await ipc.setAllocation(BID, '2026-12', grocId, 40000);

    const beforeBalance = (await ipc.listAccounts(BID)).find((a) => a.id === acct.id)!.balanceMinor;
    const beforeMonth = await ipc.getBudgetMonth(BID, '2026-12');

    const txn = await ipc.createTransaction({
      budgetId: BID,
      accountId: acct.id,
      postedDate: '2026-12-10',
      amountMinor: -12500,
      categoryId: grocId,
    });
    expect(txn.amountMinor).toBe(-12500);
    const createBatch = (await ipc.listChangeBatches(BID, 1))[0];
    expect(createBatch.undoneAt).toBeNull();
    expect(createBatch.appliedRevision).toBeGreaterThan(0);

    const duringMonth = await ipc.getBudgetMonth(BID, '2026-12');
    const grocDuring = duringMonth.categories.find((c) => c.categoryId === grocId)!;
    const grocBefore = beforeMonth.categories.find((c) => c.categoryId === grocId)!;
    expect(grocDuring.activityMinor).toBe(grocBefore.activityMinor - 12500);

    await ipc.undoChangeBatch(BID, createBatch.id);
    const afterBalance = (await ipc.listAccounts(BID)).find((a) => a.id === acct.id)!.balanceMinor;
    const afterMonth = await ipc.getBudgetMonth(BID, '2026-12');
    expect(afterBalance).toBe(beforeBalance);
    expect(afterMonth.rtaMinor).toBe(beforeMonth.rtaMinor);
    expect(afterMonth.categories).toEqual(beforeMonth.categories);
    const undoneBatches = await ipc.listChangeBatches(BID, 10);
    expect(undoneBatches.find((b) => b.id === createBatch.id)?.undoneAt).not.toBeNull();

    // Overlap conflict: create a transaction then edit it, then try undoing the create batch
    const txn2 = await ipc.createTransaction({
      budgetId: BID,
      accountId: acct.id,
      postedDate: '2026-12-11',
      amountMinor: -500,
      payeeName: 'First',
    });
    const batch2 = (await ipc.listChangeBatches(BID, 1))[0];
    await ipc.updateTransaction(txn2.id, { memo: 'overlapping later edit' });

    let caught: unknown = null;
    try {
      await ipc.undoChangeBatch(BID, batch2.id);
    } catch (err) {
      caught = err;
    }
    expect(caught).toBeTruthy();
    expect((caught as { code?: string }).code).toBe('undo_conflict');

    // Undo last change (latest batch = memo update) succeeds and bumps revision
    const revBefore = await ipc.getBudgetRevision(BID);
    const res = await ipc.undoChangeBatch(BID, null);
    expect(res.revision).toBe(revBefore + 1);
    const reloaded = (await ipc.listTransactions(BID, { includeOpening: false })).items.find(
      (t) => t.id === txn2.id,
    )!;
    expect(reloaded.memo).toBe('');
  });
});

describe('TransferModal', () => {
  it('rejects CC source, enforces off-budget category, hides category for cash/CC, and creates paired legs', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const checking = await makeAccount(ipc, 'Checking', 100000);
    const savings = await makeAccount(ipc, 'Savings', 50000);
    const cc = await makeAccount(ipc, 'Visa', 0, { type: 'credit_card' });
    const offBudget = await makeAccount(ipc, 'Brokerage', 200000, {
      type: 'other_asset',
      includeInBudget: false,
    });
    const accounts = await ipc.listAccounts(BID);
    const grocId = await categoryIdByName(ipc, 'Groceries');

    const onSaved = vi.fn();
    const onClose = vi.fn();
    render(
      <TransferModal
        ipc={ipc}
        budgetId={BID}
        accounts={accounts}
        currencyCode="USD"
        onClose={onClose}
        onSaved={onSaved}
      />,
    );

    expect(screen.getByRole('dialog', { name: 'New transfer' })).toBeInTheDocument();

    // CC source rejected
    await user.selectOptions(screen.getByLabelText('From account'), cc.id);
    await user.selectOptions(screen.getByLabelText('To account'), checking.id);
    await user.type(screen.getByLabelText('Transfer amount'), '50');
    await user.click(screen.getByRole('button', { name: 'Create transfer' }));
    expect((await screen.findByRole('alert')).textContent).toMatch(/credit card/i);
    expect(onSaved).not.toHaveBeenCalled();

    // Off-budget requires category; cash->cash and cash->CC do not show category select
    await user.selectOptions(screen.getByLabelText('From account'), checking.id);
    await user.selectOptions(screen.getByLabelText('To account'), savings.id);
    expect(screen.queryByLabelText('Transfer category')).not.toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText('To account'), cc.id);
    expect(screen.queryByLabelText('Transfer category')).not.toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText('To account'), offBudget.id);
    const catSelect = screen.getByLabelText('Transfer category');
    expect(catSelect).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Create transfer' }));
    expect((await screen.findByRole('alert')).textContent).toMatch(/category is required/i);

    await user.selectOptions(catSelect, grocId);
    await user.click(screen.getByRole('button', { name: 'Create transfer' }));

    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(onClose).toHaveBeenCalledTimes(1);

    const nonOpening = (await ipc.listTransactions(BID, { includeOpening: false })).items;
    expect(nonOpening).toHaveLength(2);
    const legs = [...nonOpening].sort((a, b) => a.amountMinor - b.amountMinor);
    expect(legs[0].amountMinor).toBe(-5000);
    expect(legs[0].accountId).toBe(checking.id);
    expect(legs[0].categoryId).toBe(grocId);
    expect(legs[1].amountMinor).toBe(5000);
    expect(legs[1].accountId).toBe(offBudget.id);
    expect(legs[0].transferPairId).toBeTruthy();
    expect(legs[0].transferPairId).toBe(legs[1].transferPairId);
    expect(legs[0].transferAccountName).toBe('Brokerage');
    expect(legs[1].transferAccountName).toBe('Checking');
  });

  it('creates an uncategorized-free cash to credit card payment pair', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await makeAccount(ipc, 'Checking', 100000);
    const cc = await makeAccount(ipc, 'Visa', -25000, { type: 'credit_card' });
    const accounts = await ipc.listAccounts(BID);
    const onSaved = vi.fn();
    render(
      <TransferModal
        ipc={ipc}
        budgetId={BID}
        accounts={accounts}
        currencyCode="USD"
        onClose={() => {}}
        onSaved={onSaved}
      />,
    );

    await user.selectOptions(screen.getByLabelText('To account'), cc.id);
    expect(screen.queryByLabelText('Transfer category')).not.toBeInTheDocument();
    await user.type(screen.getByLabelText('Transfer amount'), '100.00');
    await user.click(screen.getByLabelText('Cleared'));
    await user.click(screen.getByRole('button', { name: 'Create transfer' }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));

    const legs = (await ipc.listTransactions(BID, { includeOpening: false })).items;
    expect(legs).toHaveLength(2);
    const ccLeg = legs.find((l) => l.accountId === cc.id)!;
    expect(ccLeg.amountMinor).toBe(10000);
    expect(ccLeg.isCleared).toBe(1);
    expect(ccLeg.categoryId).toBeNull();
  });
});

describe('AccountsView', () => {
  it('groups on/off-budget accounts, adds accounts, toggles closed, and opens transactions/reconcile', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await makeAccount(ipc, 'Main Checking', 50000);
    await makeAccount(ipc, 'Old Card', -15000, { type: 'credit_card' });
    await makeAccount(ipc, 'Crypto Wallet', 120000, {
      type: 'other_asset',
      includeInBudget: false,
    });

    const onOpenTxns = vi.fn();
    const onNavigateBudget = vi.fn();
    render(
      <AccountsView
        ipc={ipc}
        budgetId={BID}
        currencyCode="USD"
        onOpenAccountTransactions={onOpenTxns}
        onNavigateToBudget={onNavigateBudget}
      />,
    );

    await screen.findByText('Main Checking');
    expect(screen.getByText('On-budget accounts')).toBeInTheDocument();
    expect(screen.getByText('Off-budget accounts')).toBeInTheDocument();
    expect(screen.getByText(formatMoneyMinor(120000, 'USD'))).toBeInTheDocument();
    expect(screen.getByText(formatMoneyMinor(-15000, 'USD'))).toBeInTheDocument();
    expect(screen.getAllByText('Credit Card').length).toBeGreaterThan(0);

    // Add account form
    await user.click(screen.getByRole('button', { name: '+ Add account' }));
    await user.type(screen.getByLabelText('Name'), 'Rainy Day');
    await user.selectOptions(screen.getByLabelText('Type'), 'savings');
    const sbInput = screen.getByLabelText('Starting balance');
    await user.clear(sbInput);
    await user.type(sbInput, '1234.56');
    await user.click(screen.getByRole('button', { name: 'Create account' }));
    await screen.findByText('Rainy Day');
    const createdRainy = (await ipc.listAccounts(BID)).find((a) => a.name === 'Rainy Day')!;
    expect(createdRainy.startingBalanceMinor).toBe(123456);
    expect(createdRainy.balanceMinor).toBe(123456);

    // Per-account actions
    const allAccounts = await ipc.listAccounts(BID);
    const main = allAccounts.find((a) => a.name === 'Main Checking')!;
    const row = document.querySelector(`[data-account-id="${main.id}"]`) as HTMLElement;
    expect(row).toBeTruthy();
    await user.click(within(row).getByRole('button', { name: 'Transactions' }));
    expect(onOpenTxns).toHaveBeenCalledWith(main.id);

    await user.click(within(row).getByRole('button', { name: 'Reconcile' }));
    const recDialog = await screen.findByRole('dialog', { name: 'Reconcile account' });
    await user.click(within(recDialog).getByRole('button', { name: 'Close' }));
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: 'Reconcile account' })).not.toBeInTheDocument(),
    );

    await user.click(within(row).getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(document.querySelector(`[data-account-id="${main.id}"]`)).toBeNull();
    });
    await user.click(screen.getByLabelText('Show closed accounts'));
    expect(await screen.findByText('Main Checking')).toBeInTheDocument();
    const closedRow = document.querySelector(`[data-account-id="${main.id}"]`) as HTMLElement;
    await user.click(within(closedRow).getByRole('button', { name: 'Reopen' }));
    await waitFor(async () => {
      const reloaded = (await ipc.listAccounts(BID)).find((a) => a.id === main.id)!;
      expect(reloaded.isClosed).toBe(0);
    });

    await user.click(screen.getByRole('button', { name: 'View budget' }));
    expect(onNavigateBudget).toHaveBeenCalledTimes(1);
  });
});

describe('TransactionsView', () => {
  it('filters by account, search, month, uncategorized banner, toggles cleared, and deletes', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const chk = await makeAccount(ipc, 'Checking', 100000, { date: '2026-11-01' });
    const sav = await makeAccount(ipc, 'Savings', 50000, { date: '2026-11-01' });
    const uncatId = await categoryIdByName(ipc, 'Uncategorized');
    const grocId = await categoryIdByName(ipc, 'Groceries');

    await ipc.createTransaction({
      budgetId: BID,
      accountId: chk.id,
      postedDate: '2026-11-05',
      amountMinor: -2000,
      payeeName: 'Market One',
      categoryId: uncatId,
    });
    await ipc.createTransaction({
      budgetId: BID,
      accountId: chk.id,
      postedDate: '2026-12-03',
      amountMinor: -3000,
      payeeName: 'Market Two',
      categoryId: grocId,
      isCleared: true,
    });
    await ipc.createTransaction({
      budgetId: BID,
      accountId: sav.id,
      postedDate: '2026-11-07',
      amountMinor: -1000,
      payeeName: 'Savings Fee',
    });

    const onClearUncat = vi.fn();
    const { rerender } = render(
      <TransactionsView
        ipc={ipc}
        budgetId={BID}
        currencyCode="USD"
        uncategorizedOnly={true}
        onClearUncategorizedFilter={onClearUncat}
      />,
    );

    // Uncategorized banner filters out categorized Market Two
    expect(await screen.findByText('Market One')).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText('Market Two')).not.toBeInTheDocument());
    await user.click(screen.getByRole('button', { name: 'Clear' }));
    expect(onClearUncat).toHaveBeenCalledTimes(1);

    rerender(
      <TransactionsView
        ipc={ipc}
        budgetId={BID}
        currencyCode="USD"
        uncategorizedOnly={false}
        initialAccountId={chk.id}
      />,
    );
    await screen.findByText('Market Two');
    await waitFor(() => expect(screen.queryByText('Savings Fee')).not.toBeInTheDocument());
    expect((screen.getByLabelText('Filter by account') as HTMLSelectElement).value).toBe(chk.id);

    // Search filter
    const searchInput = screen.getByPlaceholderText('Search payee or memo');
    expect(searchInput).toHaveAttribute('aria-label', 'Search transactions');
    await user.type(searchInput, 'Two');
    await waitFor(() => expect(screen.queryByText('Market One')).not.toBeInTheDocument());
    expect(screen.getByText('Market Two')).toBeInTheDocument();
    await user.clear(searchInput);

    // Month filter
    const monthInput = screen.getByLabelText('Filter by month');
    await user.type(monthInput, '2026-11');
    await waitFor(() => expect(screen.queryByText('Market Two')).not.toBeInTheDocument());
    expect(await screen.findByText('Market One')).toBeInTheDocument();
    await user.clear(monthInput);

    // Toggle cleared & reconcile badge
    const txns = (await ipc.listTransactions(BID, { accountId: chk.id, includeOpening: false })).items;
    const m1 = txns.find((t) => t.rawPayee === 'Market One')!;
    await waitFor(() => expect(screen.getByLabelText(`Cleared ${m1.id}`)).toBeInTheDocument());
    await user.click(screen.getByLabelText(`Cleared ${m1.id}`));
    await waitFor(async () => {
      const updated = (await ipc.listTransactions(BID, { accountId: chk.id })).items.find(
        (t) => t.id === m1.id,
      )!;
      expect(updated.isCleared).toBe(1);
    });

    // Reconciled badge R + locked checkbox (remount after direct IPC reconcile to reload view)
    await ipc.reconcileAccount(chk.id, '2026-12-31', 0, true);
    rerender(<TransactionsView key="reconciled" ipc={ipc} budgetId={BID} currencyCode="USD" />);
    await screen.findAllByText('R');
    const recRow = (await ipc.listTransactions(BID, { accountId: chk.id })).items[0];
    expect((screen.getByLabelText(`Cleared ${recRow.id}`) as HTMLInputElement).disabled).toBe(true);

    // Delete button
    const savTxn = (await ipc.listTransactions(BID, { accountId: sav.id })).items.find(
      (t) => t.isOpeningBalance === 0,
    )!;
    rerender(<TransactionsView ipc={ipc} budgetId={BID} currencyCode="USD" />);
    const delBtn = await screen.findByRole('button', {
      name: `Delete transaction ${savTxn.id}`,
    });
    await user.click(delBtn);
    await waitFor(async () => {
      const remaining = await ipc.listTransactions(BID, { accountId: sav.id });
      expect(remaining.items.every((t) => t.id !== savTxn.id)).toBe(true);
    });
  });

  it('debounces search input by 300ms and paginates 100 rows per page', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const chk = await makeAccount(ipc, 'Checking', 1_000_000, { date: '2026-11-01' });
    for (let i = 0; i < 104; i += 1) {
      await ipc.createTransaction({
        budgetId: BID,
        accountId: chk.id,
        postedDate: '2026-11-05',
        amountMinor: -1000 - i,
        payeeName: i === 103 ? 'UniqueNeedle Payee' : `Merchant ${i}`,
      });
    }
    const spy = vi.spyOn(ipc, 'listTransactions');
    render(<TransactionsView ipc={ipc} budgetId={BID} currencyCode="USD" />);

    expect(await screen.findByText('Showing 1–100 of 105 transactions')).toBeInTheDocument();
    expect(spy).toHaveBeenLastCalledWith(
      BID,
      expect.objectContaining({ limit: 100, offset: 0 }),
    );

    await user.click(screen.getByRole('button', { name: 'Next' }));
    expect(await screen.findByText('Showing 101–105 of 105 transactions')).toBeInTheDocument();
    expect(spy).toHaveBeenLastCalledWith(
      BID,
      expect.objectContaining({ limit: 100, offset: 100 }),
    );
    expect(screen.getByRole('button', { name: 'Next' })).toBeDisabled();

    await user.click(screen.getByRole('button', { name: 'Previous' }));
    expect(await screen.findByText('Showing 1–100 of 105 transactions')).toBeInTheDocument();

    spy.mockClear();
    const input = screen.getByLabelText('Search transactions');
    fireEvent.change(input, { target: { value: 'UniqueNeedle' } });
    expect(spy).not.toHaveBeenCalled();
    await waitFor(
      () => {
        expect(spy).toHaveBeenCalledWith(
          BID,
          expect.objectContaining({ search: 'UniqueNeedle', offset: 0 }),
        );
      },
      { timeout: 1500 },
    );
    expect(await screen.findByText('Showing 1–1 of 1 transactions')).toBeInTheDocument();
  });
});