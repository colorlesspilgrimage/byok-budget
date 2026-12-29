import { describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MockIpc } from '../lib/mockIpc';
import { MockIpcError, todayIsoDate } from '../lib/money';
import { SimpleFinSection } from '../components/simplefin/SimpleFinSection';
import { BanksPage } from '../components/plaid/BanksPage';

async function firstBudgetId(ipc: MockIpc): Promise<string> {
  return (await ipc.listBudgets())[0].id;
}

async function connectAndCreateAccounts(ipc: MockIpc, budgetId: string, token = 'demo-setup-token-1234') {
  const res = await ipc.simplefinConnectToken(token, budgetId);
  const rows = await ipc.simplefinListAccountMapping(res.connectionId, budgetId);
  const summary = await ipc.simplefinConfirmAccountMapping(
    res.connectionId,
    rows.map((r) => ({
      simplefinAccountId: r.simplefinAccountId,
      action: 'create_new' as const,
      accountType: r.suggestedAccountType,
      trackingMode: 'budget',
    })),
    budgetId,
  );
  return { ...res, summary, rows };
}

describe('SimpleFIN mock IPC contract', () => {
  it('returns config defaults and rejects out-of-range config patches', async () => {
    const ipc = new MockIpc();
    expect(await ipc.simplefinGetConfig()).toEqual({
      historyDays: 90,
      includePending: false,
      autoSyncEnabled: true,
      syncIntervalMinutes: 1440,
    });

    await expect(ipc.simplefinSaveConfig({ syncIntervalMinutes: 30 })).rejects.toBeInstanceOf(MockIpcError);
    await expect(ipc.simplefinSaveConfig({ historyDays: 120 })).rejects.toBeInstanceOf(MockIpcError);
    await expect(ipc.simplefinSaveConfig({ syncIntervalMinutes: 60, historyDays: 30 })).resolves.toMatchObject({
      syncIntervalMinutes: 60,
      historyDays: 30,
    });
  });

  it('connects a token, lists 2 unmapped accounts, and never exposes credentials', async () => {
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const token = 'setup-pass-secret-token-9999';
    const res = await ipc.simplefinConnectToken(token, budgetId);
    expect(res.connectionId).toBeTruthy();
    expect(res.accountCount).toBe(2);
    expect(res.institutionName).toBeTruthy();

    const connections = await ipc.simplefinListConnections();
    expect(connections).toHaveLength(1);
    expect(connections[0].linkedAccountCount).toBe(0);
    expect(connections[0].accounts).toHaveLength(2);
    expect(connections[0].accounts.every((a) => a.linkedLocalAccountId === null)).toBe(true);
    expect(connections[0].accounts.map((a) => a.simplefinAccountId).sort()).toEqual([
      'sfin-acc-check',
      'sfin-acc-sav',
    ]);
    expect(JSON.stringify(connections)).not.toContain(token);
    expect(JSON.stringify(connections)).not.toContain('pass');
    expect(JSON.stringify(connections)).not.toContain('simplefin://');
    expect(JSON.stringify(connections)).not.toContain('bridge.simplefin.org');

    await expect(ipc.simplefinConnectToken('   ', budgetId)).rejects.toBeInstanceOf(MockIpcError);
    await expect(ipc.simplefinConnectToken('reauth-fail-token', budgetId)).rejects.toBeInstanceOf(MockIpcError);
  });

  it('maps accounts, syncs deterministic transactions idempotently, and filters by simplefin source', async () => {
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const { connectionId, summary } = await connectAndCreateAccounts(ipc, budgetId);
    expect(summary.status).toBe('ok');
    expect(summary.addedCount).toBeGreaterThan(0);

    const rows = await ipc.listTransactions(budgetId, { source: 'simplefin', limit: 100, offset: 0 });
    expect(rows.totalCount).toBe(summary.addedCount);
    expect(rows.items.every((t) => t.source === 'simplefin')).toBe(true);
    expect(rows.items.map((t) => t.rawPayee)).toEqual(
      expect.arrayContaining(['Grocery Market', 'Coffee Shop', 'Hardware Store']),
    );
    const hardware = rows.items.find((t) => t.rawPayee === 'Hardware Store')!;
    expect(hardware.amountMinor).toBe(-1899);
    expect(hardware.reviewStatus).toBe('needs_review');

    const again = await ipc.simplefinSyncNow(connectionId);
    expect(again[0].status).toBe('ok');
    expect(again[0].addedCount).toBe(0);

    const connections = await ipc.simplefinListConnections();
    expect(connections[0].linkedAccountCount).toBe(2);
  });

  it('simulates re-authentication and reconnect clears status', async () => {
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const { connectionId } = await connectAndCreateAccounts(ipc, budgetId);
    ipc.simulateSimplefinReauth(connectionId);
    const blocked = await ipc.simplefinSyncNow(connectionId);
    expect(blocked[0].status).toBe('needs_reauth');
    expect(blocked[0].addedCount).toBe(0);

    const summary = await ipc.simplefinReconnectToken(connectionId, 'fresh-setup-token-5678');
    expect(summary.status).toBe('ok');
    const list = await ipc.simplefinListConnections();
    expect(list[0].status).toBe('active');
  });
});

describe('SimpleFIN UI flow', () => {
  it('connects via setup token, opens mapping modal, confirms and shows notices', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const onDataChanged = vi.fn();
    render(
      <SimpleFinSection
        ipc={ipc}
        budgetId={budgetId}
        currencyCode="USD"
        onDataChanged={onDataChanged}
      />,
    );

    const tokenInput = await screen.findByLabelText('SimpleFIN setup token');
    await user.type(tokenInput, 'demo-setup-token-1234');
    await user.click(screen.getByRole('button', { name: 'Connect with SimpleFIN' }));

    const dialog = await screen.findByRole('dialog', { name: 'Map SimpleFIN bank accounts' });
    expect((tokenInput as HTMLInputElement).value).toBe('');
    const confirm = await within(dialog).findByRole('button', {
      name: /Confirm mapping & start sync/i,
    });
    await user.click(confirm);

    expect(
      await screen.findByText(/SimpleFIN accounts mapped and initial sync finished/i),
    ).toBeInTheDocument();
    expect(await screen.findByText('SimpleFIN Bridge (Mock)')).toBeInTheDocument();
    await waitFor(() => expect(onDataChanged).toHaveBeenCalled());

    const rows = await ipc.listTransactions(budgetId, {
      source: 'simplefin',
      limit: 100,
      offset: 0,
    });
    expect(rows.totalCount).toBeGreaterThan(0);

    const connections = await ipc.simplefinListConnections();
    expect(connections[0].linkedAccountCount).toBe(2);
    expect(await screen.findByText(/2 linked account/)).toBeInTheDocument();
  });

  it('syncs now and reports summary notice', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const { connectionId } = await connectAndCreateAccounts(ipc, budgetId);
    const onDataChanged = vi.fn();
    render(
      <SimpleFinSection
        ipc={ipc}
        budgetId={budgetId}
        currencyCode="USD"
        onDataChanged={onDataChanged}
      />,
    );

    const syncBtn = await screen.findByRole('button', {
      name: 'Sync SimpleFIN connection SimpleFIN Bridge (Mock)',
    });
    await user.click(syncBtn);
    expect(
      await screen.findByText(/SimpleFIN sync finished: 0 added, 0 modified\./),
    ).toBeInTheDocument();
    await waitFor(() => expect(onDataChanged).toHaveBeenCalled());
    void connectionId;
  });

  it('shows reauth alert and reconnect restores active status', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    await ipc.simplefinConnectToken('needs-reauth-token-1234', budgetId);
    render(<SimpleFinSection ipc={ipc} budgetId={budgetId} currencyCode="USD" />);

    expect(
      await screen.findByText('SimpleFIN connection needs re-authentication'),
    ).toBeInTheDocument();
    const reconnectInput = screen.getByLabelText('Reconnect SimpleFIN setup token');
    await user.type(reconnectInput, 'fresh-setup-token-5678');
    await user.click(screen.getByRole('button', { name: 'Reconnect' }));

    await waitFor(async () => {
      const list = await ipc.simplefinListConnections();
      expect(list[0].status).toBe('active');
    });
    expect(await screen.findByText('active')).toBeInTheDocument();
    expect(
      screen.queryByText('SimpleFIN connection needs re-authentication'),
    ).not.toBeInTheDocument();
  });

  it('disconnect delete_imported_history removes only SimpleFIN rows and keeps manual rows', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    const { connectionId } = await connectAndCreateAccounts(ipc, budgetId);
    const connections = await ipc.simplefinListConnections();
    const linkedId = connections[0].accounts.find((a) => a.linkedLocalAccountId)!.linkedLocalAccountId!;
    const manual = await ipc.createTransaction({
      budgetId,
      accountId: linkedId,
      postedDate: todayIsoDate(),
      payeeName: 'Manual Coffee',
      amountMinor: -250,
    });
    const onDataChanged = vi.fn();
    render(
      <SimpleFinSection
        ipc={ipc}
        budgetId={budgetId}
        currencyCode="USD"
        onDataChanged={onDataChanged}
      />,
    );

    expect(await screen.findByText('SimpleFIN Bridge (Mock)')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Disconnect' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Disconnect SimpleFIN connection',
    });
    await user.click(
      within(dialog).getByLabelText(/Also delete imported SimpleFIN transactions/i),
    );
    await user.click(within(dialog).getByRole('button', { name: 'Disconnect' }));

    expect(
      await screen.findByText(/Deleted \d+ imported SimpleFIN row\(s\)/),
    ).toBeInTheDocument();
    expect(
      await screen.findByText(/No SimpleFIN connections yet/),
    ).toBeInTheDocument();
    await waitFor(() => expect(onDataChanged).toHaveBeenCalled());

    const simplefinRows = await ipc.listTransactions(budgetId, {
      source: 'simplefin',
      limit: 100,
      offset: 0,
    });
    expect(simplefinRows.totalCount).toBe(0);
    const remaining = await ipc.listTransactions(budgetId, { limit: 200, offset: 0 });
    expect(remaining.items.find((t) => t.id === manual.id)).toBeDefined();
    expect((await ipc.simplefinListConnections())).toHaveLength(0);
    void connectionId;
  });

  it('disconnect keep_history retains imported SimpleFIN rows', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    await connectAndCreateAccounts(ipc, budgetId);
    render(<SimpleFinSection ipc={ipc} budgetId={budgetId} currencyCode="USD" />);

    expect(await screen.findByText('SimpleFIN Bridge (Mock)')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Disconnect' }));
    const dialog = await screen.findByRole('dialog', {
      name: 'Disconnect SimpleFIN connection',
    });
    await user.click(within(dialog).getByRole('button', { name: 'Disconnect' }));

    expect(await screen.findByText(/Local history kept/i)).toBeInTheDocument();
    const rows = await ipc.listTransactions(budgetId, {
      source: 'simplefin',
      limit: 100,
      offset: 0,
    });
    expect(rows.totalCount).toBeGreaterThan(0);
  });

  it('renders inside BanksPage alongside Plaid', async () => {
    const ipc = new MockIpc();
    const budgetId = await firstBudgetId(ipc);
    render(<BanksPage ipc={ipc} budgetId={budgetId} currencyCode="USD" />);
    expect(await screen.findByRole('heading', { name: 'Banks & Sync' })).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: 'SimpleFIN Bank Sync' })).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: /Plaid credentials/i })).toBeInTheDocument();
  });
});
