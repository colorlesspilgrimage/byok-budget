import type {
  Account,
  AccountType,
  Budget,
  PlaidAccountMappingRow,
  PlaidAccountView,
  PlaidConfigPatch,
  PlaidConfigView,
  PlaidDisconnectResult,
  PlaidItemView,
  PlaidLinkSessionStatus,
  PlaidLinkedItemDiscovery,
  PlaidMappingDecision,
  PlaidPfcMappingsOverview,
  PlaidRecurringPreview,
  PlaidSandboxItemResult,
  PlaidSecretStatus,
  PlaidStartLinkResult,
  PlaidSyncSummary,
  PlaidTestCredentialsResult,
  ConfirmRemoveResult,
  RemovedTransactionView,
} from '../types';
import type { MockBudgetState } from './mockEngine';
import { MockIpcError, todayIsoDate } from './money';

interface MockPlaidAccountInternal {
  plaidAccountId: string;
  name: string;
  officialName: string;
  mask: string;
  plaidType: 'depository' | 'credit' | 'loan';
  subtype: string;
  currentBalanceMinor: number;
  availableBalanceMinor: number | null;
  isoCurrencyCode: string;
  trackingMode: string;
  linkedLocalAccountId: string | null;
}

interface MockPlaidItemInternal {
  itemId: string;
  environment: string;
  institutionId: string;
  institutionName: string;
  status: string;
  consentExpirationTime: string | null;
  lastSyncAt: string | null;
  lastSuccessfulUpdate: string | null;
  transactionsUpdateStatus: string | null;
  transactionsCursorSet: boolean;
  consecutiveErrors: number;
  lastErrorCode: string | null;
  lastErrorMessage: string | null;
  accounts: MockPlaidAccountInternal[];
  lastSyncSummary: PlaidSyncSummary | null;
  removed: boolean;
  /** Next sync will emit a removed tombstone for this many previously-synced transactions. */
  pendingRemovals: string[];
  syncCount: number;
}

interface MockLinkSessionInternal {
  sessionId: string;
  kind: 'new' | 'update';
  status: string;
  statusMessage: string | null;
  expiresAt: string;
  hostedLinkUrl: string;
  targetItemId: string | null;
  polls: number;
  createdItemId: string | null;
  accountsSnapshot: MockPlaidAccountInternal[];
}

interface MockPfcMapping {
  pfcPrimary: string;
  pfcDetailed: string;
  categoryId: string;
  source: string;
  updatedAt: string;
}

export interface MockPlaidHost {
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
  computeCategoryAvailable(budgetId: string, categoryId: string, month: string): number;
}

function nowIso(): string {
  return new Date().toISOString();
}

export class MockPlaidService {
  private readonly host: MockPlaidHost;
  private environment: 'sandbox' | 'production' = 'sandbox';
  private clientIds: Record<'sandbox' | 'production', string | null> = { sandbox: null, production: null };
  /** Stores ONLY last4 of each environment's secret — never the secret value itself. */
  private secretLast4: Record<'sandbox' | 'production', string | null> = { sandbox: null, production: null };
  private clientName = 'byok-budget';
  private countryCodes = ['US'];
  private daysRequested = 365;
  private autoSyncEnabled = true;
  private syncIntervalMinutes = 240;
  private learnPfcMappings = true;
  private autoAiOnSync = false;
  private usePlaidRecurring = false;

  private readonly items = new Map<string, MockPlaidItemInternal>();
  private readonly sessions = new Map<string, MockLinkSessionInternal>();
  private readonly pfcMappings: MockPfcMapping[] = [];
  private counter = 0;

  constructor(host: MockPlaidHost) {
    this.host = host;
  }

  private nextItemId(): string {
    this.counter += 1;
    return `item_mock_${this.counter}`;
  }

  private mockAccountsForItem(): MockPlaidAccountInternal[] {
    return [
      {
        plaidAccountId: 'pa_mock_check',
        name: 'Platypus Everyday Checking',
        officialName: 'First Platypus Bank Everyday Checking',
        mask: '0000',
        plaidType: 'depository',
        subtype: 'checking',
        currentBalanceMinor: 245_000,
        availableBalanceMinor: 245_000,
        isoCurrencyCode: 'USD',
        trackingMode: 'budget',
        linkedLocalAccountId: null,
      },
      {
        plaidAccountId: 'pa_mock_cc',
        name: 'Platypus Rewards Credit Card',
        officialName: 'First Platypus Bank Rewards Visa',
        mask: '1111',
        plaidType: 'credit',
        subtype: 'credit card',
        currentBalanceMinor: -42_000,
        availableBalanceMinor: null,
        isoCurrencyCode: 'USD',
        trackingMode: 'budget',
        linkedLocalAccountId: null,
      },
    ];
  }

  private isConfigured(): boolean {
    return Boolean(this.clientIds[this.environment] && this.secretLast4[this.environment]);
  }

  async plaidGetConfig(): Promise<PlaidConfigView> {
    const hasSecret = Boolean(this.secretLast4[this.environment]);
    const clientId = this.clientIds[this.environment];
    return {
      environment: this.environment,
      clientId,
      hasSecret,
      secretLast4: this.secretLast4[this.environment],
      clientName: this.clientName,
      countryCodes: [...this.countryCodes],
      daysRequested: this.daysRequested,
      autoSyncEnabled: this.autoSyncEnabled,
      syncIntervalMinutes: this.syncIntervalMinutes,
      learnPfcMappings: this.learnPfcMappings,
      autoAiOnSync: this.autoAiOnSync,
      usePlaidRecurring: this.usePlaidRecurring,
      configured: Boolean(clientId && hasSecret),
    };
  }

  async plaidSaveConfig(patch: PlaidConfigPatch): Promise<PlaidConfigView> {
    if (patch.environment !== undefined && patch.environment !== null) {
      if (patch.environment !== 'sandbox' && patch.environment !== 'production') {
        throw new MockIpcError('validation_error', "environment must be 'sandbox' or 'production'");
      }
      this.environment = patch.environment;
    }
    if (patch.clientId !== undefined && patch.clientId !== null) {
      this.clientIds[this.environment] = patch.clientId.trim() || null;
    }
    if (patch.clientName !== undefined && patch.clientName !== null) this.clientName = patch.clientName;
    if (patch.countryCodes !== undefined && patch.countryCodes !== null) this.countryCodes = [...patch.countryCodes];
    if (patch.daysRequested !== undefined && patch.daysRequested !== null) {
      if (patch.daysRequested < 30 || patch.daysRequested > 730) {
        throw new MockIpcError('validation_error', 'daysRequested must be between 30 and 730');
      }
      this.daysRequested = patch.daysRequested;
    }
    if (patch.syncIntervalMinutes !== undefined && patch.syncIntervalMinutes !== null) {
      if (patch.syncIntervalMinutes < 15) {
        throw new MockIpcError('validation_error', 'syncIntervalMinutes must be at least 15');
      }
      this.syncIntervalMinutes = patch.syncIntervalMinutes;
    }
    if (patch.autoSyncEnabled !== undefined && patch.autoSyncEnabled !== null) this.autoSyncEnabled = patch.autoSyncEnabled;
    if (patch.learnPfcMappings !== undefined && patch.learnPfcMappings !== null) this.learnPfcMappings = patch.learnPfcMappings;
    if (patch.autoAiOnSync !== undefined && patch.autoAiOnSync !== null) this.autoAiOnSync = patch.autoAiOnSync;
    if (patch.usePlaidRecurring !== undefined && patch.usePlaidRecurring !== null) this.usePlaidRecurring = patch.usePlaidRecurring;
    return this.plaidGetConfig();
  }

  async plaidSaveSecret(secret: string): Promise<PlaidSecretStatus> {
    if (!secret || !secret.trim()) throw new MockIpcError('validation_error', 'secret must not be empty');
    const trimmed = secret.trim();
    this.secretLast4[this.environment] = trimmed.slice(-4);
    // Plaintext secret is intentionally discarded immediately and never stored.
    return { hasSecret: true, last4: this.secretLast4[this.environment] };
  }

  async plaidClearSecret(): Promise<PlaidSecretStatus> {
    this.secretLast4[this.environment] = null;
    return { hasSecret: false, last4: null };
  }

  async plaidTestCredentials(): Promise<PlaidTestCredentialsResult> {
    if (!this.isConfigured()) throw new MockIpcError('not_configured', 'Save client_id and secret before testing credentials');
    return {
      ok: true,
      institutionSampleCount: 1,
      environment: this.environment,
      requestId: `req_mock_${Date.now()}`,
    };
  }

  private findBudgetForMapping(budgetId?: string | null): Budget {
    const b = budgetId ? this.host.getBudget(budgetId) : this.host.listBudgetsRaw()[0];
    if (!b) throw new MockIpcError('validation_error', 'create a budget before linking bank accounts');
    return b;
  }

  private mappingRowFor(acct: MockPlaidAccountInternal, budget: Budget): PlaidAccountMappingRow {
    const s = this.host.getState(budget.id);
    let suggestedLocalId = acct.linkedLocalAccountId;
    let duplicateWarning = false;
    if (!suggestedLocalId) {
      const matches = s.accounts.filter(
        (a) =>
          !a.isClosed &&
          a.mask === acct.mask &&
          ((acct.plaidType === 'credit' && a.type === 'credit_card') ||
            (acct.plaidType === 'depository' && a.type === acct.subtype)) &&
          (!a.plaidItemId || a.plaidItemId !== ''),
      );
      if (matches.length > 0) {
        suggestedLocalId = matches[0].id;
        duplicateWarning = Boolean(matches[0].plaidAccountId && matches[0].plaidAccountId !== acct.plaidAccountId);
      }
    }

    const linked = acct.linkedLocalAccountId;
    const linkedAcct = linked ? s.accounts.find((a) => a.id === linked) : undefined;
    const localBalance = linkedAcct
      ? s.txns
          .filter((t) => t.accountId === linkedAcct.id && t.sourceDeletedAt === null && t.pending === 0)
          .reduce((sum, t) => sum + t.amountMinor, 0)
      : null;

    const suggestedAccountType: AccountType =
      acct.plaidType === 'credit' ? 'credit_card' : acct.plaidType === 'loan' ? 'loan' : (acct.subtype as AccountType);

    return {
      plaidAccountId: acct.plaidAccountId,
      name: acct.name,
      officialName: acct.officialName,
      mask: acct.mask,
      plaidType: acct.plaidType,
      subtype: acct.subtype,
      currentBalanceMinor: acct.currentBalanceMinor,
      availableBalanceMinor: acct.availableBalanceMinor,
      isoCurrencyCode: acct.isoCurrencyCode,
      trackingMode: acct.trackingMode,
      linkedLocalAccountId: acct.linkedLocalAccountId,
      localBalanceMinor: localBalance,
      suggestedAction: linked ? 'link_existing' : suggestedLocalId ? 'link_existing' : 'create_new',
      suggestedLocalAccountId: suggestedLocalId,
      suggestedAccountType,
      suggestedTrackingMode: acct.plaidType === 'loan' ? 'off_budget' : 'budget',
      duplicateWarning,
    };
  }

  private accountViewFor(acct: MockPlaidAccountInternal, budgets: Budget[]): PlaidAccountView {
    let localBalance: number | null = null;
    if (acct.linkedLocalAccountId) {
      for (const b of budgets) {
        const s = this.host.getState(b.id);
        const found = s.accounts.find((a) => a.id === acct.linkedLocalAccountId);
        if (found) {
          localBalance = s.txns
            .filter((t) => t.accountId === found.id && t.sourceDeletedAt === null && t.pending === 0)
            .reduce((sum, t) => sum + t.amountMinor, 0);
          break;
        }
      }
    }
    return {
      plaidAccountId: acct.plaidAccountId,
      name: acct.name,
      mask: acct.mask,
      plaidType: acct.plaidType,
      subtype: acct.subtype,
      currentBalanceMinor: acct.currentBalanceMinor,
      isoCurrencyCode: acct.isoCurrencyCode,
      trackingMode: acct.trackingMode,
      linkedLocalAccountId: acct.linkedLocalAccountId,
      localBalanceMinor: localBalance,
    };
  }

  private itemView(item: MockPlaidItemInternal): PlaidItemView {
    const budgets = this.host.listBudgetsRaw();
    const accounts = item.accounts.map((a) => this.accountViewFor(a, budgets));
    const consentDays = item.consentExpirationTime
      ? Math.ceil((Date.parse(item.consentExpirationTime) - Date.now()) / 86_400_000)
      : null;
    return {
      itemId: item.itemId,
      environment: item.environment,
      institutionId: item.institutionId,
      institutionName: item.institutionName,
      status: item.status,
      consentExpirationTime: item.consentExpirationTime,
      consentExpiresInDays: consentDays,
      consentWarning: consentDays !== null && consentDays <= 14,
      lastSyncAt: item.lastSyncAt,
      lastSuccessfulUpdate: item.lastSuccessfulUpdate,
      transactionsUpdateStatus: item.transactionsUpdateStatus,
      transactionsCursorSet: item.transactionsCursorSet,
      consecutiveErrors: item.consecutiveErrors,
      lastErrorCode: item.lastErrorCode,
      lastErrorMessage: item.lastErrorMessage,
      linkedAccountCount: accounts.filter((a) => a.linkedLocalAccountId !== null).length,
      accounts,
      lastSyncSummary: item.lastSyncSummary ? structuredClone(item.lastSyncSummary) : null,
    };
  }

  private discoveryFor(item: MockPlaidItemInternal): PlaidLinkedItemDiscovery {
    const budget = this.findBudgetForMapping();
    return {
      itemId: item.itemId,
      institutionName: item.institutionName,
      accounts: item.accounts.map((a) => this.mappingRowFor(a, budget)),
    };
  }

  private registerMockItem(env: string, accounts: MockPlaidAccountInternal[], itemId?: string): MockPlaidItemInternal {
    const id = itemId ?? this.nextItemId();
    const consent = new Date(Date.now() + 300 * 86_400_000).toISOString();
    const item: MockPlaidItemInternal = {
      itemId: id,
      environment: env,
      institutionId: 'ins_109508',
      institutionName: 'First Platypus Bank (Mock)',
      status: 'active',
      consentExpirationTime: consent,
      lastSyncAt: null,
      lastSuccessfulUpdate: null,
      transactionsUpdateStatus: 'NOT_READY',
      transactionsCursorSet: false,
      consecutiveErrors: 0,
      lastErrorCode: null,
      lastErrorMessage: null,
      accounts: structuredClone(accounts),
      lastSyncSummary: null,
      removed: false,
      pendingRemovals: [],
      syncCount: 0,
    };
    this.items.set(id, item);
    return item;
  }

  async plaidStartLink(): Promise<PlaidStartLinkResult> {
    if (!this.isConfigured()) throw new MockIpcError('not_configured', 'Save Plaid client_id and secret before connecting a bank');
    const sessionId = this.host.nextUid('plaid_sess');
    const url = `https://secure.plaid.com/hosted/mock-${sessionId}`;
    const expiresAt = new Date(Date.now() + 30 * 60_000).toISOString();
    this.sessions.set(sessionId, {
      sessionId,
      kind: 'new',
      status: 'waiting',
      statusMessage: 'Complete bank sign-in in the browser window that just opened.',
      expiresAt,
      hostedLinkUrl: url,
      targetItemId: null,
      polls: 0,
      createdItemId: null,
      accountsSnapshot: this.mockAccountsForItem(),
    });
    return { sessionId, expiresAt, hostedLinkUrl: url };
  }

  async plaidStartUpdateMode(itemId: string): Promise<PlaidStartLinkResult> {
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    const sessionId = this.host.nextUid('plaid_upd');
    const url = `https://secure.plaid.com/hosted/mock-update-${sessionId}`;
    const expiresAt = new Date(Date.now() + 30 * 60_000).toISOString();
    this.sessions.set(sessionId, {
      sessionId,
      kind: 'update',
      status: 'waiting',
      statusMessage: 'Re-authenticate your bank login in the browser.',
      expiresAt,
      hostedLinkUrl: url,
      targetItemId: itemId,
      polls: 0,
      createdItemId: itemId,
      accountsSnapshot: item.accounts,
    });
    return { sessionId, expiresAt, hostedLinkUrl: url };
  }

  async plaidGetLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> {
    const sess = this.sessions.get(sessionId);
    if (!sess) throw new MockIpcError('not_found', `link session ${sessionId} not found`);
    if (sess.status === 'waiting') {
      sess.polls += 1;
      // Poll #1 still in progress in the bank browser; Poll #2 completes.
      if (sess.polls >= 2) {
        if (sess.kind === 'new') {
          // Avoid duplicate item rows if session is polled again.
          let item = sess.createdItemId ? this.items.get(sess.createdItemId) : undefined;
          if (!item) {
            item = this.registerMockItem(this.environment, sess.accountsSnapshot);
            sess.createdItemId = item.itemId;
          }
        } else if (sess.targetItemId) {
          const item = this.items.get(sess.targetItemId);
          if (item) {
            item.status = 'active';
            item.lastErrorCode = null;
            item.lastErrorMessage = null;
            item.consecutiveErrors = 0;
          }
        }
        sess.status = 'completed';
        sess.statusMessage =
          sess.kind === 'new'
            ? 'Bank connected. Review and confirm account mapping to start syncing.'
            : 'Bank re-authenticated. Syncing from saved cursor.';
      }
    }

    let items: PlaidLinkedItemDiscovery[] = [];
    if (sess.status === 'completed') {
      if (sess.kind === 'update' && sess.targetItemId) {
        const it = this.items.get(sess.targetItemId);
        if (it) items = [this.discoveryFor(it)];
      } else if (sess.createdItemId) {
        const it = this.items.get(sess.createdItemId);
        if (it) items = [this.discoveryFor(it)];
      }
    }
    return {
      sessionId: sess.sessionId,
      kind: sess.kind,
      status: sess.status,
      statusMessage: sess.statusMessage,
      expiresAt: sess.expiresAt,
      items,
    };
  }

  async plaidCancelLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> {
    const sess = this.sessions.get(sessionId);
    if (!sess) throw new MockIpcError('not_found', `link session ${sessionId} not found`);
    if (sess.status === 'waiting') {
      sess.status = 'cancelled';
      sess.statusMessage = 'Link session cancelled locally.';
    }
    return {
      sessionId: sess.sessionId,
      kind: sess.kind,
      status: sess.status,
      statusMessage: sess.statusMessage,
      expiresAt: sess.expiresAt,
      items: [],
    };
  }

  async plaidListAccountMapping(itemId: string, budgetId?: string | null): Promise<PlaidAccountMappingRow[]> {
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    const b = this.findBudgetForMapping(budgetId);
    return item.accounts.map((a) => this.mappingRowFor(a, b));
  }

  async plaidConfirmAccountMapping(
    itemId: string,
    decisions: PlaidMappingDecision[],
    budgetId?: string | null,
  ): Promise<PlaidSyncSummary> {
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    const b = this.findBudgetForMapping(budgetId);

    for (const d of decisions) {
      const pa = item.accounts.find((a) => a.plaidAccountId === d.plaidAccountId);
      if (!pa) throw new MockIpcError('validation_error', `unknown Plaid account ${d.plaidAccountId}`);
      if (d.action === 'ignore') {
        pa.trackingMode = 'ignored';
        pa.linkedLocalAccountId = null;
        this.unlinkLocalAccountsForPlaidAccount(b.id, pa.plaidAccountId);
        continue;
      }
      pa.trackingMode = d.trackingMode ?? (pa.plaidType === 'loan' ? 'off_budget' : 'budget');
      const acctType = (d.accountType as AccountType | undefined) ?? (pa.plaidType === 'credit' ? 'credit_card' : pa.plaidType === 'loan' ? 'loan' : 'checking');
      let localId: string | null = d.localAccountId ?? null;
      if (d.action === 'link_existing' && localId) {
        this.host.runMutation(b.id, `Link bank account to ${pa.name}`, (s) => {
          const acct = s.accounts.find((a) => a.id === localId);
          if (acct) {
            // Clear conflicting links on other accounts first.
            for (const other of s.accounts) {
              if (other.id !== acct.id && other.plaidAccountId === pa.plaidAccountId) {
                other.plaidAccountId = null;
                other.plaidItemId = null;
              }
            }
            acct.plaidAccountId = pa.plaidAccountId;
            acct.plaidItemId = item.itemId;
            acct.plaidBalanceCurrentMinor = pa.currentBalanceMinor;
            acct.plaidBalanceUpdatedAt = nowIso();
            if (acct.currencyCode !== pa.isoCurrencyCode) {
              acct.currencyCode = pa.isoCurrencyCode;
            }
          }
        });
      } else {
        const created = await this.host.createAccount({
          budgetId: b.id,
          type: acctType,
          name: pa.name,
          mask: pa.mask,
          startingBalanceMinor: 0,
          startingBalanceDate: todayIsoDate(),
          includeInBudget: pa.trackingMode === 'budget' && acctType !== 'loan',
        });
        localId = created.id;
        this.host.runMutation(b.id, `Link ${pa.name} to Plaid Item`, (s) => {
          const acct = s.accounts.find((a) => a.id === localId);
          if (acct) {
            acct.plaidAccountId = pa.plaidAccountId;
            acct.plaidItemId = item.itemId;
            acct.plaidBalanceCurrentMinor = pa.currentBalanceMinor;
            acct.plaidBalanceUpdatedAt = nowIso();
          }
        });
      }
      pa.linkedLocalAccountId = localId;
    }

    item.status = 'active';
    item.lastErrorCode = null;
    item.lastErrorMessage = null;
    return this.runItemSync(item);
  }

  private unlinkLocalAccountsForPlaidAccount(budgetId: string, plaidAccountId: string): void {
    this.host.runMutation(budgetId, 'Unlink bank account', (s) => {
      for (const a of s.accounts) {
        if (a.plaidAccountId === plaidAccountId) {
          a.plaidAccountId = null;
          a.plaidItemId = null;
        }
      }
    });
  }

  private defaultPfcCategory(_s: MockBudgetState, primary: string): string | null {
    const mapping = this.pfcMappings.find(
      (m) => m.source === 'user' && m.pfcPrimary === primary && m.pfcDetailed === '',
    );
    return mapping ? mapping.categoryId : null;
  }

  private applyPlaidAdded(s: MockBudgetState, item: MockPlaidItemInternal, pa: MockPlaidAccountInternal, localAcct: Account): { added: number; skippedCurrency: number } {
    const bid = localAcct.budgetId;
    const date = todayIsoDate();
    const pfcMap = (primary: string, detailed: string) => this.pfcMappings.find(
      (m) => m.pfcPrimary === primary && m.pfcDetailed === detailed && m.source === 'user',
    ) ?? this.pfcMappings.find((m) => m.pfcPrimary === primary && m.pfcDetailed === '' && m.source === 'user');
    const isCc = localAcct.type === 'credit_card';
    const samples: Array<{ ext: string; payee: string; plaidAmount: number; primary: string; detailed: string }> = [
      { ext: `${item.itemId}_coffee_${pa.plaidAccountId}`, payee: 'Platypus Cafe', plaidAmount: 4.5, primary: 'FOOD_AND_DRINK', detailed: 'FOOD_AND_DRINK_COFFEE',  },
      { ext: `${item.itemId}_groc_${pa.plaidAccountId}`, payee: 'Green Valley Market', plaidAmount: 32.5, primary: 'FOOD_AND_DRINK', detailed: 'FOOD_AND_DRINK_GROCERIES' },
      ...(isCc ? [] : [{ ext: `${item.itemId}_pay_${pa.plaidAccountId}`, payee: 'Acme Payroll Deposit', plaidAmount: -1250, primary: 'INCOME', detailed: 'INCOME_WAGES' }]),
    ];

    let added = 0;
    for (const sample of samples) {
      if (s.txns.some((t) => t.accountId === localAcct.id && t.externalId === sample.ext)) continue;
      const internalMinor = -Math.round(sample.plaidAmount * 100);
      const specific = pfcMap(sample.primary, sample.detailed);
      const fallback = !specific && sample.primary !== 'INCOME' ? this.defaultPfcCategory(s, sample.primary) : null;
      // Unmapped non-income rows land in Uncategorized (needs_review) so category activity stays consistent with cash.
      const uncatId = s.categories.find((c) => c.name === 'Uncategorized' && c.isIncome === 0 && c.isCreditCardPayment === 0)?.id ?? null;
      const mappedCategoryId: string | null = specific?.categoryId ?? fallback ?? null;
      const categoryId: string | null = mappedCategoryId ?? uncatId;
      const mappedUser = mappedCategoryId !== null;
      s.txns.push({
        id: this.host.nextUid('txn'),
        budgetId: bid,
        accountId: localAcct.id,
        postedDate: date,
        amountMinor: internalMinor,
        payeeId: null,
        rawPayee: sample.payee,
        normalizedPayee: sample.payee.toLowerCase(),
        memo: '',
        isCleared: 0,
        isReconciled: 0,
        pending: 0,
        source: 'plaid',
        isOpeningBalance: 0,
        externalId: sample.ext,
        pendingTransactionId: null,
        importHash: null,
        importBatchId: null,
        transferPairId: null,
        categoryId,
        plaidPfcPrimary: sample.primary,
        plaidPfcDetailed: sample.detailed,
        userEditedFieldsJson: '{}',
        sourceDeletedAt: null,
        reviewStatus: mappedUser ? 'ok' : 'needs_review',
        createdAt: nowIso(),
        updatedAt: nowIso(),
      });
      added += 1;
    }
    return { added, skippedCurrency: 0 };
  }

  private runItemSync(item: MockPlaidItemInternal): PlaidSyncSummary {
    const summary: PlaidSyncSummary = {
      itemId: item.itemId,
      addedCount: 0,
      modifiedCount: 0,
      removedCount: 0,
      mergedPendingCount: 0,
      tombstonedCount: 0,
      skippedAccountCount: 0,
      skippedCurrencyCount: 0,
      possibleManualDuplicates: 0,
      transactionsUpdateStatus: 'UPDATED',
      durationMs: 2,
      alreadyInProgress: false,
    };
    if (item.status === 'needs_reauth') {
      summary.transactionsUpdateStatus = 'NEEDS_REAUTH';
      item.lastSyncSummary = summary;
      return summary;
    }

    const budgetIds = this.host.listBudgetsRaw().map((b) => b.id);
    for (const bid of budgetIds) {
      const s = this.host.getState(bid);
      if (!s.accounts.some((a) => item.accounts.some((pa) => pa.linkedLocalAccountId === a.id))) continue;
      this.host.runMutation(bid, `Sync ${item.institutionName}`, (st) => {
        for (const pa of item.accounts) {
          const local = st.accounts.find((a) => a.id === pa.linkedLocalAccountId || a.plaidAccountId === pa.plaidAccountId);
          if (!local || pa.trackingMode === 'ignored') {
            summary.skippedAccountCount += 1;
            continue;
          }
          const res = this.applyPlaidAdded(st, item, pa, local);
          summary.addedCount += res.added;
          summary.skippedCurrencyCount += res.skippedCurrency;
          // Tombstones queued by mock helper
          for (const ext of item.pendingRemovals.splice(0)) {
            const row = st.txns.find((t) => t.externalId === ext && t.sourceDeletedAt === null);
            if (row) {
              row.sourceDeletedAt = nowIso();
              row.updatedAt = nowIso();
              summary.removedCount += 1;
              summary.tombstonedCount += 1;
            }
          }
          local.plaidBalanceCurrentMinor = pa.currentBalanceMinor;
          local.plaidBalanceUpdatedAt = nowIso();
        }
      }, 'plaid_sync');
    }
    item.syncCount += 1;
    item.lastSyncAt = nowIso();
    item.lastSuccessfulUpdate = item.lastSyncAt;
    item.transactionsUpdateStatus = 'UPDATED';
    item.transactionsCursorSet = true;
    item.consecutiveErrors = 0;
    item.lastErrorCode = null;
    item.lastErrorMessage = null;
    item.lastSyncSummary = summary;
    return summary;
  }

  /** Test/dev helper (mock only): simulate Plaid `removed` tombstone for an external_id on next sync. */
  simulatePlaidRemoval(externalId: string): void {
    for (const item of this.items.values()) {
      if (!item.removed) item.pendingRemovals.push(externalId);
    }
  }

  async plaidListItems(): Promise<PlaidItemView[]> {
    return [...this.items.values()]
      .filter((i) => !i.removed)
      .map((i) => this.itemView(i));
  }

  async plaidSyncNow(itemId?: string | null): Promise<PlaidSyncSummary[]> {
    const targets = itemId
      ? [...this.items.values()].filter((i) => i.itemId === itemId && !i.removed)
      : [...this.items.values()].filter((i) => !i.removed);
    if (itemId && targets.length === 0) throw new MockIpcError('not_found', `item ${itemId} not found`);
    return targets.map((it) => structuredClone(this.runItemSync(it)));
  }

  async plaidForceRefresh(itemId: string): Promise<string> {
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    const reqId = `req_refresh_${Date.now()}`;
    this.runItemSync(item);
    return `Bank refresh requested (request_id: ${reqId}) — Plaid pulls bank updates asynchronously; check Sync again in a few minutes.`;
  }

  async plaidDisconnectItem(itemId: string, mode: string): Promise<PlaidDisconnectResult> {
    if (mode !== 'keep_history' && mode !== 'delete_imported_history') {
      throw new MockIpcError('validation_error', `invalid disconnect mode '${mode}'`);
    }
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    let deletedCount = 0;
    const undoBatchId: string | null = null;

    const affectedBids = new Set<string>();
    for (const b of this.host.listBudgetsRaw()) {
      const s = this.host.getState(b.id);
      if (s.accounts.some((a) => a.plaidItemId === itemId || item.accounts.some((pa) => pa.linkedLocalAccountId === a.id))) {
        affectedBids.add(b.id);
      }
    }

    for (const bid of affectedBids) {
      this.host.runMutation(bid, `Disconnect ${item.institutionName}`, (s) => {
        for (const a of s.accounts) {
          if (a.plaidItemId === itemId || item.accounts.some((pa) => pa.linkedLocalAccountId === a.id)) {
            a.plaidAccountId = null;
            a.plaidItemId = null;
            a.plaidBalanceCurrentMinor = null;
            a.plaidBalanceUpdatedAt = null;
          }
        }
        if (mode === 'delete_imported_history') {
          const keepIds = new Set(s.txns.filter((t) => !(t.source === 'plaid' && t.budgetId === bid)).map((t) => t.id));
          deletedCount += s.txns.length - keepIds.size;
          s.txns = s.txns.filter((t) => keepIds.has(t.id));
          const aliveTxns = new Set(s.txns.map((t) => t.id));
          s.splits = s.splits.filter((sp) => aliveTxns.has(sp.transactionId));
        }
      }, 'plaid_sync');
    }

    item.removed = true;
    item.status = 'removed';
    for (const pa of item.accounts) {
      pa.linkedLocalAccountId = null;
      pa.trackingMode = 'ignored';
    }
    return {
      itemId,
      mode,
      deletedTransactionCount: deletedCount,
      undoBatchId,
      warningIfPlaidRemoveFailed: null,
    };
  }

  async plaidListRemovedTransactions(budgetId: string): Promise<RemovedTransactionView[]> {
    const s = this.host.getState(budgetId);
    return s.txns
      .filter((t) => t.sourceDeletedAt !== null)
      .map((t) => {
        const acct = s.accounts.find((a) => a.id === t.accountId);
        const cat = t.categoryId ? s.categories.find((c) => c.id === t.categoryId) : null;
        return {
          id: t.id,
          budgetId: t.budgetId,
          accountId: t.accountId,
          accountName: acct?.name ?? 'Account',
          postedDate: t.postedDate,
          amountMinor: t.amountMinor,
          payeeName: t.rawPayee,
          categoryName: cat?.name ?? null,
          source: t.source,
          pending: t.pending,
          sourceDeletedAt: t.sourceDeletedAt,
        };
      });
  }

  async plaidKeepRemovedTransactions(ids: string[]): Promise<number> {
    let n = 0;
    for (const b of this.host.listBudgetsRaw()) {
      const has = ids.some((id) => this.host.getState(b.id).txns.some((t) => t.id === id && t.sourceDeletedAt !== null));
      if (!has) continue;
      this.host.runMutation(b.id, 'Keep bank-removed transactions', (s) => {
        for (const t of s.txns) {
          if (ids.includes(t.id) && t.sourceDeletedAt !== null) {
            t.sourceDeletedAt = null;
            t.updatedAt = nowIso();
            n += 1;
          }
        }
      }, 'plaid_sync');
    }
    return n;
  }

  async plaidConfirmRemoveTransactions(budgetId: string, ids: string[]): Promise<ConfirmRemoveResult> {
    let deleted = 0;
    const batchOut: { changeBatchId: string | null } = { changeBatchId: null };
    this.host.runMutation(budgetId, `Remove ${ids.length} bank-removed transactions`, (s) => {
      const toDelete = s.txns.filter((t) => ids.includes(t.id) && t.sourceDeletedAt !== null);
      deleted = toDelete.length;
      const delIds = new Set(toDelete.map((t) => t.id));
      s.txns = s.txns.filter((t) => !delIds.has(t.id));
      s.splits = s.splits.filter((sp) => !delIds.has(sp.transactionId));
    }, 'plaid_sync', batchOut);
    return { deletedTransactionCount: deleted, undoBatchId: batchOut.changeBatchId };
  }

  async plaidSandboxCreateTestItem(): Promise<PlaidSandboxItemResult> {
    if (this.environment !== 'sandbox') throw new MockIpcError('sandbox_only', 'Sandbox tools only work in sandbox environment');
    if (!this.isConfigured()) throw new MockIpcError('not_configured', 'Save sandbox client_id and secret first');
    const item = this.registerMockItem('sandbox', this.mockAccountsForItem());
    const b = this.findBudgetForMapping();
    return { itemId: item.itemId, accounts: item.accounts.map((a) => this.mappingRowFor(a, b)) };
  }

  async plaidSandboxResetLogin(itemId: string): Promise<void> {
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    if (item.environment !== 'sandbox') throw new MockIpcError('sandbox_only', 'reset_login is sandbox-only');
    item.status = 'needs_reauth';
    item.lastErrorCode = 'ITEM_LOGIN_REQUIRED';
    item.lastErrorMessage = 'Mock sandbox login was reset; re-authenticate in Update Mode.';
  }

  async plaidListPfcMappings(budgetId: string): Promise<PlaidPfcMappingsOverview> {
    const s = this.host.getState(budgetId);
    const mappings = this.pfcMappings.map((m) => ({
      pfcPrimary: m.pfcPrimary,
      pfcDetailed: m.pfcDetailed,
      categoryId: m.categoryId,
      categoryName: s.categories.find((c) => c.id === m.categoryId)?.name ?? null,
      source: m.source,
      updatedAt: m.updatedAt,
    }));
    const counts = new Map<string, PfcSeenPair>();
    for (const t of s.txns) {
      if (!t.plaidPfcPrimary || t.sourceDeletedAt !== null) continue;
      const detailed = t.plaidPfcDetailed ?? '';
      const key = `${t.plaidPfcPrimary}::${detailed}`;
      const entry = counts.get(key) ?? { pfcPrimary: t.plaidPfcPrimary, pfcDetailed: detailed, count: 0 };
      entry.count += 1;
      counts.set(key, entry);
    }
    const seenPairs = [...counts.values()]
      .sort((a, b) => b.count - a.count || a.pfcPrimary.localeCompare(b.pfcPrimary))
      .map((p) => ({
        pfcPrimary: p.pfcPrimary,
        pfcDetailed: p.pfcDetailed,
        transactionCount: p.count,
        mappedCategoryId:
          this.pfcMappings.find((m) => m.pfcPrimary === p.pfcPrimary && m.pfcDetailed === p.pfcDetailed)?.categoryId ??
          this.pfcMappings.find((m) => m.pfcPrimary === p.pfcPrimary && m.pfcDetailed === '')?.categoryId ??
          null,
      }));
    return { mappings, seenPairs };
  }

  async plaidSetPfcMapping(pfcPrimary: string, pfcDetailed: string | null, categoryId: string): Promise<void> {
    if (!pfcPrimary.trim()) throw new MockIpcError('validation_error', 'pfcPrimary is required');
    const detailed = pfcDetailed ?? '';
    const existing = this.pfcMappings.find((m) => m.pfcPrimary === pfcPrimary && m.pfcDetailed === detailed);
    if (existing) {
      existing.categoryId = categoryId;
      existing.source = 'user';
      existing.updatedAt = nowIso();
    } else {
      this.pfcMappings.push({ pfcPrimary, pfcDetailed: detailed, categoryId, source: 'user', updatedAt: nowIso() });
    }
  }

  async plaidDeletePfcMapping(pfcPrimary: string, pfcDetailed: string | null): Promise<void> {
    const detailed = pfcDetailed ?? '';
    const idx = this.pfcMappings.findIndex((m) => m.pfcPrimary === pfcPrimary && m.pfcDetailed === detailed);
    if (idx >= 0) this.pfcMappings.splice(idx, 1);
  }

  learnFromTransaction(transactionId: string): boolean {
    if (!this.learnPfcMappings) return false;
    for (const b of this.host.listBudgetsRaw()) {
      const s = this.host.getState(b.id);
      const t = s.txns.find((x) => x.id === transactionId);
      if (t && t.plaidPfcPrimary && t.categoryId) {
        void this.plaidSetPfcMapping(t.plaidPfcPrimary, t.plaidPfcDetailed, t.categoryId);
        return true;
      }
    }
    return false;
  }

  async plaidLearnPfcMapping(transactionId: string): Promise<boolean> {
    return this.learnFromTransaction(transactionId);
  }

  async plaidGetRecurringPreview(itemId: string): Promise<PlaidRecurringPreview> {
    if (!this.usePlaidRecurring) {
      throw new MockIpcError(
        'validation_error',
        "Enable 'Plaid recurring enrichment' in Plaid settings first (may incur per-item fees).",
      );
    }
    const item = this.items.get(itemId);
    if (!item || item.removed) throw new MockIpcError('not_found', `item ${itemId} not found`);
    return {
      itemId,
      note: 'Mock preview of Plaid recurring streams. Streams are read-only and never auto-posted to your budget.',
      streams: [
        {
          name: 'Netflix (Plaid stream)',
          kind: 'outflow',
          frequency: 'MONTHLY',
          averageAmountMinor: 1599,
          lastDate: todayIsoDate(),
          nextDate: new Date(Date.now() + 30 * 86_400_000).toISOString().slice(0, 10),
          isActive: true,
        },
      ],
    };
  }
}

interface PfcSeenPair {
  pfcPrimary: string;
  pfcDetailed: string;
  count: number;
}
