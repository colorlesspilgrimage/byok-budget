import { describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { MockIpc } from '../lib/mockIpc';
import { formatBankSyncSummaries } from '../lib/bankSummary';
import { plaidAdapter, simplefinAdapter } from '../lib/bankProviders';
import { AccountMappingModal } from '../components/banks/AccountMappingModal';

describe('formatBankSyncSummaries', () => {
  it('formats Plaid success and failure summaries with labels and codes', () => {
    const ok = formatBankSyncSummaries('plaid', [
      { id: 'item-1', addedCount: 3, modifiedCount: 2 },
    ]);
    expect(ok.ok).toBe(true);
    expect(ok.text).toContain('Plaid sync finished for 1 item(s)');
    expect(ok.text).toContain('3 added, 2 modified');

    const failed = formatBankSyncSummaries(
      'plaid',
      [
        {
          id: 'item-1',
          addedCount: 0,
          modifiedCount: 0,
          errorCode: 'INSTITUTION_UNAVAILABLE',
          errorMessage: 'Institution temporarily unavailable',
        },
        { id: 'item-2', addedCount: 1, modifiedCount: 0 },
      ],
      (id) => (id === 'item-1' ? 'First Bank' : 'Second Bank'),
    );
    expect(failed.ok).toBe(false);
    expect(failed.failedCount).toBe(1);
    expect(failed.text).toContain('First Bank: Institution temporarily unavailable (INSTITUTION_UNAVAILABLE)');
    expect(failed.text).toContain('1 other item(s) synced successfully (1 added, 0 modified)');
  });

  it('formats SimpleFIN success and re-authentication summaries', () => {
    const ok = formatBankSyncSummaries('simplefin', [
      { id: 'conn-1', addedCount: 4, modifiedCount: 1, status: 'ok' },
    ]);
    expect(ok.ok).toBe(true);
    expect(ok.text).toBe('SimpleFIN sync finished: 4 added, 1 modified.');

    const reauth = formatBankSyncSummaries('simplefin', [
      { id: 'conn-1', addedCount: 0, modifiedCount: 0, status: 'needs_reauth' },
    ]);
    expect(reauth.ok).toBe(false);
    expect(reauth.text).toContain('SimpleFIN sync needs re-authentication');
  });
});

describe('bank provider adapters', () => {
  it('maps SimpleFIN mapping rows and surfaces initial sync failures from the connection', async () => {
    const ipc = new MockIpc();
    const budgetId = (await ipc.listBudgets())[0].id;
    const conn = await ipc.simplefinConnectToken('demo-setup-token-1234', budgetId);
    const rows = await simplefinAdapter.listMapping(ipc, conn.connectionId, budgetId);
    expect(rows).toHaveLength(2);
    expect(rows[0].externalId).toMatch(/^sfin-acc-/);

    vi.spyOn(ipc, 'simplefinConfirmAccountMapping').mockResolvedValue({
      connectionId: conn.connectionId,
      addedCount: 0,
      modifiedCount: 0,
      mergedPendingCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      status: 'needs_reauth',
      durationMs: 1,
      alreadyInProgress: false,
    });
    vi.spyOn(ipc, 'simplefinListConnections').mockResolvedValue([
      {
        connectionId: conn.connectionId,
        label: 'SimpleFIN Bridge (Mock)',
        status: 'needs_reauth',
        lastSyncAt: null,
        lastErrorCode: 'needs_reauth',
        lastErrorMessage: 'Re-authenticate in SimpleFIN Bridge',
        consecutiveErrors: 1,
        linkedAccountCount: 0,
        accounts: [],
        lastSyncSummary: null,
      },
    ]);

    const result = await simplefinAdapter.confirmMapping(
      ipc,
      conn.connectionId,
      rows.map((r) => ({
        externalId: r.externalId,
        action: 'create_new',
        accountType: r.suggestedAccountType,
        trackingMode: 'budget',
      })),
      budgetId,
    );
    expect(result.errorMessage).toBe('Re-authenticate in SimpleFIN Bridge');
    expect(result.errorCode).toBe('needs_reauth');
  });

  it('falls back to a generic SimpleFIN attention message when no connection error is stored', async () => {
    const ipc = new MockIpc();
    vi.spyOn(ipc, 'simplefinConfirmAccountMapping').mockResolvedValue({
      connectionId: 'conn-x',
      addedCount: 0,
      modifiedCount: 0,
      mergedPendingCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      status: 'error',
      durationMs: 1,
      alreadyInProgress: false,
    });
    vi.spyOn(ipc, 'simplefinListConnections').mockResolvedValue([]);
    const result = await simplefinAdapter.confirmMapping(
      ipc,
      'conn-x',
      [{ externalId: 'acc-1', action: 'create_new', accountType: 'checking', trackingMode: 'budget' }],
      'budget-x',
    );
    expect(result.errorMessage).toBe('SimpleFIN sync needs attention');
    expect(result.errorCode).toBe('error');
  });

  it('maps Plaid confirm failures through the adapter', async () => {
    const ipc = new MockIpc();
    vi.spyOn(ipc, 'plaidConfirmAccountMapping').mockResolvedValue({
      itemId: 'item-1',
      addedCount: 0,
      modifiedCount: 0,
      removedCount: 0,
      mergedPendingCount: 0,
      tombstonedCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      transactionsUpdateStatus: 'ACTIVE',
      durationMs: 1,
      alreadyInProgress: false,
      errorCode: 'INSTITUTION_UNAVAILABLE',
      errorMessage: 'Institution temporarily unavailable',
    });
    const result = await plaidAdapter.confirmMapping(
      ipc,
      'item-1',
      [{ externalId: 'pa_1', action: 'create_new', accountType: 'checking', trackingMode: 'budget' }],
      'budget-1',
    );
    expect(result).toEqual({
      errorMessage: 'Institution temporarily unavailable',
      errorCode: 'INSTITUTION_UNAVAILABLE',
    });
  });
});

describe('shared AccountMappingModal with SimpleFIN', () => {
  it('surfaces an initial sync failure instead of closing silently', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgetId = (await ipc.listBudgets())[0].id;
    const conn = await ipc.simplefinConnectToken('demo-setup-token-1234', budgetId);
    vi.spyOn(ipc, 'simplefinConfirmAccountMapping').mockResolvedValue({
      connectionId: conn.connectionId,
      addedCount: 0,
      modifiedCount: 0,
      mergedPendingCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      status: 'needs_reauth',
      durationMs: 1,
      alreadyInProgress: false,
    });
    vi.spyOn(ipc, 'simplefinListConnections').mockResolvedValue([
      {
        connectionId: conn.connectionId,
        label: 'SimpleFIN Bridge (Mock)',
        status: 'needs_reauth',
        lastSyncAt: null,
        lastErrorCode: 'needs_reauth',
        lastErrorMessage: 'Re-authenticate in SimpleFIN Bridge',
        consecutiveErrors: 1,
        linkedAccountCount: 0,
        accounts: [],
        lastSyncSummary: null,
      },
    ]);
    const onClose = vi.fn();
    const onConfirmed = vi.fn();

    render(
      <AccountMappingModal
        adapter={simplefinAdapter}
        ipc={ipc}
        budgetId={budgetId}
        currencyCode="USD"
        connectionId={conn.connectionId}
        institutionName={conn.institutionName}
        onClose={onClose}
        onConfirmed={onConfirmed}
      />,
    );

    const dialog = await screen.findByRole('dialog', { name: 'Map SimpleFIN bank accounts' });
    // Shared modal exposes the ignored tracking option and the empty local-account placeholder.
    const actionSelect = (await screen.findAllByLabelText(/Mapping action /))[0];
    await user.selectOptions(actionSelect, 'link_existing');
    expect(await screen.findByRole('option', { name: 'No local accounts' })).toBeInTheDocument();
    expect((await screen.findAllByRole('option', { name: 'Ignored' })).length).toBeGreaterThan(0);
    void dialog;

    await user.click(screen.getByRole('button', { name: /Confirm mapping & start sync/i }));

    const alert = await waitFor(() => screen.getByRole('alert'));
    expect(alert.textContent).toContain('initial sync failed');
    expect(alert.textContent).toContain('Re-authenticate in SimpleFIN Bridge');
    expect(onConfirmed).toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });
});
