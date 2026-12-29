import type {
  Account,
  AccountType,
  Budget,
  SimplefinAccountMappingRow,
  SimplefinAccountView,
  SimplefinConfigPatch,
  SimplefinConfigView,
  SimplefinConnectResult,
  SimplefinConnectionView,
  SimplefinDisconnectResult,
  SimplefinMappingDecision,
  SimplefinSyncSummary,
} from '../types';
import type { MockBudgetState } from './mockEngine';
import { MockIpcError, todayIsoDate } from './money';

interface MockSimplefinAccountInternal {
  simplefinAccountId: string;
  name: string;
  institutionName: string;
  currency: string;
  balanceMinor: number;
  availableBalanceMinor: number | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
}

interface MockSimplefinConnectionInternal {
  connectionId: string;
  label: string;
  status: SimplefinConnectionView['status'];
  lastSyncAt: string | null;
  lastErrorCode: string | null;
  lastErrorMessage: string | null;
  consecutiveErrors: number;
  accounts: MockSimplefinAccountInternal[];
  lastSyncSummary: SimplefinSyncSummary | null;
  /** Last4 of the setup token only — never the token or access URL. */
  tokenLast4: string | null;
}

export interface MockSimplefinHost {
  getState(budgetId: string): MockBudgetState;
  getBudget(budgetId: string): Budget;
  listBudgetsRaw(): Budget[];
  nextUid(prefix: string): string;
  runMutation<T>(
    budgetId: string,
    description: string,
    fn: (s: MockBudgetState, b: Budget) => T,
    source?: string,
    out?: { changeBatchId: string | null },
  ): T;
  createAccount(input: {
    budgetId: string;
    type: AccountType;
    name: string;
    mask?: string | null;
    startingBalanceMinor?: number | null;
    startingBalanceDate?: string | null;
    includeInBudget?: boolean | null;
  }): Promise<Account>;
}

function nowIso(): string {
  return new Date().toISOString();
}

const MOCK_INSTITUTION = 'Mock SimpleFIN Credit Union';
const MOCK_LABEL = 'SimpleFIN Bridge (Mock)';

function mockAccounts(): MockSimplefinAccountInternal[] {
  return [
    {
      simplefinAccountId: 'sfin-acc-check',
      name: 'Checking',
      institutionName: MOCK_INSTITUTION,
      currency: 'USD',
      balanceMinor: 250_000,
      availableBalanceMinor: 250_000,
      trackingMode: 'budget',
      linkedLocalAccountId: null,
    },
    {
      simplefinAccountId: 'sfin-acc-sav',
      name: 'Savings',
      institutionName: MOCK_INSTITUTION,
      currency: 'USD',
      balanceMinor: 150_000,
      availableBalanceMinor: 150_000,
      trackingMode: 'budget',
      linkedLocalAccountId: null,
    },
  ];
}

function suggestedAccountTypeFor(name: string | null): AccountType {
  const lower = (name ?? '').toLowerCase();
  if (lower.includes('credit') || lower.includes('card')) return 'credit_card';
  if (lower.includes('saving')) return 'savings';
  return 'checking';
}

export class MockSimplefinService {
  private readonly host: MockSimplefinHost;

  private config: SimplefinConfigView = {
    historyDays: 90,
    includePending: false,
    autoSyncEnabled: true,
    syncIntervalMinutes: 1440,
  };

  private readonly connections = new Map<string, MockSimplefinConnectionInternal>();

  constructor(host: MockSimplefinHost) {
    this.host = host;
  }

  private validateToken(token: string): string {
    const trimmed = token.trim();
    if (!trimmed) throw new MockIpcError('validation_error', 'SimpleFIN setup token must not be empty');
    if (trimmed.length < 4) throw new MockIpcError('validation_error', 'SimpleFIN setup token is too short');
    if (trimmed.includes('reauth-fail')) {
      throw new MockIpcError('validation_error', 'SimpleFIN Bridge rejected the setup token');
    }
    // Tokens are base64 claim URLs in the real protocol; accept any plausible string.
    try {
      const decoded = atob(trimmed);
      if (decoded) {
        // Deliberately discard decoded contents — never retain credentials in mock state.
      }
    } catch {
      // Not base64 — fine, mock accepts arbitrary plausible tokens.
    }
    return trimmed;
  }

  async simplefinGetConfig(): Promise<SimplefinConfigView> {
    return { ...this.config };
  }

  async simplefinSaveConfig(patch: SimplefinConfigPatch): Promise<SimplefinConfigView> {
    if (patch.syncIntervalMinutes !== undefined && patch.syncIntervalMinutes !== null) {
      if (!Number.isFinite(patch.syncIntervalMinutes) || patch.syncIntervalMinutes < 60) {
        throw new MockIpcError('validation_error', 'syncIntervalMinutes must be at least 60');
      }
      this.config.syncIntervalMinutes = patch.syncIntervalMinutes;
    }
    if (patch.historyDays !== undefined && patch.historyDays !== null) {
      if (!Number.isFinite(patch.historyDays) || patch.historyDays < 1 || patch.historyDays > 90) {
        throw new MockIpcError('validation_error', 'historyDays must be between 1 and 90');
      }
      this.config.historyDays = patch.historyDays;
    }
    if (patch.autoSyncEnabled !== undefined && patch.autoSyncEnabled !== null) {
      this.config.autoSyncEnabled = patch.autoSyncEnabled;
    }
    if (patch.includePending !== undefined && patch.includePending !== null) {
      this.config.includePending = patch.includePending;
    }
    return this.simplefinGetConfig();
  }

  async simplefinConnectToken(token: string, _budgetId?: string | null): Promise<SimplefinConnectResult> {
    const trimmed = this.validateToken(token);
    const connectionId = this.host.nextUid('sfin-conn');
    const needsReauth = trimmed.includes('needs-reauth');
    const conn: MockSimplefinConnectionInternal = {
      connectionId,
      label: MOCK_LABEL,
      status: needsReauth ? 'needs_reauth' : 'active',
      lastSyncAt: null,
      lastErrorCode: needsReauth ? 'con.auth' : null,
      lastErrorMessage: needsReauth ? 'Authentication required' : null,
      consecutiveErrors: needsReauth ? 1 : 0,
      accounts: mockAccounts(),
      lastSyncSummary: null,
      tokenLast4: trimmed.slice(-4),
    };
    this.connections.set(connectionId, conn);
    return {
      connectionId,
      institutionName: MOCK_INSTITUTION,
      accountCount: conn.accounts.length,
    };
  }

  private findBudgetForMapping(budgetId?: string | null): Budget {
    const b = budgetId ? this.host.getBudget(budgetId) : this.host.listBudgetsRaw()[0];
    if (!b) throw new MockIpcError('validation_error', 'create a budget before linking bank accounts');
    return b;
  }

  private localBalanceFor(state: MockBudgetState, localAccountId: string | null): number | null {
    if (!localAccountId) return null;
    const acct = state.accounts.find((a) => a.id === localAccountId);
    if (!acct) return null;
    return state.txns
      .filter((t) => t.accountId === acct.id && t.sourceDeletedAt === null && t.pending === 0)
      .reduce((sum, t) => sum + t.amountMinor, 0);
  }

  private localBalanceAcrossBudgets(localAccountId: string | null): number | null {
    if (!localAccountId) return null;
    for (const b of this.host.listBudgetsRaw()) {
      const s = this.host.getState(b.id);
      const val = this.localBalanceFor(s, localAccountId);
      if (val !== null) return val;
    }
    return null;
  }

  private mappingRowFor(
    conn: MockSimplefinConnectionInternal,
    acct: MockSimplefinAccountInternal,
    budget: Budget,
  ): SimplefinAccountMappingRow {
    const s = this.host.getState(budget.id);
    const name = acct.name ?? '';
    const targetName = name.toLowerCase();
    let suggestedLocalId: string | null = null;
    if (targetName) {
      const match = s.accounts.find(
        (a) =>
          a.isClosed === 0 &&
          (a.name.toLowerCase().includes(targetName) || targetName.includes(a.name.toLowerCase())),
      );
      if (match) suggestedLocalId = match.id;
    }
    const linked = acct.linkedLocalAccountId;
    const duplicateWarning = Boolean(
      linked && conn.accounts.some((other) => other !== acct && other.linkedLocalAccountId === linked),
    );
    return {
      simplefinAccountId: acct.simplefinAccountId,
      name: acct.name,
      institutionName: acct.institutionName,
      currency: acct.currency,
      balanceMinor: acct.balanceMinor,
      availableBalanceMinor: acct.availableBalanceMinor,
      trackingMode: acct.trackingMode,
      linkedLocalAccountId: linked,
      localBalanceMinor: this.localBalanceFor(s, linked),
      suggestedAction: linked ? 'link_existing' : suggestedLocalId ? 'link_existing' : 'create_new',
      suggestedLocalAccountId: linked ?? suggestedLocalId,
      suggestedAccountType: suggestedAccountTypeFor(acct.name),
      suggestedTrackingMode: 'budget',
      duplicateWarning,
    };
  }

  private accountViewFor(acct: MockSimplefinAccountInternal): SimplefinAccountView {
    return {
      simplefinAccountId: acct.simplefinAccountId,
      name: acct.name,
      institutionName: acct.institutionName,
      currency: acct.currency,
      balanceMinor: acct.balanceMinor,
      availableBalanceMinor: acct.availableBalanceMinor,
      trackingMode: acct.trackingMode,
      linkedLocalAccountId: acct.linkedLocalAccountId,
      localBalanceMinor: this.localBalanceAcrossBudgets(acct.linkedLocalAccountId),
    };
  }

  private connectionView(conn: MockSimplefinConnectionInternal): SimplefinConnectionView {
    const accounts = conn.accounts.map((a) => this.accountViewFor(a));
    return {
      connectionId: conn.connectionId,
      label: conn.label,
      status: conn.status,
      lastSyncAt: conn.lastSyncAt,
      lastErrorCode: conn.lastErrorCode,
      lastErrorMessage: conn.lastErrorMessage,
      consecutiveErrors: conn.consecutiveErrors,
      linkedAccountCount: accounts.filter((a) => a.linkedLocalAccountId !== null).length,
      accounts,
      lastSyncSummary: conn.lastSyncSummary ? structuredClone(conn.lastSyncSummary) : null,
    };
  }

  async simplefinListConnections(): Promise<SimplefinConnectionView[]> {
    return [...this.connections.values()].map((c) => this.connectionView(c));
  }

  async simplefinListAccountMapping(
    connectionId: string,
    budgetId?: string | null,
  ): Promise<SimplefinAccountMappingRow[]> {
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    const b = this.findBudgetForMapping(budgetId);
    return conn.accounts.map((a) => this.mappingRowFor(conn, a, b));
  }

  async simplefinConfirmAccountMapping(
    connectionId: string,
    decisions: SimplefinMappingDecision[],
    budgetId?: string | null,
  ): Promise<SimplefinSyncSummary> {
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    const b = this.findBudgetForMapping(budgetId);

    for (const d of decisions) {
      const pa = conn.accounts.find((a) => a.simplefinAccountId === d.simplefinAccountId);
      if (!pa) throw new MockIpcError('validation_error', `unknown SimpleFIN account ${d.simplefinAccountId}`);
      if (d.action === 'ignore') {
        pa.trackingMode = 'ignored';
        pa.linkedLocalAccountId = null;
        continue;
      }
      const trackingMode = d.trackingMode ?? pa.trackingMode ?? 'budget';
      pa.trackingMode = trackingMode;
      if (d.action === 'link_existing') {
        const localId = d.localAccountId ?? null;
        if (!localId) throw new MockIpcError('validation_error', 'localAccountId is required for link_existing');
        const state = this.host.getState(b.id);
        if (!state.accounts.some((a) => a.id === localId)) {
          throw new MockIpcError('validation_error', `local account ${localId} not found in budget`);
        }
        pa.linkedLocalAccountId = localId;
      } else if (d.action === 'create_new') {
        const acctType = (d.accountType as AccountType | undefined) ?? suggestedAccountTypeFor(pa.name);
        const created = await this.host.createAccount({
          budgetId: b.id,
          type: acctType,
          name: pa.name,
          startingBalanceMinor: 0,
          startingBalanceDate: todayIsoDate(),
          includeInBudget: trackingMode === 'budget' && acctType !== 'loan',
        });
        pa.linkedLocalAccountId = created.id;
      } else {
        throw new MockIpcError('validation_error', `invalid mapping action '${d.action}'`);
      }
    }

    conn.status = 'active';
    conn.lastErrorCode = null;
    conn.lastErrorMessage = null;
    conn.consecutiveErrors = 0;
    return this.doSync(conn.connectionId);
  }

  private findBudgetAndStateForLocal(
    localAccountId: string,
  ): { budget: Budget; state: MockBudgetState; localAccount: Account } | null {
    for (const b of this.host.listBudgetsRaw()) {
      const s = this.host.getState(b.id);
      const localAccount = s.accounts.find((a) => a.id === localAccountId);
      if (localAccount) return { budget: b, state: s, localAccount };
    }
    return null;
  }

  private doSync(connectionId: string): SimplefinSyncSummary {
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    const summary: SimplefinSyncSummary = {
      connectionId,
      addedCount: 0,
      modifiedCount: 0,
      mergedPendingCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      status: 'ok',
      durationMs: 1,
      alreadyInProgress: false,
    };

    if (conn.status === 'needs_reauth') {
      summary.status = 'needs_reauth';
      conn.lastSyncSummary = structuredClone(summary);
      return summary;
    }

    for (const pa of conn.accounts) {
      if (pa.trackingMode === 'ignored' || !pa.linkedLocalAccountId) {
        summary.skippedAccountCount += 1;
        continue;
      }
      const located = this.findBudgetAndStateForLocal(pa.linkedLocalAccountId);
      if (!located) {
        summary.skippedAccountCount += 1;
        continue;
      }
      const { budget, localAccount } = located;
      if (pa.currency && budget.currencyCode && pa.currency !== budget.currencyCode) {
        summary.skippedCurrencyCount += 1;
        continue;
      }

      const samples: Array<{ key: string; payee: string; amountMinor: number; categoryName: string | null }> = [
        { key: '1', payee: 'Grocery Market', amountMinor: -4250, categoryName: 'Groceries' },
        { key: '2', payee: 'Coffee Shop', amountMinor: -575, categoryName: 'Dining Out' },
        { key: '3', payee: 'Hardware Store', amountMinor: -1899, categoryName: null },
      ];
      if (this.config.includePending) {
        samples.push({ key: 'p1', payee: 'Pending Card Authorization', amountMinor: -1200, categoryName: null });
      }

      this.host.runMutation(
        budget.id,
        `SimpleFIN sync ${pa.name}`,
        (s) => {
          const local = s.accounts.find((a) => a.id === localAccount.id);
          if (!local) return;
          const date = todayIsoDate();
          const uncatId =
            s.categories.find((c) => c.name === 'Uncategorized' && c.isIncome === 0 && c.isCreditCardPayment === 0)
              ?.id ?? null;
          for (const sample of samples) {
            const externalId = `sfin-txn-${connectionId}-${pa.simplefinAccountId}-${sample.key}`;
            if (s.txns.some((t) => t.accountId === local.id && t.externalId === externalId && t.sourceDeletedAt === null)) {
              continue;
            }
            const isPending = sample.key.startsWith('p');
            const categoryId = isPending
              ? uncatId
              : (s.categories.find(
                  (c) =>
                    sample.categoryName !== null &&
                    c.name === sample.categoryName &&
                    c.isIncome === 0 &&
                    c.isCreditCardPayment === 0,
                )?.id ?? uncatId);
            const mappedUser = !isPending && categoryId !== null && categoryId !== uncatId;
            const now = nowIso();
            s.txns.push({
              id: this.host.nextUid('txn'),
              budgetId: budget.id,
              accountId: local.id,
              postedDate: date,
              amountMinor: sample.amountMinor,
              payeeId: null,
              rawPayee: sample.payee,
              normalizedPayee: sample.payee.toLowerCase(),
              memo: '',
              isCleared: isPending ? 0 : 1,
              isReconciled: 0,
              pending: isPending ? 1 : 0,
              source: 'simplefin',
              isOpeningBalance: 0,
              externalId,
              pendingTransactionId: null,
              importHash: null,
              importBatchId: null,
              transferPairId: null,
              categoryId,
              plaidPfcPrimary: null,
              plaidPfcDetailed: null,
              userEditedFieldsJson: '{}',
              sourceDeletedAt: null,
              reviewStatus: mappedUser ? 'ok' : 'needs_review',
              createdAt: now,
              updatedAt: now,
            });
            summary.addedCount += 1;
          }
        },
        'import',
      );
    }

    conn.lastSyncAt = nowIso();
    conn.consecutiveErrors = 0;
    conn.lastErrorCode = null;
    conn.lastErrorMessage = null;
    conn.lastSyncSummary = structuredClone(summary);
    return summary;
  }

  async simplefinSyncNow(connectionId?: string | null): Promise<SimplefinSyncSummary[]> {
    const targets = connectionId
      ? [...this.connections.values()].filter((c) => c.connectionId === connectionId)
      : [...this.connections.values()];
    if (connectionId && targets.length === 0) {
      throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    }
    return targets.map((c) => structuredClone(this.doSync(c.connectionId)));
  }

  async simplefinReconnectToken(connectionId: string, token: string): Promise<SimplefinSyncSummary> {
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    const trimmed = this.validateToken(token);
    conn.status = 'active';
    conn.lastErrorCode = null;
    conn.lastErrorMessage = null;
    conn.consecutiveErrors = 0;
    conn.tokenLast4 = trimmed.slice(-4);
    return this.doSync(connectionId);
  }

  async simplefinDisconnectConnection(connectionId: string, mode: string): Promise<SimplefinDisconnectResult> {
    if (mode !== 'keep_history' && mode !== 'delete_imported_history') {
      throw new MockIpcError('validation_error', `invalid disconnect mode '${mode}'`);
    }
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);

    let deletedCount = 0;
    let undoBatchId: string | null = null;

    if (mode === 'delete_imported_history') {
      for (const b of this.host.listBudgetsRaw()) {
        const s = this.host.getState(b.id);
        const linkedIds = new Set(
          conn.accounts
            .map((a) => a.linkedLocalAccountId)
            .filter((id): id is string => Boolean(id) && s.accounts.some((a) => a.id === id)),
        );
        if (linkedIds.size === 0) continue;
        const out: { changeBatchId: string | null } = { changeBatchId: null };
        this.host.runMutation(
          b.id,
          `Disconnect ${conn.label}`,
          (st) => {
            const toDelete = st.txns.filter((t) => linkedIds.has(t.accountId) && t.source === 'simplefin');
            if (toDelete.length === 0) return;
            const delIds = new Set(toDelete.map((t) => t.id));
            deletedCount += toDelete.length;
            st.txns = st.txns.filter((t) => !delIds.has(t.id));
            st.splits = st.splits.filter((sp) => !delIds.has(sp.transactionId));
          },
          'import',
          out,
        );
        if (out.changeBatchId) undoBatchId = out.changeBatchId;
      }
    }

    this.connections.delete(connectionId);
    return {
      connectionId,
      mode,
      deletedTransactionCount: deletedCount,
      undoBatchId: deletedCount > 0 ? undoBatchId : null,
      note:
        mode === 'keep_history'
          ? 'Connection removed. Local accounts and all transaction history were kept.'
          : deletedCount > 0
            ? `Removed ${deletedCount} imported SimpleFIN transaction(s); manual and other-provider transactions were kept.`
            : 'No imported SimpleFIN transactions were found to delete.',
    };
  }

  /** Mock-only test helper: mark a connection as needing re-authentication. */
  simulateSimplefinReauth(connectionId: string): void {
    const conn = this.connections.get(connectionId);
    if (!conn) throw new MockIpcError('not_found', `connection ${connectionId} not found`);
    conn.status = 'needs_reauth';
    conn.lastErrorCode = 'con.auth';
    conn.lastErrorMessage = 'Authentication required';
  }
}
