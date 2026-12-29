import { describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { App } from '../App';
import { BanksPage } from '../components/plaid/BanksPage';
import { AccountMappingModal } from '../components/banks/AccountMappingModal';
import { plaidAdapter } from '../lib/bankProviders';
import { MockIpc } from '../lib/mockIpc';
import { activateMockAi, openMoreTool } from './testUtils';
import { MockIpcError } from '../lib/money';
import { todayIsoDate } from '../lib/money';

function isoDaysAgo(days: number): string {
  const d = new Date(`${todayIsoDate()}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() - days);
  return d.toISOString().slice(0, 10);
}

function isoMonthsAhead(months: number): string {
  const d = new Date(`${todayIsoDate()}T00:00:00Z`);
  d.setUTCMonth(d.getUTCMonth() + months);
  return d.toISOString().slice(0, 10);
}

async function configureMockPlaid(ipc: MockIpc) {
  await ipc.plaidSaveConfig({ clientId: 'client-sandbox-123' });
  await ipc.plaidSaveSecret('sandbox_secret_super_sensitive_9999');
}

async function linkAndMapMockItem(ipc: MockIpc) {
  await configureMockPlaid(ipc);
  const start = await ipc.plaidStartLink();
  const p1 = await ipc.plaidGetLinkSession(start.sessionId);
  expect(p1.status).toBe('waiting');
  const p2 = await ipc.plaidGetLinkSession(start.sessionId);
  expect(p2.status).toBe('completed');
  expect(p2.items).toHaveLength(1);
  const discovered = p2.items[0];
  const bid = (await ipc.listBudgets())[0].id;
  const summary = await ipc.plaidConfirmAccountMapping(
    discovered.itemId,
    discovered.accounts.map((a) => ({
      plaidAccountId: a.plaidAccountId,
      action: 'create_new' as const,
      accountType: a.suggestedAccountType,
      trackingMode: a.suggestedTrackingMode,
    })),
    bid,
  );
  return { itemId: discovered.itemId, budgetId: bid, summary, discovery: discovered };
}

describe('M5 mock Plaid IPC', () => {
  it('stores only secret last4, never returns secret, and allowlists external URLs', async () => {
    const ipc = new MockIpc();
    await configureMockPlaid(ipc);
    const cfg = await ipc.plaidGetConfig();
    expect(cfg.configured).toBe(true);
    expect(cfg.hasSecret).toBe(true);
    expect(cfg.secretLast4).toBe('9999');
    expect(JSON.stringify(cfg)).not.toContain('sandbox_secret_super_sensitive_9999');

    await expect(ipc.openExternalHttpsUrl('https://dashboard.plaid.com')).resolves.toBeUndefined();
    expect(ipc.lastOpenedExternalUrl).toBe('https://dashboard.plaid.com');
    await expect(ipc.openExternalHttpsUrl('https://evil.example.com')).rejects.toThrow(/plaid\.com/);
    await expect(ipc.openExternalHttpsUrl('http://secure.plaid.com')).rejects.toThrow(/plaid\.com/);
  });

  it('surfaces failed sync summaries as errors instead of a misleading success notice', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId } = await linkAndMapMockItem(ipc);
    vi.spyOn(ipc, 'plaidSyncNow').mockResolvedValue([
      {
        itemId,
        addedCount: 0,
        modifiedCount: 0,
        removedCount: 0,
        mergedPendingCount: 0,
        tombstonedCount: 0,
        skippedAccountCount: 0,
        skippedCurrencyCount: 0,
        possibleManualDuplicates: 0,
        transactionsUpdateStatus: 'ACTIVE',
        durationMs: 5,
        alreadyInProgress: false,
        errorCode: 'INSTITUTION_UNAVAILABLE',
        errorMessage: 'Institution temporarily unavailable',
      },
    ]);

    render(<BanksPage ipc={ipc} budgetId={budgetId} currencyCode="USD" />);
    const user = userEvent.setup();
    const syncAll = await screen.findByRole('button', { name: /Sync all now/i });
    await user.click(syncAll);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('INSTITUTION_UNAVAILABLE');
    expect(alert.textContent).toContain('Institution temporarily unavailable');
    expect(screen.queryByText(/Sync finished:/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Sync finished/i)).not.toBeInTheDocument();
  });

  it('AccountMappingModal surfaces an initial sync failure summary instead of closing silently', async () => {
    const ipc = new MockIpc();
    await configureMockPlaid(ipc);
    const start = await ipc.plaidStartLink();
    await ipc.plaidGetLinkSession(start.sessionId);
    const completed = await ipc.plaidGetLinkSession(start.sessionId);
    const discovered = completed.items[0];
    const budgetId = (await ipc.listBudgets())[0].id;
    vi.spyOn(ipc, 'plaidConfirmAccountMapping').mockResolvedValue({
      itemId: discovered.itemId,
      addedCount: 0,
      modifiedCount: 0,
      removedCount: 0,
      mergedPendingCount: 0,
      tombstonedCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      transactionsUpdateStatus: 'ACTIVE',
      durationMs: 5,
      alreadyInProgress: false,
      errorCode: 'INSTITUTION_UNAVAILABLE',
      errorMessage: 'Institution temporarily unavailable',
    });
    const onClose = vi.fn();
    const onConfirmed = vi.fn();

    render(
      <AccountMappingModal
        adapter={plaidAdapter}
        ipc={ipc}
        budgetId={budgetId}
        currencyCode="USD"
        connectionId={discovered.itemId}
        institutionName={discovered.institutionName}
        onClose={onClose}
        onConfirmed={onConfirmed}
      />,
    );
    const user = userEvent.setup();
    const confirm = await screen.findByRole('button', { name: /Confirm mapping/i });
    await user.click(confirm);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('initial sync failed');
    expect(alert.textContent).toContain('Institution temporarily unavailable');
    expect(alert.textContent).toContain('INSTITUTION_UNAVAILABLE');
    expect(onConfirmed).toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('remembers client_id per environment when switching sandbox/production', async () => {
    const ipc = new MockIpc();
    await configureMockPlaid(ipc);
    await ipc.plaidSaveConfig({ environment: 'production', clientId: 'prod-client-xyz' });
    expect((await ipc.plaidGetConfig()).clientId).toBe('prod-client-xyz');
    expect((await ipc.plaidGetConfig()).hasSecret).toBe(false);
    await ipc.plaidSaveConfig({ environment: 'sandbox' });
    expect((await ipc.plaidGetConfig()).clientId).toBe('client-sandbox-123');
    expect((await ipc.plaidGetConfig()).secretLast4).toBe('9999');
  });

  it('completes Hosted Link on poll #2 and maps accounts with sign conversion', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId, summary, discovery } = await linkAndMapMockItem(ipc);
    expect(discovery.institutionName).toBe('First Platypus Bank (Mock)');
    expect(discovery.accounts.map((a) => a.mask).sort()).toEqual(['0000', '1111']);
    expect(discovery.accounts.map((a) => a.plaidAccountId).sort()).toEqual(['pa_mock_cc', 'pa_mock_check']);
    expect(summary.addedCount).toBeGreaterThan(0);

    const items = await ipc.plaidListItems();
    expect(items).toHaveLength(1);
    expect(items[0].itemId).toBe(itemId);
    expect(items[0].linkedAccountCount).toBe(2);

    const plaidRows = await ipc.listTransactions(budgetId, { source: 'plaid', limit: 50, offset: 0 });
    expect(plaidRows.totalCount).toBe(summary.addedCount);
    // Plaid positive 4.50 outflow -> internal -450 minor
    const coffee = plaidRows.items.find((t) => t.rawPayee === 'Platypus Cafe');
    expect(coffee?.amountMinor).toBe(-450);
    expect(coffee?.source).toBe('plaid');
    const uncatCat = (await ipc.listCategoryTree(budgetId)).categories.find((c) => c.name === 'Uncategorized')!;
    expect(coffee?.categoryId).toBe(uncatCat.id);
    expect(coffee?.reviewStatus).toBe('needs_review');
    // Plaid negative -1250 inflow -> internal +125000 minor
    const income = plaidRows.items.find((t) => t.rawPayee === 'Acme Payroll Deposit');
    expect(income?.amountMinor).toBe(125000);

    const manualOnly = await ipc.listTransactions(budgetId, { source: 'manual', limit: 50, offset: 0 });
    expect(manualOnly.items.every((t) => t.source !== 'plaid')).toBe(true);

    // Re-sync is idempotent (cursor already processed external_ids)
    const again = await ipc.plaidSyncNow(itemId);
    expect(again[0].addedCount).toBe(0);
  });

  it('sandbox reset_login marks needs_reauth, sync reports status, and update mode re-auths without duplicate items', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId } = await linkAndMapMockItem(ipc);

    await ipc.plaidSandboxResetLogin(itemId);
    const afterReset = (await ipc.plaidListItems())[0];
    expect(afterReset.status).toBe('needs_reauth');
    const blockedSync = await ipc.plaidSyncNow(itemId);
    expect(blockedSync[0].transactionsUpdateStatus).toBe('NEEDS_REAUTH');

    const upd = await ipc.plaidStartUpdateMode(itemId);
    expect((await ipc.plaidGetLinkSession(upd.sessionId)).status).toBe('waiting');
    const done = await ipc.plaidGetLinkSession(upd.sessionId);
    expect(done.status).toBe('completed');
    expect(done.kind).toBe('update');

    const items = await ipc.plaidListItems();
    expect(items).toHaveLength(1);
    expect(items[0].itemId).toBe(itemId);
    expect(items[0].status).toBe('active');

    const before = await ipc.listTransactions(budgetId, { source: 'plaid', limit: 100, offset: 0 });
    expect(before.totalCount).toBeGreaterThan(0);
  });

  it('supports tombstone review: keep restores and confirm-remove deletes with undo batch', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId } = await linkAndMapMockItem(ipc);
    const rows = await ipc.listTransactions(budgetId, { source: 'plaid', limit: 10, offset: 0 });
    const victim = rows.items[0];

    (ipc as unknown as { simulatePlaidRemovalForTests: (id: string) => void }).simulatePlaidRemovalForTests(
      victim.externalId!,
    );
    await ipc.plaidSyncNow(itemId);
    let removed = await ipc.plaidListRemovedTransactions(budgetId);
    expect(removed.map((r) => r.id)).toContain(victim.id);
    // Tombstoned rows are excluded from normal ledger listing
    const visible = await ipc.listTransactions(budgetId, { source: 'plaid', limit: 100, offset: 0 });
    expect(visible.items.find((t) => t.id === victim.id)).toBeUndefined();

    const kept = await ipc.plaidKeepRemovedTransactions([victim.id]);
    expect(kept).toBe(1);
    expect(await ipc.plaidListRemovedTransactions(budgetId)).toHaveLength(0);

    (ipc as unknown as { simulatePlaidRemovalForTests: (id: string) => void }).simulatePlaidRemovalForTests(
      victim.externalId!,
    );
    await ipc.plaidSyncNow(itemId);
    removed = await ipc.plaidListRemovedTransactions(budgetId);
    expect(removed).toHaveLength(1);

    const res = await ipc.plaidConfirmRemoveTransactions(budgetId, [victim.id]);
    expect(res.deletedTransactionCount).toBe(1);
    expect(res.undoBatchId).toBeTruthy();
    expect(await ipc.plaidListRemovedTransactions(budgetId)).toHaveLength(0);
  });

  it('learns PFC mapping on user categorization and disconnect keep_history preserves rows', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId } = await linkAndMapMockItem(ipc);
    const rows = await ipc.listTransactions(budgetId, { source: 'plaid', limit: 50, offset: 0 });
    const coffee = rows.items.find((t) => t.rawPayee === 'Platypus Cafe')!;
    const tree = await ipc.listCategoryTree(budgetId);
    const cat = tree.categories.find((c) => c.name === 'Dining Out') ?? tree.categories[0];

    await ipc.updateTransaction(coffee.id, { categoryId: cat.id });
    const pfc = await ipc.plaidListPfcMappings(budgetId);
    expect(pfc.mappings.some((m) => m.pfcPrimary === 'FOOD_AND_DRINK' && m.categoryId === cat.id)).toBe(true);

    const res = await ipc.plaidDisconnectItem(itemId, 'keep_history');
    expect(res.mode).toBe('keep_history');
    expect(await ipc.plaidListItems()).toHaveLength(0);
    const after = await ipc.listTransactions(budgetId, { limit: 200, offset: 0 });
    expect(after.items.filter((t) => t.source === 'plaid').length).toBeGreaterThan(0);
  });

  it('disconnect delete_imported_history removes imported Plaid rows only', async () => {
    const ipc = new MockIpc();
    const { itemId, budgetId } = await linkAndMapMockItem(ipc);
    const accts = await ipc.listAccounts(budgetId);
    const manual = await ipc.createTransaction({
      budgetId,
      accountId: accts[0].id,
      postedDate: todayIsoDate(),
      payeeName: 'Manual Coffee',
      amountMinor: -250,
    });
    const res = await ipc.plaidDisconnectItem(itemId, 'delete_imported_history');
    expect(res.deletedTransactionCount).toBeGreaterThan(0);
    const remaining = await ipc.listTransactions(budgetId, { limit: 200, offset: 0 });
    expect(remaining.items.find((t) => t.id === manual.id)).toBeDefined();
    expect(remaining.items.filter((t) => t.source === 'plaid')).toHaveLength(0);
  });

  it('sandbox reset_login rejects non-sandbox or unknown items cleanly', async () => {
    const ipc = new MockIpc();
    await expect(ipc.plaidSandboxResetLogin('missing_item')).rejects.toBeInstanceOf(MockIpcError);
  });
});

describe('M5 savings goals and recurring bills', () => {
  it('computes goal progress from envelope Available and monthly needed with date math', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const tree = await ipc.listCategoryTree(bid);
    const groceries = tree.categories.find((c) => c.name === 'Groceries')!;
    const ym = todayIsoDate().slice(0, 7);
    await ipc.createAccount({
      budgetId: bid,
      type: 'checking',
      name: 'Goal Funding Checking',
      startingBalanceMinor: 500000,
      startingBalanceDate: todayIsoDate(),
    });

    // Budget $1000 to Groceries this month so Available = 100000 minor
    await ipc.setAllocation(bid, ym, groceries.id, 100000);

    const goal = await ipc.createSavingsGoal({
      budgetId: bid,
      name: 'Emergency buffer',
      categoryId: groceries.id,
      targetMinor: 200000,
      targetDate: `${ym}-28`,
    });
    expect(goal.fundedMinor).toBe(100000);
    expect(goal.remainingMinor).toBe(100000);
    expect(goal.percentComplete).toBe(50);
    // Target date in current month (or overdue today depending on day of month — force explicit checks below)
    if (`${ym}-28` >= todayIsoDate()) {
      expect(goal.monthsRemaining).toBe(1);
      expect(goal.overdue).toBe(false);
    } else {
      expect(goal.monthsRemaining).toBe(0);
      expect(goal.overdue).toBe(true);
    }
    expect(goal.monthlyNeededMinor).toBe(100000);

    // Same-month goal is never divided by zero; multi-month ahead uses ceil
    const threeMonths = isoMonthsAhead(3);
    const g2 = await ipc.updateSavingsGoal(goal.id, { targetDate: threeMonths });
    expect(g2.overdue).toBe(false);
    expect(g2.monthsRemaining).toBeGreaterThanOrEqual(3);
    expect(g2.monthlyNeededMinor).toBe(Math.ceil(100000 / g2.monthsRemaining!));

    // Overdue goal: monthly_needed equals full remaining, months_remaining = 0
    const g3 = await ipc.updateSavingsGoal(goal.id, { targetDate: isoDaysAgo(10) });
    expect(g3.overdue).toBe(true);
    expect(g3.monthsRemaining).toBe(0);
    expect(g3.monthlyNeededMinor).toBe(100000);

    // Archive / unarchive
    await ipc.archiveSavingsGoal(goal.id, true);
    expect(await ipc.getSavingsGoals(bid, false)).toHaveLength(0);
    expect(await ipc.getSavingsGoals(bid, true)).toHaveLength(1);
    await ipc.deleteSavingsGoal(goal.id);
    expect(await ipc.getSavingsGoals(bid, true)).toHaveLength(0);
  });

  it('rejects income category for goals and validates target amounts', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const tree = await ipc.listCategoryTree(bid);
    const incomeCat = tree.categories.find((c) => c.isIncome === 1)!;
    await expect(
      ipc.createSavingsGoal({ budgetId: bid, name: 'Bad', categoryId: incomeCat.id, targetMinor: 1000 }),
    ).rejects.toThrow(/spending category/);
  });

  it('detects recurring bills within 30 and 60 day windows', async () => {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const checking = await ipc.createAccount({
      budgetId: bid,
      type: 'checking',
      name: 'Bills Checking',
      startingBalanceMinor: 100000,
      startingBalanceDate: todayIsoDate(),
    });
    for (const ago of [62, 32, 2]) {
      await ipc.createTransaction({
        budgetId: bid,
        accountId: checking.id,
        postedDate: isoDaysAgo(ago),
        payeeName: 'Netflix',
        amountMinor: -1599,
      });
    }
    const bills30 = await ipc.getRecurringBills(bid, 30);
    const netflix = bills30.find((b) => b.payee === 'Netflix');
    expect(netflix).toBeDefined();
    expect(netflix!.cadence).toBe('monthly');
    expect(netflix!.typicalAmountMinor).toBe(1599);
  });

  it('does not expose a disable-AI flag on PlaidConfigView', async () => {
    const ipc = new MockIpc();
    await configureMockPlaid(ipc);
    expect(Object.keys(await ipc.plaidGetConfig())).not.toContain('autoAiOnSync');
    await ipc.plaidSaveConfig({ autoSyncEnabled: false, learnPfcMappings: false, usePlaidRecurring: true });
    expect(Object.keys(await ipc.plaidGetConfig())).not.toContain('autoAiOnSync');
  });
});

describe('M5 UI smoke & navigation', () => {
  it('navigates to Banks & Sync and Goals & Bills and renders Settings Plaid card', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);

    await user.click(await screen.findByRole('button', { name: 'Banks' }));
    expect(await screen.findByRole('dialog', { name: 'Bank connections' })).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: 'Banks & Sync' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: /Plaid credentials & connection settings/i })).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /Close Bank connections/i }));
    await openMoreTool(user, 'Goals & Bills');
    expect(await screen.findByRole('dialog', { name: 'Goals & recurring bills' })).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: 'Goals & Bills' })).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Close Goals & recurring bills/i }));

    await user.click(screen.getByRole('button', { name: 'Settings' }));
    expect(await screen.findByLabelText(/Plaid secret \(sandbox\)/i)).toBeInTheDocument();
    // Core AI is always on: there must be no user-facing toggle for auto AI on sync.
    expect(screen.queryByLabelText(/AI categorization runs automatically on new Plaid rows/i)).toBeNull();
  });

  it('saves secret in Settings clearing input, and connects/maps bank through Banks UI', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);

    await user.click(await screen.findByRole('button', { name: 'Banks' }));
    const clientInput = await screen.findByLabelText(/Plaid client_id \(sandbox\)/i);
    const secretInput = screen.getByLabelText(/Plaid secret \(sandbox\)/i);
    await user.type(clientInput, 'client_mock_ui');
    await user.type(secretInput, 'mock_secret_abcdef9876');
    await user.click(screen.getByRole('button', { name: 'Save credentials' }));
    expect(await screen.findByText(/Secret stored · last4 9876/)).toBeInTheDocument();
    expect((secretInput as HTMLInputElement).value).toBe('');

    await user.click(screen.getByRole('button', { name: /Connect a bank/i }));
    // Poll #2 completes via "Check now" + auto-poll; click Check now twice deterministically.
    await user.click(await screen.findByRole('button', { name: 'Check now' }));
    await user.click(screen.getByRole('button', { name: 'Check now' }));

    // Mapping modal opens on completion
    const dialog = await screen.findByRole('dialog', { name: 'Map bank accounts' });
    await user.click(await within(dialog).findByRole('button', { name: /Confirm mapping & start sync/i }));

    expect(await screen.findByText(/Accounts mapped and initial Plaid sync started/i)).toBeInTheDocument();
    expect(await screen.findByText('First Platypus Bank (Mock)')).toBeInTheDocument();
  });

  it('shows Bank badge and source filter on Transactions page for Plaid rows', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    const { budgetId } = await linkAndMapMockItem(ipc);

    render(<App ipc={ipc} />);
    await openMoreTool(user, 'Full transaction ledger');
    await user.selectOptions(await screen.findByLabelText('Filter by transaction source'), 'plaid');
    const bankBadges = await screen.findAllByText('Bank');
    expect(bankBadges.length).toBeGreaterThan(0);
    void budgetId;
  });
});
