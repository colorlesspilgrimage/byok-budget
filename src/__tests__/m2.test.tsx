import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { App } from '../App';
import { activateMockAi, openMoreTool } from './testUtils';
import { MockIpc } from '../lib/mockIpc';
import { isDemoBudget } from '../types';
import { TransactionModal } from '../components/ledger/TransactionModal';

const CHASE_CSV = [
  'Transaction Date,Description,Amount,Memo',
  '06/01/2025,Blue Bottle Coffee,-5.25,beans',
  '06/02/2025,Acme Payroll,1800.00,salary',
  '06/01/2025,Blue Bottle Coffee,-5.25,beans',
].join('\n');

const CHASE_CC_CSV = [
  'Transaction Date,Description,Amount,Memo',
  '06/03/2025,Bookstore,42.50,novel',
  '06/04/2025,Refund,-10.00,credit',
].join('\n');

async function setupCheckingAccount(ipc: MockIpc, name = 'Checking') {
  const budgets = await ipc.listBudgets();
  const budgetId = budgets[0].id;
  const acct = await ipc.createAccount({ budgetId, type: 'checking', name, startingBalanceMinor: 0 });
  return { budgetId, account: acct };
}

describe('M2 mock CSV import, rules, and merchant memory', () => {
  it('lists 9 presets and handles CC positive-is-outflow balance impact', async () => {
    const ipc = new MockIpc();
    const { account } = await setupCheckingAccount(ipc);
    const presets = await ipc.csvPresets();
    expect(presets).toHaveLength(9);

    const preview = await ipc.previewCsvText(CHASE_CC_CSV, account.id, {
      presetId: 'chase_cc',
      dateFormat: 'MM/DD/YYYY',
    });
    expect(preview.signConvention).toBe('positive_is_outflow');
    expect(preview.newCount).toBe(2);
    expect(preview.rows[0].balanceImpactMinor).toBe(-4250);
    expect(preview.rows[1].balanceImpactMinor).toBe(1000);
  });

  it('commits CSV with rules/memory, skips exact duplicates, and rolls back or undoes cleanly', async () => {
    const ipc = new MockIpc();
    const { budgetId, account } = await setupCheckingAccount(ipc);
    const tree = await ipc.listCategoryTree(budgetId);
    const groceries = tree.categories.find((c) => c.name === 'Groceries')!;

    // Memory rule for payee Blue Bottle Coffee (case-normalized)
    await ipc.rememberMerchant(budgetId, 'blue bottle coffee', groceries.id);

    const preview = await ipc.previewCsvText(CHASE_CSV, account.id, { presetId: 'chase_checking' });
    expect(preview.newCount).toBe(2); // third row is a within-file exact duplicate
    expect(preview.exactCount).toBe(1);

    const committed = await ipc.commitCsvImport({
      accountId: account.id,
      text: CHASE_CSV,
      mapping: { presetId: 'chase_checking' },
      applyRules: true,
      label: 'June checking',
    });
    expect(committed.importedCount).toBe(2);
    expect(committed.changeBatchId).toBeTruthy();

    const txns = await ipc.listTransactions(budgetId, { accountId: account.id });
    const coffee = txns.items.find((t) => t.rawPayee.toLowerCase().includes('blue bottle'));
    expect(coffee?.categoryId).toBe(groceries.id);
    expect(coffee?.importBatchId).toBe(committed.batchId);
    expect(coffee?.source).toBe('csv');

    // Re-import: both distinct rows now exist -> skipped exact.
    const preview2 = await ipc.previewCsvText(CHASE_CSV, account.id, { presetId: 'chase_checking' });
    expect(preview2.exactCount).toBe(3);
    const committed2 = await ipc.commitCsvImport({
      accountId: account.id,
      text: CHASE_CSV,
      mapping: { presetId: 'chase_checking' },
    });
    expect(committed2.importedCount).toBe(0);
    expect(committed2.skippedExactCount).toBe(3);

    // 0-row commit creates no change_batches row (mirrors Rust recorder behavior).
    expect(committed2.changeBatchId).toBeNull();

    // Rollback first batch removes its imported rows; double rollback refused; rollback is undoable.
    const rb = await ipc.rollbackImportBatch(committed.batchId);
    expect(rb.deletedCount).toBe(2);
    expect(rb.status).toBe('rolled_back');
    await expect(ipc.rollbackImportBatch(committed.batchId)).rejects.toThrow(/already rolled back/i);
    if (rb.changeBatchId) {
      await ipc.undoChangeBatch(budgetId, rb.changeBatchId);
      const restoredBatches = await ipc.listImportBatches(budgetId);
      expect(restoredBatches.find((b) => b.id === committed.batchId)?.status).toBe('committed');
    }
  });

  it('enforces rule validation, priority order, dry-run hash, and undoable apply', async () => {
    const ipc = new MockIpc();
    const { budgetId, account } = await setupCheckingAccount(ipc);
    const tree = await ipc.listCategoryTree(budgetId);
    const groceries = tree.categories.find((c) => c.name === 'Groceries')!;
    const dining = tree.categories.find((c) => c.name === 'Dining Out')!;
    const ccPay = tree.categories.find((c) => c.isCreditCardPayment === 1);
    void ccPay;

    // Validation: oversized regex and unknown field rejected
    await expect(
      ipc.createRule({
        budgetId,
        name: 'Bad regex',
        conditions: { match: 'all', conditions: [{ field: 'raw_payee', op: 'regex', value: 'a'.repeat(201) }] },
        actions: { category_id: groceries.id },
      }),
    ).rejects.toThrow(/200/);

    await expect(
      ipc.createRule({
        budgetId,
        name: 'No action',
        conditions: { match: 'all', conditions: [{ field: 'raw_payee', op: 'contains', value: 'Cafe' }] },
        actions: {},
      }),
    ).rejects.toThrow(/at least one action/i);

    const r1 = await ipc.createRule({
      budgetId,
      name: 'Coffee to Groceries',
      priority: 10,
      conditions: { match: 'all', conditions: [{ field: 'raw_payee', op: 'contains', value: 'Coffee' }] },
      actions: { category_id: groceries.id },
    });
    const r2 = await ipc.createRule({
      budgetId,
      name: 'Coffee to Dining',
      priority: 20,
      conditions: { match: 'all', conditions: [{ field: 'raw_payee', op: 'contains', value: 'Coffee' }] },
      actions: { category_id: dining.id },
    });

    await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-01',
      amountMinor: -450,
      payeeName: 'Morning Coffee Roasters',
      categoryId: null,
    });

    const dry1 = await ipc.applyRulesDryRun(budgetId, { scope: 'all_uncategorized' });
    expect(dry1.matchedCount).toBe(1);
    expect(dry1.dryRunHash).toHaveLength(64);
    expect(dry1.proposedChanges[0].afterCategoryId).toBe(groceries.id);

    // Reorder: r2 first -> Dining Out wins
    const reordered = await ipc.reorderRules(budgetId, [r2.id, r1.id]);
    expect(reordered[0].id).toBe(r2.id);
    const dry2 = await ipc.applyRulesDryRun(budgetId, { scope: 'all_uncategorized' });
    expect(dry2.proposedChanges[0].afterCategoryId).toBe(dining.id);

    // Stale hash rejected
    await expect(
      ipc.applyRules(budgetId, { scope: 'all_uncategorized' }, dry1.dryRunHash),
    ).rejects.toThrow(/dry_run_hash/i);

    const applied = await ipc.applyRules(budgetId, { scope: 'all_uncategorized' }, dry2.dryRunHash);
    expect(applied.updatedCount).toBe(1);
    expect(applied.changeBatchId).toBeTruthy();
    expect(applied.ruleHits[r2.id]).toBe(1);

    const after = await ipc.listTransactions(budgetId, { accountId: account.id });
    expect(after.items.find((t) => !t.isOpeningBalance)?.categoryId).toBe(dining.id);
    expect((await ipc.listRules(budgetId)).find((r) => r.id === r2.id)?.hitCount).toBe(1);

    // Undo apply restores Uncategorized and does not fail on rule hit_count mismatch in mock
    await ipc.undoChangeBatch(budgetId, applied.changeBatchId);
    const restored = await ipc.listTransactions(budgetId, { accountId: account.id });
    expect(restored.items.find((t) => !t.isOpeningBalance)?.categoryId).not.toBe(dining.id);
  });

  it('applies income-category guard on credit card accounts', async () => {
    const ipc = new MockIpc();
    const { budgetId } = await setupCheckingAccount(ipc);
    const cc = await ipc.createAccount({ budgetId, type: 'credit_card', name: 'Card' });
    const tree = await ipc.listCategoryTree(budgetId);
    const incomeCat = tree.categories.find((c) => c.isIncome === 1)!;
    const expenseCat = tree.categories.find((c) => c.name === 'Groceries')!;

    await ipc.createRule({
      budgetId,
      name: 'Income on everything',
      priority: 1,
      conditions: { match: 'all', conditions: [{ field: 'amount', op: 'gt', value: '0.01' }] },
      actions: { category_id: incomeCat.id },
    });
    await ipc.createRule({
      budgetId,
      name: 'Refund to groceries',
      priority: 2,
      conditions: { match: 'all', conditions: [{ field: 'amount', op: 'gt', value: '0.01' }] },
      actions: { category_id: expenseCat.id },
    });

    const ccImport = await ipc.commitCsvImport({
      accountId: cc.id,
      text: 'Transaction Date,Description,Amount\n06/05/2025,Refund,+25.00',
      mapping: { presetId: 'chase_cc', signConvention: 'positive_is_inflow' },
      applyRules: true,
    });
    expect(ccImport.importedCount).toBe(1);
    const ccTxns = await ipc.listTransactions(budgetId, { accountId: cc.id });
    const imported = ccTxns.items.find((t) => t.importBatchId === ccImport.batchId)!;
    // Income rule skipped on CC account; second rule sets Groceries instead.
    expect(imported.categoryId).toBe(expenseCat.id);
  });
});

describe('M2 mock exports, full JSON round-trip, encrypted backups, and demo budget', () => {
  it('round-trips full JSON into a NEW budget with remapped IDs and no secrets', async () => {
    const ipc = new MockIpc();
    const { budgetId, account } = await setupCheckingAccount(ipc);
    await activateMockAi(ipc);
    await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-10',
      amountMinor: -1234,
      payeeName: 'Test Merchant',
    });

    await ipc.exportTransactionsCsv(budgetId, '/tmp/txns.csv');
    await ipc.exportCategoriesCsv(budgetId, '/tmp/cats.csv');
    await ipc.exportBudgetAllocationsCsv(budgetId, '/tmp/alloc.csv');
    const jsonRes = await ipc.exportFullJson(budgetId, '/tmp/full.json');
    expect(jsonRes.rowCount).toBeGreaterThan(0);
    expect(ipc.mockFiles.get('/tmp/txns.csv')).toMatch(/^account,date,payee,category,memo,cleared,amount,splits,transfer_id/);
    expect(ipc.mockFiles.get('/tmp/full.json')).not.toMatch(/secret/i);

    const preview = await ipc.importFullJsonPreview('/tmp/full.json');
    expect(preview.formatVersion).toBe(1);
    expect(preview.accountCount).toBe(1);

    const imported = await ipc.importFullJson('/tmp/full.json', 'Roundtrip Copy');
    expect(imported.budgetId).not.toBe(budgetId);
    expect(imported.transactionCount).toBe(preview.transactionCount);
    const newAccounts = await ipc.listAccounts(imported.budgetId);
    expect(newAccounts).toHaveLength(1);
    expect(newAccounts[0].id).not.toBe(account.id);
  });

  it('protects encrypted backups with passphrase length, wrong-pass errors, and restores cleanly', async () => {
    const ipc = new MockIpc();
    const { account } = await setupCheckingAccount(ipc);
    await expect(ipc.createEncryptedBackup('/tmp/a.bbkp', 'short')).rejects.toThrow(/12/);

    const created = await ipc.createEncryptedBackup('/tmp/a.bbkp', 'correct-horse-battery');
    expect(created.sizeBytes).toBeGreaterThan(100);

    await expect(ipc.inspectEncryptedBackup('/tmp/a.bbkp', 'wrong-password-123')).rejects.toThrow(/wrong passphrase/i);
    const info = await ipc.inspectEncryptedBackup('/tmp/a.bbkp', 'correct-horse-battery');
    expect(info.budgetNames).toContain('Personal');
    expect(info.accountCount).toBe(1);

    await ipc.createBudget('Extra Budget After Backup', 'USD');
    expect(await ipc.listBudgets()).toHaveLength(2);

    const restored = await ipc.restoreEncryptedBackup('/tmp/a.bbkp', 'correct-horse-battery', 'replace_current_database');
    expect(restored.mode).toBe('replace_current_database');
    expect(restored.restoredBudgetNames).toEqual(['Personal']);
    expect(restored.preRestoreBackupPath).toContain('pre-restore');
    const afterBudgets = await ipc.listBudgets();
    expect(afterBudgets).toHaveLength(1);
    const accts = await ipc.listAccounts(afterBudgets[0].id);
    expect(accts.map((a) => a.name)).toContain(account.name);
  });

  it('creates a rich demo budget with isDemo flag and removes only demo budgets', async () => {
    const ipc = new MockIpc();
    const demo = await ipc.createDemoBudget();
    expect(demo.name).toBe('Demo Budget (Synthetic)');
    expect(isDemoBudget(demo)).toBe(true);

    const accts = await ipc.listAccounts(demo.id);
    expect(accts.map((a) => a.name)).toEqual(
      expect.arrayContaining(['Everyday Checking', 'High-Yield Savings', 'Rewards Credit Card']),
    );
    const tree = await ipc.listCategoryTree(demo.id);
    const ccAcct = accts.find((a) => a.type === 'credit_card')!;
    expect(tree.categories.some((c) => c.isCreditCardPayment === 1 && c.accountId === ccAcct.id)).toBe(true);
    const nonSysExpense = tree.categories.filter((c) => c.isIncome === 0 && c.isCreditCardPayment === 0 && c.name !== 'Uncategorized');
    expect(nonSysExpense.length).toBeGreaterThanOrEqual(17);

    const txns = await ipc.listTransactions(demo.id, { limit: 500 });
    expect(txns.items.some((t) => t.splits.length >= 2)).toBe(true);
    expect(txns.items.some((t) => t.transferPairId !== null)).toBe(true);
    expect(txns.items.some((t) => t.payeeName === 'Acme Corp Payroll')).toBe(true);

    const removed = await ipc.removeDemoBudgets();
    expect(removed.removedCount).toBe(1);
    const remaining = await ipc.listBudgets();
    expect(remaining.every((b) => !isDemoBudget(b))).toBe(true);
    expect(remaining.some((b) => b.name === 'Personal')).toBe(true);
  });
});

describe('M2 UI integration', () => {
  it('loads demo from Settings, shows DEMO DATA header badge, and removes demo budgets', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);

    await screen.findByLabelText('Active budget');
    await user.click(screen.getByRole('button', { name: 'Settings' }));
    await user.click(
      await screen.findByRole('button', { name: /Load demo budget/i }, { timeout: 5000 }),
    );

    await waitFor(() => expect(within(document.querySelector('header')!).getAllByText('DEMO DATA')).toHaveLength(1));
    const selector = screen.getByLabelText('Active budget') as HTMLSelectElement;
    expect(screen.getByRole('option', { name: 'Demo Budget (Synthetic)' })).toBeInTheDocument();
    expect(selector.value).not.toBe('mock-budget-personal');

    await user.click(screen.getByRole('button', { name: /Remove demo budgets/i }));
    await waitFor(() => {
      expect(within(document.querySelector('header')!).queryAllByText('DEMO DATA')).toHaveLength(0);
    });
    expect(screen.getByRole('option', { name: 'Personal' })).toBeInTheDocument();
  }, 15_000);

  it('runs a 4-step CSV import wizard from the header Import modal and lists batch history', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    await setupCheckingAccount(ipc, 'Main Checking');
    render(<App ipc={ipc} />);

    await user.click(await screen.findByRole('button', { name: 'Import' }));
    expect(await screen.findByRole('heading', { name: 'Import CSV' })).toBeInTheDocument();
    await screen.findByLabelText('Bank preset', undefined, { timeout: 5000 });
    await user.selectOptions(screen.getByLabelText('Bank preset'), 'chase_checking');
    await user.type(screen.getByLabelText('Paste CSV text'), CHASE_CSV);
    await user.click(screen.getByRole('button', { name: /Preview pasted CSV/i }));

    expect(await screen.findByText(/2\. Column mapping & balance impact preview/i)).toBeInTheDocument();
    // Balance impact is displayed (+$1,800.00 for inflow)
    expect(screen.getByText('+$1,800.00')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /Next: Duplicates & commit/i }));
    await user.click(screen.getByRole('button', { name: /Commit import/i }));

    expect(await screen.findByText(/Imported 2 transaction\(s\)/i)).toBeInTheDocument();
    expect(screen.getByText('Import history')).toBeInTheDocument();
    const rollbacks = screen.getAllByRole('button', { name: 'Roll back' });
    // Roll back the first committed batch (one row is not possible duplicate here? verify at least one enabled).
    const enabled = rollbacks.find((b) => !(b as HTMLButtonElement).disabled)!;
    await user.click(enabled);
    await waitFor(() => {
      expect(screen.getByRole('status').textContent).toMatch(/Rolled back batch/i);
    });
  });

  it('creates, dry-runs, and applies a rule from the Rules page', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const { budgetId, account } = await setupCheckingAccount(ipc);
    await activateMockAi(ipc);
    await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-01',
      amountMinor: -500,
      payeeName: 'Corner Coffee',
    });
    render(<App ipc={ipc} />);

    await openMoreTool(user, 'Rules & merchant memory');
    await user.click(await screen.findByRole('button', { name: /New rule/i }));
    const dialog = await screen.findByRole('dialog', { name: 'Create rule' });
    await user.type(within(dialog).getByLabelText('Rule name'), 'Coffee shops');
    await user.type(within(dialog).getByLabelText('Condition 1 value'), 'Coffee');
    const cats = await ipc.listCategoryTree(budgetId);
    const groceries = cats.categories.find((c) => c.name === 'Groceries')!;
    await user.selectOptions(within(dialog).getByLabelText('Set category'), groceries.id);
    await user.click(within(dialog).getByRole('button', { name: 'Create rule' }));

    expect(await screen.findByText('Coffee shops')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Dry run/i }));
    expect(await screen.findByText(/would change/i)).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Apply to 1 transaction/i }));
    await screen.findByText(/Applied rules to 1 transaction/i);
  });

  it('creates and inspects an encrypted backup from Settings with passphrase length hint and wrong-password error', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);

    await screen.findByLabelText('Active budget');
    await user.click(screen.getByRole('button', { name: 'Settings' }));

    const createBtn = await screen.findByRole('button', { name: /Create encrypted backup/i });
    expect(createBtn).toBeDisabled();
    await user.type(screen.getByLabelText(/Passphrase \(at least 12/i), 'long-enough-passphrase');
    await user.clear(screen.getByLabelText('Backup file path (.bbkp)'));
    await user.type(screen.getByLabelText('Backup file path (.bbkp)'), '/mock/my-backup.bbkp');
    expect(createBtn).toBeEnabled();
    await user.click(createBtn);
    await screen.findByText(/Encrypted backup saved to \/mock\/my-backup\.bbkp/i);

    await user.type(screen.getByLabelText('Backup file (.bbkp)'), '/mock/my-backup.bbkp');
    await user.type(screen.getByLabelText('Backup passphrase'), 'wrong-passphrase-12');
    await user.click(screen.getByRole('button', { name: 'Inspect backup' }));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/wrong passphrase/i);
  });

  it('supports Save as rule and Remember payee inside the transaction modal', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const { budgetId, account } = await setupCheckingAccount(ipc);
    const created = await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-01',
      amountMinor: -700,
      payeeName: 'Daily Grind Cafe',
    });
    const accounts = await ipc.listAccounts(budgetId);
    const page = await ipc.listTransactions(budgetId, { accountId: account.id });
    const view = page.items.find((t) => t.id === created.id)!;
    const cats = await ipc.listCategoryTree(budgetId);
    const groceries = cats.categories.find((c) => c.name === 'Groceries')!;

    render(
      <TransactionModal
        ipc={ipc}
        budgetId={budgetId}
        accounts={accounts}
        currencyCode="USD"
        existing={view}
        onClose={() => {}}
        onSaved={() => {}}
      />,
    );

    const dialog = await screen.findByRole('dialog', { name: 'Edit transaction' });
    await user.selectOptions(within(dialog).getByLabelText(/Category/i), groceries.id);
    await user.click(within(dialog).getByRole('button', { name: 'Save as rule' }));
    expect((await within(dialog).findByRole('status')).textContent).toMatch(/Saved rule/i);
    expect(await ipc.listRules(budgetId)).toHaveLength(1);

    await user.click(within(dialog).getByRole('button', { name: 'Remember payee' }));
    await waitFor(async () => {
      const mem = await ipc.listMerchantMemory(budgetId);
      expect(mem).toHaveLength(1);
      expect(mem[0].categoryId).toBe(groceries.id);
    });
  });
});
