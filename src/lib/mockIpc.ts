import type {
  AcceptSuggestionsInput,
  AcceptSuggestionsResult,
  AiJobRow,
  AiReadiness,
  ProactiveInsight,
  ActivateAiProviderInput,
  AiProviderView,
  AiReviewCounts,
  AiRoutingView,
  AiSettings,
  AiSettingsPatch,
  AiSuggestionItem,
  AiUsageSummary,
  ApiKeyStatus,
  CategorizeRunOptions,
  EgressPreviewResult,
  ModelPrice,
  PreviewEgressInput,
  GenerateBudgetPlanInput,
  FitBudgetPlanInput,
  CreateProposalInput,
  BudgetPlanPreview,
  BudgetPlanPreviewItem,
  AiProposalView,
  UiCard,
  BillCardItem,
  ChatEvent,
  ChatConversationView,
  ChatMessageView,
  ToolTraceEntry,
  SendChatInput,
  PrivacyScopeView,
  ProbeOptions,
  ProbeResult,
  UpsertProviderInput,
} from '../types';
import { MockAiService } from './mockAi';

// Count migration files from Vite's module graph keys so SQL is never bundled into the browser mock.
const MIGRATION_FILE_COUNT = Object.keys(import.meta.glob('../../src-tauri/migrations/*.sql')).length;
import type { MockAiHost } from './mockAi';
import type {
  Account,
  AccountWithBalance,
  AllocationAmountInput,
  AppHealth,
  AssignStrategy,
  Budget,
  BudgetMonthSummary,
  CashFlowMonthPoint,
  Category,
  CategoryGroup,
  CategoryGroupPatch,
  CategoryPatch,
  CategorySpendingRow,
  CategoryTree,
  ChangeBatch,
  CreateAccountInput,
  CreateCategoryGroupInput,
  CreateCategoryInput,
  CreateTransactionInput,
  CreateTransferInput,
  OverspendingPolicy,
  OverspendingPolicyInfo,
  Payee,
  QuickFillMode,
  ReconcileOutcome,
  ReconcilePreview,
  SecretPutStatus,
  SplitInput,
  TransactionFilter,
  TransactionPage,
  TransactionRow,
  TransactionSplit,
  TransferPairResult,
  UndoResult,
  UpdateAccountInput,
  UpdateTransactionInput,
  PlaidConfigView, PlaidConfigPatch, PlaidSecretStatus, PlaidTestCredentialsResult,
  PlaidStartLinkResult, PlaidLinkSessionStatus, PlaidAccountMappingRow, PlaidMappingDecision,
  PlaidItemView, PlaidSyncSummary, PlaidDisconnectResult, RemovedTransactionView,
  ConfirmRemoveResult, PlaidSandboxItemResult, PlaidPfcMappingsOverview, PlaidRecurringPreview,
  SimplefinConfigView, SimplefinConfigPatch, SimplefinConnectResult, SimplefinConnectionView,
  SimplefinAccountMappingRow, SimplefinMappingDecision, SimplefinSyncSummary, SimplefinDisconnectResult,
  RecurringBill, SavingsGoalView, CreateSavingsGoalInput, UpdateSavingsGoalInput,
  AppFlagKey, AppFlags, UpdateCheckInfo, UpdateProgress,
} from '../types';
import { APP_FLAG_KEYS } from '../types';
import { ACCOUNT_TYPES, isCashAccountType } from '../types';
import type { IpcBridge } from './ipc';
import { MockPlaidService } from './mockPlaid';
import { MockSimplefinService } from './mockSimplefin';
import { MockGoalsService } from './mockGoals';
import { fitBudgetPlanToPool } from './hamilton';
import type {
  BackupInspection,
  CommitCsvImportInput,
  CommitCsvImportResult,
  CreateRuleInput,
  CsvMapping,
  CsvPreset,
  CsvPreview,
  ExportResult,
  ImportBatch,
  ImportBatchRollbackReport,
  ImportFullJsonPreview,
  ImportFullJsonResult,
  MerchantMemoryRow,
  RemoveDemoResult,
  RestoreResult,
  CreateBackupResult,
  Rule,
  RuleApplyResult,
  RuleDryRunResult,
  RuleScopeInput,
  UpdateRuleInput,
} from '../types';
import {
  MOCK_CSV_PRESETS,
  commitCsvIntoState,
  previewCsvTextMock,
  rollbackBatchInState,
} from './mockImport';
import {
  applyPlannedUpdates,
  createRuleInState,
  listRulesInState,
  planRules,
  rememberMerchantInState,
  reorderRulesInState,
  updateRuleInState,
} from './mockRules';
import {
  buildImportedFullJsonState,
  buildMockBackupEnvelope,
  decryptMockBackupEnvelope,
  exportAllocationsCsvText,
  exportCategoriesCsvText,
  exportFullJsonText,
  exportTransactionsCsvText,
  inspectMockBackupEnvelope,
  makeExportResult,
  makeImportFullJsonResult,
  previewFullJsonContent,
} from './mockBackup';
import { buildDemoBudgetState, filterOutDemoBudgets } from './mockDemo';
import {
  emptyBudgetState,
  computeCashFlowReport,
  computeMonthSummary,
  computeSpendingByCategory,
  parsePolicyInfo,
  toTransactionView,
  type MockBudgetState,
} from './mockEngine';
import {
  isValidIsoDate,
  isValidYm,
  MockIpcError,
  normalizePayeeName,
  shiftMonth,
  toMonthYm,
  todayIsoDate,
  validateYm,
} from './money';

interface BatchRecord {
  batch: ChangeBatch;
  changes: { key: string; before: string | null; after: string | null }[];
}

function uid(prefix: string): string {
  const cryptoObj = globalThis.crypto;
  if (cryptoObj && 'randomUUID' in cryptoObj) return `${prefix}-${cryptoObj.randomUUID()}`;
  return `${prefix}-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
}

function nowIso(): string {
  return new Date().toISOString();
}

function flattenState(s: MockBudgetState, settingsJson: string): Map<string, string> {
  const m = new Map<string, string>();
  const put = (k: string, v: unknown) => m.set(k, JSON.stringify(v));
  for (const a of s.accounts) put(`a:${a.id}`, a);
  for (const g of s.groups) put(`g:${g.id}`, g);
  for (const c of s.categories) put(`c:${c.id}`, c);
  for (const p of s.payees) put(`p:${p.id}`, p);
  for (const t of s.txns) put(`t:${t.id}`, t);
  for (const sp of s.splits) put(`sp:${sp.id}`, sp);
  for (const bm of s.months) put(`bm:${bm.month}`, bm);
  for (const al of s.allocs) put(`al:${al.month}:${al.categoryId}`, al);
  for (const r of s.rules) put(`r:${r.id}`, r);
  for (const mm of s.merchantMemory) put(`mm:${mm.id}`, mm);
  put('settings', { settingsJson });
  return m;
}

function unflattenState(
  base: MockBudgetState,
  entries: Map<string, string>,
): { state: MockBudgetState; settingsJson: string } {
  const state: MockBudgetState = emptyBudgetState();
  let settingsJson = '{"overspendingPolicy":"subtract-from-next-month-to-budget"}';
  for (const [k, raw] of entries) {
    const val: unknown = JSON.parse(raw);
    if (k.startsWith('a:')) state.accounts.push(val as Account);
    else if (k.startsWith('g:')) state.groups.push(val as CategoryGroup);
    else if (k.startsWith('c:')) state.categories.push(val as Category);
    else if (k.startsWith('p:')) state.payees.push(val as Payee);
    else if (k.startsWith('t:')) state.txns.push(val as TransactionRow);
    else if (k.startsWith('sp:')) state.splits.push(val as TransactionSplit);
    else if (k.startsWith('bm:')) state.months.push(val as MockBudgetState['months'][number]);
    else if (k.startsWith('al:')) state.allocs.push(val as MockBudgetState['allocs'][number]);
    else if (k.startsWith('r:')) state.rules.push(val as Rule);
    else if (k.startsWith('mm:')) state.merchantMemory.push(val as MerchantMemoryRow);
    else if (k === 'settings') settingsJson = (val as { settingsJson: string }).settingsJson;
  }
  state.accounts.sort((a, b) => a.sortOrder - b.sortOrder);
  state.groups.sort((a, b) => a.sortOrder - b.sortOrder);
  state.categories.sort((a, b) => a.sortOrder - b.sortOrder);
  void base;
  return { state, settingsJson };
}

export class MockIpc implements IpcBridge, MockAiHost {
  private readonly ai: MockAiService;
  private readonly plaidSvc: MockPlaidService;
  private readonly simplefinSvc: MockSimplefinService;
  private readonly goalsSvc: MockGoalsService;
  /** Last https URL opened via openExternalHttpsUrl (mock never launches a real browser). */
  public lastOpenedExternalUrl: string | null = null;
  private m4Proposals = new Map<string, AiProposalView>();
  private m4Conversations = new Map<string, ChatConversationView>();
  private m4Messages = new Map<string, ChatMessageView[]>();
  private m4CancelledRequests = new Set<string>();
  private budgets: Budget[] = [];
  private states = new Map<string, MockBudgetState>();
  private batches = new Map<string, BatchRecord[]>();
  private storedLabels = new Set<string>();
  private vaultLocked = false;
  private nextId = 1;
  /** Virtual filesystem for mock exports/backups so tests and mock UI can round-trip. */
  readonly mockFiles = new Map<string, string>();

  /** M6 desktop flags: browser mock treats onboarding as completed by default so tests stay direct. */
  private readonly appFlags: Record<string, string> = {
    onboarding_completed: 'true',
    minimize_to_tray_on_close: 'false',
    notifications_enabled: 'false',
    auto_check_updates: 'false',
  };
  /** Deterministic simulated notification permission for desktop tests. */
  public mockNotificationPermission = 'granted';
  /** Deterministic simulated updater outcome: tests can set to 'available' or 'error'. */
  public mockUpdateScenario: 'up-to-date' | 'available' | 'error' = 'up-to-date';
  public mockUpdateCheckCount = 0;
  public mockUpdateInstallCount = 0;
  private readonly updaterProgressListeners = new Set<(progress: UpdateProgress) => void>();

  constructor() {
    this.seedDefaultBudget('Personal');
    this.ai = new MockAiService(this);
    this.goalsSvc = new MockGoalsService({
      getState: (bid) => this.getState(bid),
      getBudget: (bid) => this.getBudget(bid),
      nextUid: (prefix) => uid(prefix),
    });
    this.plaidSvc = new MockPlaidService({
      getState: (bid) => this.getState(bid),
      getBudget: (bid) => this.getBudget(bid),
      listBudgetsRaw: () => this.budgets,
      nextUid: (prefix) => uid(prefix),
      runMutation: (bid, desc, fn, source, out) => this.runMutation(bid, desc, fn, source, out),
      createAccount: (input) => this.createAccount(input),
      computeCategoryAvailable: (bid, cid, ym) => {
        const s = this.getState(bid);
        const b = this.getBudget(bid);
        return computeMonthSummary(s, b, ym).categories.find((c) => c.categoryId === cid)?.availableMinor ?? 0;
      },
    });
    this.simplefinSvc = new MockSimplefinService({
      getState: (bid) => this.getState(bid),
      getBudget: (bid) => this.getBudget(bid),
      listBudgetsRaw: () => this.budgets,
      nextUid: (prefix) => uid(prefix),
      runMutation: (bid, desc, fn, source, out) => this.runMutation(bid, desc, fn, source, out),
      createAccount: (input) => this.createAccount(input),
    });
  }

  private seedDefaultBudget(name: string): Budget {
    const id = 'mock-budget-personal';
    const b: Budget = {
      id,
      name,
      currencyCode: 'USD',
      createdAt: nowIso(),
      settingsJson: '{"overspendingPolicy":"subtract-from-next-month-to-budget"}',
      revision: 0,
      epochMonth: null,
    };
    const s = emptyBudgetState();
    const mkGroup = (gname: string, sortOrder: number): CategoryGroup => ({
      id: uid('grp'),
      budgetId: id,
      name: gname,
      sortOrder,
      isArchived: 0,
    });
    const incomeG = mkGroup('Income', 0);
    const essentials = mkGroup('Essentials', 10);
    const lifestyle = mkGroup('Lifestyle', 20);
    const system = mkGroup('System', 90);
    s.groups.push(incomeG, essentials, lifestyle, system);
    const mkCat = (
      group: CategoryGroup,
      cname: string,
      sortOrder: number,
      isIncome = 0,
      isCcp = 0,
      accountId: string | null = null,
    ): Category => ({
      id: uid('cat'),
      budgetId: id,
      groupId: group.id,
      name: cname,
      isIncome,
      isCreditCardPayment: isCcp,
      accountId,
      sortOrder,
      isArchived: 0,
    });
    s.categories.push(
      mkCat(incomeG, 'Ready to Assign', 0, 1),
      mkCat(essentials, 'Groceries', 10),
      mkCat(essentials, 'Transportation', 20),
      mkCat(essentials, 'Housing', 30),
      mkCat(essentials, 'Utilities', 40),
      mkCat(essentials, 'Health', 50),
      mkCat(lifestyle, 'Dining Out', 100),
      mkCat(lifestyle, 'Entertainment', 110),
      mkCat(lifestyle, 'Subscriptions', 120),
      mkCat(lifestyle, 'Personal', 130),
      mkCat(lifestyle, 'Travel', 140),
      mkCat(system, 'Uncategorized', 999),
    );
    this.budgets.push(b);
    this.states.set(id, s);
    this.batches.set(id, []);
    return b;
  }

  private getBudget(budgetId: string): Budget {
    const b = this.budgets.find((x) => x.id === budgetId);
    if (!b) throw new MockIpcError('not_found', `budget ${budgetId} not found`);
    return b;
  }

  getState(budgetId: string): MockBudgetState {
    this.getBudget(budgetId);
    const s = this.states.get(budgetId);
    if (!s) throw new MockIpcError('not_found', `budget state ${budgetId} not found`);
    return s;
  }

  private findUncategorized(s: MockBudgetState): Category {
    const found = s.categories.find((c) => c.name === 'Uncategorized' && c.isIncome === 0);
    if (found) return found;
    const gid = s.groups.find((g) => g.name === 'System')?.id ?? s.groups[0]?.id ?? uid('grp');
    const cat: Category = {
      id: uid('cat'),
      budgetId: s.categories[0]?.budgetId ?? s.groups[0]?.budgetId ?? '',
      groupId: gid,
      name: 'Uncategorized',
      isIncome: 0,
      isCreditCardPayment: 0,
      accountId: null,
      sortOrder: 999,
      isArchived: 0,
    };
    s.categories.push(cat);
    return cat;
  }

  private findDefaultIncome(s: MockBudgetState): Category {
    const found = s.categories.find((c) => c.isIncome === 1);
    if (!found) throw new MockIpcError('validation_error', 'default income category missing');
    return found;
  }

  private upsertPayee(s: MockBudgetState, rawName: string): { id: string; display: string; normalized: string } {
    const trimmed = rawName.trim();
    const norm = normalizePayeeName(trimmed);
    const existing = s.payees.find((p) => p.normalizedName === norm);
    if (existing) return { id: existing.id, display: existing.displayName, normalized: norm };
    const p: Payee = {
      id: uid('payee'),
      budgetId: s.categories[0]?.budgetId ?? s.groups[0]?.budgetId ?? '',
      displayName: trimmed,
      normalizedName: norm,
      defaultCategoryId: null,
    };
    s.payees.push(p);
    return { id: p.id, display: p.displayName, normalized: norm };
  }

  private runMutation<T>(
    budgetId: string,
    description: string,
    fn: (s: MockBudgetState, budget: Budget) => T,
    source = 'user',
    out?: { changeBatchId: string | null },
  ): T {
    const budget = this.getBudget(budgetId);
    const curState = this.getState(budgetId);
    const beforeState = structuredClone(curState);
    const beforeSettings = budget.settingsJson;
    const beforeMap = flattenState(beforeState, beforeSettings);

    const result = fn(curState, budget);

    // Epoch month update mirrors Rust account creation/update epoch tracking.
    const firstDate = curState.accounts
      .filter((a) => a.includeInBudget === 1)
      .map((a) => a.startingBalanceDate)
      .sort()[0];
    budget.epochMonth = firstDate ? firstDate.slice(0, 7) : null;

    const afterMap = flattenState(curState, budget.settingsJson);
    const changes: { key: string; before: string | null; after: string | null }[] = [];
    const allKeys = new Set([...beforeMap.keys(), ...afterMap.keys()]);
    for (const key of allKeys) {
      const b = beforeMap.get(key) ?? null;
      const a = afterMap.get(key) ?? null;
      if (b !== a) changes.push({ key, before: b, after: a });
    }

    if (changes.length > 0) {
      const list = this.batches.get(budgetId) ?? [];
      const appliedRevision = budget.revision + 1;
      const batch: ChangeBatch = {
        id: uid('batch'),
        budgetId,
        description,
        source,
        inverseJson: JSON.stringify(changes.map((c) => c.key)),
        appliedAt: nowIso(),
        undoneAt: null,
        baseRevision: budget.revision,
        appliedRevision,
      };
      list.push({ batch, changes });
      this.batches.set(budgetId, list);
      budget.revision = appliedRevision;
      if (out) out.changeBatchId = batch.id;
    }

    return structuredClone(result);
  }

  // -------------------------------------------------------------------------
  // Core & secrets
  // -------------------------------------------------------------------------

  async getAppHealth(): Promise<AppHealth> {
    return {
      version: '1.0.0 (browser mock)',
      dbPath: '/mock/app-data/byok-budget/budget.db',
      dbReady: true,
      secretBackend: 'keyring',
      migrationCount: MIGRATION_FILE_COUNT,
      secretVaultLocked: this.vaultLocked,
    };
  }

  // -------------------------------------------------------------------------
  // M6: Desktop flags, notifications & simulated updater
  // -------------------------------------------------------------------------

  async getAppFlags(): Promise<AppFlags> {
    return {
      onboarding_completed: this.appFlags.onboarding_completed,
      minimize_to_tray_on_close: this.appFlags.minimize_to_tray_on_close,
      notifications_enabled: this.appFlags.notifications_enabled,
      auto_check_updates: this.appFlags.auto_check_updates,
    };
  }

  async setAppFlag(key: AppFlagKey | string, value: string): Promise<AppFlags> {
    if (!(APP_FLAG_KEYS as readonly string[]).includes(key)) {
      throw new MockIpcError('invalid_app_flag_key', `app flag '${key}' is not in the allowlist`);
    }
    if (value !== 'true' && value !== 'false') {
      throw new MockIpcError('invalid_app_flag_value', 'app flag value must be "true" or "false"');
    }
    this.appFlags[key] = value;
    return this.getAppFlags();
  }

  async requestNotificationPermission(): Promise<string> {
    return this.mockNotificationPermission;
  }

  async getNotificationPermission(): Promise<string> {
    return this.mockNotificationPermission;
  }

  async updaterCheck(): Promise<UpdateCheckInfo> {
    this.mockUpdateCheckCount += 1;
    if (this.mockUpdateScenario === 'error') {
      throw new Error('Simulated update check failure (offline)');
    }
    if (this.mockUpdateScenario === 'available') {
      return {
        currentVersion: '1.0.0',
        available: true,
        version: '1.1.0',
        body: 'Simulated v1.1.0 release notes: desktop polish and bug fixes.',
        date: '2026-12-27T00:00:00Z',
      };
    }
    return {
      currentVersion: '1.0.0',
      available: false,
      version: null,
      body: null,
      date: null,
    };
  }

  async updaterInstallAndRestart(): Promise<void> {
    this.mockUpdateInstallCount += 1;
    const steps: Array<[number, number]> = [
      [25, 100],
      [50, 100],
      [75, 100],
      [100, 100],
    ];
    for (const [downloaded, contentLength] of steps) {
      for (const cb of this.updaterProgressListeners) {
        cb({ downloaded, contentLength });
      }
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  }

  async onUpdaterProgress(callback: (progress: UpdateProgress) => void): Promise<() => void> {
    this.updaterProgressListeners.add(callback);
    return () => {
      this.updaterProgressListeners.delete(callback);
    };
  }

  async listBudgets(): Promise<Budget[]> {
    return structuredClone(this.budgets);
  }

  async createBudget(name: string, currencyCode: string): Promise<Budget> {
    const trimmed = name.trim();
    const currency = currencyCode.trim().toUpperCase();
    if (!trimmed || trimmed.length > 100) {
      throw new MockIpcError('validation_error', 'Budget name must be between 1 and 100 characters');
    }
    if (!/^[A-Z]{3}$/.test(currency)) {
      throw new MockIpcError('validation_error', 'Currency must be a 3-letter ISO code');
    }
    const b: Budget = {
      id: `mock-budget-${this.nextId++}`,
      name: trimmed,
      currencyCode: currency,
      createdAt: nowIso(),
      settingsJson: '{"overspendingPolicy":"subtract-from-next-month-to-budget"}',
      revision: 0,
      epochMonth: null,
    };
    // Seed starter categories for every new budget (like Rust create_budget).
    const s = emptyBudgetState();
    const mkG = (n: string, so: number): CategoryGroup => ({
      id: uid('grp'),
      budgetId: b.id,
      name: n,
      sortOrder: so,
      isArchived: 0,
    });
    const ig = mkG('Income', 0);
    const eg = mkG('Essentials', 10);
    const lg = mkG('Lifestyle', 20);
    const sg = mkG('System', 90);
    s.groups.push(ig, eg, lg, sg);
    let so = 0;
    const addC = (g: CategoryGroup, n: string, inc = 0) => {
      s.categories.push({
        id: uid('cat'),
        budgetId: b.id,
        groupId: g.id,
        name: n,
        isIncome: inc,
        isCreditCardPayment: 0,
        accountId: null,
        sortOrder: so++,
        isArchived: 0,
      });
    };
    addC(ig, 'Ready to Assign', 1);
    for (const n of ['Groceries', 'Transportation', 'Housing', 'Utilities', 'Health']) addC(eg, n);
    for (const n of ['Dining Out', 'Entertainment', 'Subscriptions', 'Personal', 'Travel']) addC(lg, n);
    addC(sg, 'Uncategorized');
    this.budgets.push(b);
    this.states.set(b.id, s);
    this.batches.set(b.id, []);
    return structuredClone(b);
  }

  async secretPutStatus(label: string, secret: string): Promise<SecretPutStatus> {
    if (!isValidLabel(label)) {
      throw new MockIpcError('validation_error', "Label must be 1-64 characters using letters, digits, '_', '-', '.'");
    }
    if (!secret) throw new MockIpcError('validation_error', 'Secret value must not be empty');
    const chars = [...secret];
    this.storedLabels.add(label.trim());
    return { stored: true, last4: chars.slice(-4).join('') };
  }

  async secretHas(label: string): Promise<boolean> {
    if (!isValidLabel(label)) return false;
    return this.storedLabels.has(label.trim());
  }

  async secretDelete(label: string): Promise<void> {
    this.storedLabels.delete(label.trim());
  }

  async unlockVault(passphrase: string): Promise<void> {
    if (passphrase.length < 8) {
      throw new MockIpcError('validation_error', 'Passphrase must be at least 8 characters');
    }
    this.vaultLocked = false;
  }

  // -------------------------------------------------------------------------
  // Accounts
  // -------------------------------------------------------------------------

  async listAccounts(budgetId: string): Promise<AccountWithBalance[]> {
    const s = this.getState(budgetId);
    return s.accounts
      .slice()
      .sort((a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name))
      .map((a) => {
        const balanceMinor = s.txns
          .filter((t) => t.accountId === a.id && t.sourceDeletedAt === null && t.pending === 0)
          .reduce((sum, t) => sum + t.amountMinor, 0);
        return { ...structuredClone(a), balanceMinor };
      });
  }

  async createAccount(input: CreateAccountInput): Promise<Account> {
    const b = this.getBudget(input.budgetId);
    const name = input.name.trim();
    if (!name) throw new MockIpcError('validation_error', 'account name must not be empty');
    if (!ACCOUNT_TYPES.includes(input.type)) {
      throw new MockIpcError('validation_error', `invalid account type '${input.type}'`);
    }
    const starting = input.startingBalanceMinor ?? 0;
    const date = input.startingBalanceDate ?? todayIsoDate();
    if (!isValidIsoDate(date)) throw new MockIpcError('validation_error', `invalid date '${date}'`);
    const includeInBudget = input.includeInBudget ?? input.type !== 'loan';

    return this.runMutation(input.budgetId, `Create account ${name}`, (s) => {
      const maxSort = s.accounts.reduce((m, a) => Math.max(m, a.sortOrder), 0);
      const now = nowIso();
      const acct: Account = {
        id: uid('acct'),
        budgetId: b.id,
        type: input.type,
        name,
        mask: input.mask ?? null,
        currencyCode: b.currencyCode,
        startingBalanceMinor: starting,
        startingBalanceDate: date,
        isClosed: 0,
        includeInBudget: includeInBudget ? 1 : 0,
        plaidAccountId: null,
        plaidItemId: null,
        plaidBalanceCurrentMinor: null,
        plaidBalanceUpdatedAt: null,
        sortOrder: input.sortOrder ?? maxSort + 10,
        createdAt: now,
        updatedAt: now,
      };
      s.accounts.push(acct);

      let openingCat: string | null = null;
      if (includeInBudget && isCashAccountType(input.type)) {
        openingCat =
          starting >= 0
            ? this.findDefaultIncome(s).id
            : this.findUncategorized(s).id;
      }
      s.txns.push({
        id: uid('txn'),
        budgetId: b.id,
        accountId: acct.id,
        postedDate: date,
        amountMinor: starting,
        payeeId: null,
        rawPayee: 'Opening Balance',
        normalizedPayee: null,
        memo: 'Opening Balance',
        isCleared: 1,
        isReconciled: 0,
        pending: 0,
        source: 'manual',
        isOpeningBalance: 1,
        externalId: null,
        pendingTransactionId: null,
        importHash: null,
        importBatchId: null,
        transferPairId: null,
        categoryId: openingCat,
        plaidPfcPrimary: null,
        plaidPfcDetailed: null,
        userEditedFieldsJson: '{}',
        sourceDeletedAt: null,
        reviewStatus: 'ok',
        createdAt: now,
        updatedAt: now,
      });

      if (input.type === 'credit_card' && includeInBudget) {
        this.ensureCcPaymentCategory(s, b.id, acct);
      }
      return acct;
    });
  }

  private ensureCcPaymentCategory(s: MockBudgetState, budgetId: string, acct: Account): void {
    if (s.categories.some((c) => c.isCreditCardPayment === 1 && c.accountId === acct.id)) return;
    let group = s.groups.find((g) => g.name === 'Credit Cards');
    if (!group) {
      group = {
        id: uid('grp'),
        budgetId,
        name: 'Credit Cards',
        sortOrder: 50,
        isArchived: 0,
      };
      s.groups.push(group);
    }
    s.categories.push({
      id: uid('cat'),
      budgetId,
      groupId: group.id,
      name: `${acct.name} Payment`,
      isIncome: 0,
      isCreditCardPayment: 1,
      accountId: acct.id,
      sortOrder: s.categories.length * 10,
      isArchived: 0,
    });
  }

  async updateAccount(accountId: string, input: UpdateAccountInput): Promise<Account> {
    const acct0 = this.getState(this.findAccountBudgetId(accountId)).accounts.find(
      (a) => a.id === accountId,
    );
    if (!acct0) throw new MockIpcError('not_found', `account ${accountId} not found`);
    const bid = acct0.budgetId;
    return this.runMutation(bid, `Update account ${acct0.name}`, (s) => {
      const acct = s.accounts.find((a) => a.id === accountId);
      if (!acct) throw new MockIpcError('not_found', `account ${accountId}`);
      if (input.name !== undefined && input.name !== null) {
        if (!input.name.trim()) throw new MockIpcError('validation_error', 'account name must not be empty');
        acct.name = input.name.trim();
      }
      if (input.mask !== undefined && input.mask !== null) acct.mask = input.mask;
      if (input.isClosed !== undefined && input.isClosed !== null) acct.isClosed = input.isClosed ? 1 : 0;
      if (input.includeInBudget !== undefined && input.includeInBudget !== null) {
        acct.includeInBudget = input.includeInBudget ? 1 : 0;
      }
      if (input.sortOrder !== undefined && input.sortOrder !== null) acct.sortOrder = input.sortOrder;
      if (input.startingBalanceDate !== undefined && input.startingBalanceDate !== null) {
        if (!isValidIsoDate(input.startingBalanceDate)) {
          throw new MockIpcError('validation_error', 'invalid starting balance date');
        }
        acct.startingBalanceDate = input.startingBalanceDate;
      }
      if (input.startingBalanceMinor !== undefined && input.startingBalanceMinor !== null) {
        acct.startingBalanceMinor = input.startingBalanceMinor;
      }
      acct.updatedAt = nowIso();

      const opening = s.txns.find((t) => t.accountId === acct.id && t.isOpeningBalance === 1);
      if (opening && opening.isReconciled !== 1) {
        opening.amountMinor = acct.startingBalanceMinor;
        opening.postedDate = acct.startingBalanceDate;
        opening.updatedAt = nowIso();
      }
      if (acct.type === 'credit_card' && acct.includeInBudget === 1) {
        this.ensureCcPaymentCategory(s, bid, acct);
      }
      return acct;
    });
  }

  private findAccountBudgetId(accountId: string): string {
    for (const [bid, s] of this.states) {
      if (s.accounts.some((a) => a.id === accountId)) return bid;
    }
    throw new MockIpcError('not_found', `account ${accountId} not found`);
  }

  async setAccountClosed(accountId: string, isClosed: boolean): Promise<Account> {
    return this.updateAccount(accountId, { isClosed });
  }

  async deleteAccount(accountId: string): Promise<void> {
    const bid = this.findAccountBudgetId(accountId);
    this.runMutation(bid, 'Delete account', (s) => {
      const acct = s.accounts.find((a) => a.id === accountId);
      if (!acct) throw new MockIpcError('not_found', `account ${accountId}`);
      if (s.txns.some((t) => t.accountId === accountId && t.isReconciled === 1)) {
        throw new MockIpcError('reconciled_locked', 'cannot delete an account with reconciled transactions');
      }
      const removedTxnIds = new Set(s.txns.filter((t) => t.accountId === accountId).map((t) => t.id));
      // Remove partner legs of transfers to/from deleted account as well (ON DELETE CASCADE on pair is handled explicitly).
      const pairIds = new Set(
        s.txns.filter((t) => removedTxnIds.has(t.id) && t.transferPairId).map((t) => t.transferPairId as string),
      );
      const allDeletedIds = new Set(
        s.txns
          .filter((t) => removedTxnIds.has(t.id) || (t.transferPairId && pairIds.has(t.transferPairId)))
          .map((t) => t.id),
      );
      s.txns = s.txns.filter((t) => !allDeletedIds.has(t.id));
      s.splits = s.splits.filter((sp) => !allDeletedIds.has(sp.transactionId));
      s.categories = s.categories.filter((c) => c.accountId !== accountId);
      s.accounts = s.accounts.filter((a) => a.id !== accountId);
    });
  }

  // -------------------------------------------------------------------------
  // Categories & payees
  // -------------------------------------------------------------------------

  async listCategoryTree(budgetId: string): Promise<CategoryTree> {
    const s = this.getState(budgetId);
    return {
      groups: structuredClone(s.groups.slice().sort((a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name))),
      categories: structuredClone(s.categories.slice().sort((a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name))),
    };
  }

  async createCategoryGroup(input: CreateCategoryGroupInput): Promise<CategoryGroup> {
    const name = input.name.trim();
    if (!name) throw new MockIpcError('validation_error', 'group name must not be empty');
    return this.runMutation(input.budgetId, `Create category group ${name}`, (s) => {
      const maxSort = s.groups.reduce((m, g) => Math.max(m, g.sortOrder), 0);
      const g: CategoryGroup = {
        id: uid('grp'),
        budgetId: input.budgetId,
        name,
        sortOrder: input.sortOrder ?? maxSort + 10,
        isArchived: 0,
      };
      s.groups.push(g);
      return g;
    });
  }

  async updateCategoryGroup(groupId: string, patch: CategoryGroupPatch): Promise<CategoryGroup> {
    const bid = this.findGroupBudgetId(groupId);
    return this.runMutation(bid, 'Update category group', (s) => {
      const g = s.groups.find((x) => x.id === groupId);
      if (!g) throw new MockIpcError('not_found', `group ${groupId}`);
      if (patch.name !== undefined && patch.name !== null) {
        if (!patch.name.trim()) throw new MockIpcError('validation_error', 'group name must not be empty');
        g.name = patch.name.trim();
      }
      if (patch.sortOrder !== undefined && patch.sortOrder !== null) g.sortOrder = patch.sortOrder;
      if (patch.isArchived !== undefined && patch.isArchived !== null) g.isArchived = patch.isArchived ? 1 : 0;
      return g;
    });
  }

  private findGroupBudgetId(groupId: string): string {
    for (const [bid, s] of this.states) {
      if (s.groups.some((g) => g.id === groupId)) return bid;
    }
    throw new MockIpcError('not_found', `group ${groupId} not found`);
  }

  async createCategory(input: CreateCategoryInput): Promise<Category> {
    const s0 = this.getState(input.budgetId);
    if (!s0.groups.some((g) => g.id === input.groupId)) {
      throw new MockIpcError('validation_error', `group ${input.groupId} not found`);
    }
    const name = input.name.trim();
    if (!name) throw new MockIpcError('validation_error', 'category name must not be empty');
    return this.runMutation(input.budgetId, `Create category ${name}`, (s) => {
      if (s.categories.some((c) => c.groupId === input.groupId && c.name.toLowerCase() === name.toLowerCase())) {
        throw new MockIpcError('validation_error', `category '${name}' already exists in group`);
      }
      const c: Category = {
        id: uid('cat'),
        budgetId: input.budgetId,
        groupId: input.groupId,
        name,
        isIncome: input.isIncome ? 1 : 0,
        isCreditCardPayment: 0,
        accountId: null,
        sortOrder: input.sortOrder ?? s.categories.length * 10,
        isArchived: 0,
      };
      s.categories.push(c);
      return c;
    });
  }

  async updateCategory(categoryId: string, patch: CategoryPatch): Promise<Category> {
    let bid = '';
    for (const [b, s] of this.states) {
      if (s.categories.some((c) => c.id === categoryId)) bid = b;
    }
    if (!bid) throw new MockIpcError('not_found', `category ${categoryId} not found`);
    return this.runMutation(bid, 'Update category', (s) => {
      const c = s.categories.find((x) => x.id === categoryId);
      if (!c) throw new MockIpcError('not_found', `category ${categoryId}`);
      if (patch.name !== undefined && patch.name !== null) {
        if (!patch.name.trim()) throw new MockIpcError('validation_error', 'category name must not be empty');
        c.name = patch.name.trim();
      }
      if (patch.groupId !== undefined && patch.groupId !== null) {
        if (!s.groups.some((g) => g.id === patch.groupId)) {
          throw new MockIpcError('validation_error', 'target group not found');
        }
        c.groupId = patch.groupId;
      }
      if (patch.sortOrder !== undefined && patch.sortOrder !== null) c.sortOrder = patch.sortOrder;
      if (patch.isArchived !== undefined && patch.isArchived !== null) c.isArchived = patch.isArchived ? 1 : 0;
      return c;
    });
  }

  async deleteCategory(categoryId: string): Promise<void> {
    let bid = '';
    for (const [b, s] of this.states) {
      if (s.categories.some((c) => c.id === categoryId)) bid = b;
    }
    if (!bid) throw new MockIpcError('not_found', `category ${categoryId} not found`);
    this.runMutation(bid, 'Delete category', (s) => {
      const cat = s.categories.find((c) => c.id === categoryId);
      if (!cat) throw new MockIpcError('not_found', 'category not found');
      if (cat.isIncome === 1 && cat.name === 'Ready to Assign') {
        throw new MockIpcError('validation_error', 'cannot delete default income category');
      }
      if (cat.name === 'Uncategorized') {
        throw new MockIpcError('validation_error', 'cannot delete Uncategorized category');
      }
      const uncat = this.findUncategorized(s);
      for (const t of s.txns) {
        if (t.categoryId === categoryId) t.categoryId = uncat.id;
      }
      for (const sp of s.splits) {
        if (sp.categoryId === categoryId) sp.categoryId = uncat.id;
      }
      s.allocs = s.allocs.filter((a) => a.categoryId !== categoryId);
      s.categories = s.categories.filter((c) => c.id !== categoryId);
    });
  }

  async listPayees(budgetId: string): Promise<Payee[]> {
    return structuredClone(
      this.getState(budgetId).payees.slice().sort((a, b) => a.displayName.localeCompare(b.displayName)),
    );
  }

  async deletePayee(payeeId: string): Promise<void> {
    let bid = '';
    for (const [b, s] of this.states) {
      if (s.payees.some((p) => p.id === payeeId)) bid = b;
    }
    if (!bid) throw new MockIpcError('not_found', 'payee not found');
    this.runMutation(bid, 'Delete payee', (s) => {
      for (const t of s.txns) {
        if (t.payeeId === payeeId) t.payeeId = null;
      }
      s.payees = s.payees.filter((p) => p.id !== payeeId);
    });
  }

  // -------------------------------------------------------------------------
  // Transactions & transfers
  // -------------------------------------------------------------------------

  private validateCategorization(
    s: MockBudgetState,
    account: Account,
    amountMinor: number,
    categoryId: string | null | undefined,
    splits: SplitInput[] | null | undefined,
  ): { categoryId: string | null; splits: { categoryId: string; amountMinor: number; memo: string }[] } {
    const cashType = isCashAccountType(account.type);
    if (splits && splits.length > 0) {
      const sum = splits.reduce((a, x) => a + x.amountMinor, 0);
      if (sum !== amountMinor) {
        throw new MockIpcError('validation_error', `split sum ${sum} does not equal transaction amount ${amountMinor}`);
      }
      const uncat = this.findUncategorized(s);
      const norm = splits.map((sp) => {
        const cid = sp.categoryId ?? uncat.id;
        const cat = s.categories.find((c) => c.id === cid);
        if (!cat) throw new MockIpcError('validation_error', `split category ${cid} not found`);
        if (cat.isCreditCardPayment === 1) {
          throw new MockIpcError('validation_error', 'credit-card payment categories cannot be assigned to splits');
        }
        if (cat.isIncome === 1 && !cashType) {
          throw new MockIpcError('validation_error', 'income categories are only permitted on cash account splits');
        }
        return { categoryId: cat.id, amountMinor: sp.amountMinor, memo: sp.memo ?? '' };
      });
      return { categoryId: null, splits: norm };
    }
    if (categoryId) {
      const cat = s.categories.find((c) => c.id === categoryId);
      if (!cat) throw new MockIpcError('validation_error', `category ${categoryId} not found`);
      if (cat.isCreditCardPayment === 1) {
        throw new MockIpcError('validation_error', 'credit-card payment categories cannot be assigned directly to transactions');
      }
      if (cat.isIncome === 1 && !cashType) {
        throw new MockIpcError('validation_error', 'income categories are only permitted on cash account transactions');
      }
      return { categoryId: cat.id, splits: [] };
    }
    if (account.includeInBudget === 1) {
      return { categoryId: this.findUncategorized(s).id, splits: [] };
    }
    return { categoryId: null, splits: [] };
  }

  private makeTxnRow(
    bid: string,
    acctId: string,
    fields: Partial<TransactionRow> & { postedDate: string; amountMinor: number },
  ): TransactionRow {
    const now = nowIso();
    return {
      id: uid('txn'),
      budgetId: bid,
      accountId: acctId,
      postedDate: fields.postedDate,
      amountMinor: fields.amountMinor,
      payeeId: fields.payeeId ?? null,
      rawPayee: fields.rawPayee ?? '',
      normalizedPayee: fields.normalizedPayee ?? null,
      memo: fields.memo ?? '',
      isCleared: fields.isCleared ?? 0,
      isReconciled: fields.isReconciled ?? 0,
      pending: fields.pending ?? 0,
      source: fields.source ?? 'manual',
      isOpeningBalance: fields.isOpeningBalance ?? 0,
      externalId: null,
      pendingTransactionId: null,
      importHash: null,
      importBatchId: null,
      transferPairId: fields.transferPairId ?? null,
      categoryId: fields.categoryId ?? null,
      plaidPfcPrimary: null,
      plaidPfcDetailed: null,
      userEditedFieldsJson: fields.userEditedFieldsJson ?? '{}',
      sourceDeletedAt: null,
      reviewStatus: fields.reviewStatus ?? 'ok',
      createdAt: now,
      updatedAt: now,
    };
  }

  async listTransactions(
    budgetId: string,
    filter: TransactionFilter = {},
  ): Promise<TransactionPage> {
    const s = this.getState(budgetId);
    let rows = s.txns.filter((t) => t.sourceDeletedAt === null && t.budgetId === budgetId);
    if (filter.includeOpening === false) rows = rows.filter((t) => t.isOpeningBalance === 0);
    if (filter.accountId) rows = rows.filter((t) => t.accountId === filter.accountId);
    if (filter.categoryId) {
      const cid = filter.categoryId;
      const withSplit = new Set(
        s.splits.filter((sp) => sp.categoryId === cid).map((sp) => sp.transactionId),
      );
      rows = rows.filter((t) => t.categoryId === cid || withSplit.has(t.id));
    }
    if (filter.uncategorizedOnly === true) {
      const uncatIds = new Set(
        s.categories
          .filter((c) => c.name === 'Uncategorized' && c.isIncome === 0 && c.isCreditCardPayment === 0)
          .map((c) => c.id),
      );
      const acctOb = new Map(s.accounts.map((a) => [a.id, a.includeInBudget === 1]));
      const splitParents = new Set(s.splits.map((sp) => sp.transactionId));
      rows = rows.filter(
        (t) =>
          t.pending === 0 &&
          !splitParents.has(t.id) &&
          !t.transferPairId &&
          t.isOpeningBalance === 0 &&
          acctOb.get(t.accountId) === true &&
          (t.categoryId === null || uncatIds.has(t.categoryId)),
      );
    }
    if (filter.reviewStatus) rows = rows.filter((t) => t.reviewStatus === filter.reviewStatus);
    if (filter.source) rows = rows.filter((t) => t.source === filter.source);
    if (filter.search && filter.search.trim()) {
      const q = filter.search.trim().toLowerCase();
      rows = rows.filter(
        (t) => t.rawPayee.toLowerCase().includes(q) || t.memo.toLowerCase().includes(q),
      );
    }
    if (filter.month) {
      validateYm(filter.month);
      const first = `${filter.month}-01`;
      const last = `${filter.month}-31`;
      rows = rows.filter((t) => t.postedDate >= first && t.postedDate <= last);
    }
    if (filter.fromDate) rows = rows.filter((t) => t.postedDate >= (filter.fromDate as string));
    if (filter.toDate) rows = rows.filter((t) => t.postedDate <= (filter.toDate as string));
    if (filter.isCleared !== undefined && filter.isCleared !== null) {
      rows = rows.filter((t) => t.isCleared === (filter.isCleared ? 1 : 0));
    }
    const totalCount = rows.length;
    rows.sort((a, b) => b.postedDate.localeCompare(a.postedDate) || b.id.localeCompare(a.id));
    const limit = Math.min(1000, Math.max(1, filter.limit ?? 100));
    const offset = Math.max(0, filter.offset ?? 0);
    const pageRows = rows.slice(offset, offset + limit);
    return {
      items: structuredClone(pageRows.map((t) => toTransactionView(s, t))),
      totalCount,
    };
  }

  async createTransaction(input: CreateTransactionInput): Promise<TransactionRow> {
    const s0 = this.getState(input.budgetId);
    const account = s0.accounts.find((a) => a.id === input.accountId);
    if (!account) throw new MockIpcError('validation_error', `account ${input.accountId} not found in budget`);
    if (!isValidIsoDate(input.postedDate)) {
      throw new MockIpcError('validation_error', `invalid posted_date '${input.postedDate}'`);
    }
    if (!Number.isSafeInteger(input.amountMinor)) {
      throw new MockIpcError('validation_error', 'amount_minor must be integer cents');
    }
    return this.runMutation(input.budgetId, `Create transaction ${input.payeeName ?? ''}`.trim(), (s) => {
      const acct = s.accounts.find((a) => a.id === input.accountId) as Account;
      const validated = this.validateCategorization(s, acct, input.amountMinor, input.categoryId, input.splits);
      const hasPayeeName = input.payeeName && input.payeeName.trim().length > 0;
      const payeeInfo = hasPayeeName
        ? this.upsertPayee(s, input.payeeName as string)
        : input.payeeId
          ? (() => {
              const p = s.payees.find((x) => x.id === input.payeeId);
              return p ? { id: p.id, display: p.displayName, normalized: p.normalizedName } : null;
            })()
          : null;
      const row = this.makeTxnRow(input.budgetId, acct.id, {
        postedDate: input.postedDate,
        amountMinor: input.amountMinor,
        payeeId: payeeInfo?.id ?? null,
        rawPayee: payeeInfo?.display ?? '',
        normalizedPayee: payeeInfo?.normalized ?? null,
        memo: input.memo ?? '',
        categoryId: validated.categoryId,
        isCleared: input.isCleared ? 1 : 0,
        source: input.source ?? 'manual',
        reviewStatus: input.reviewStatus ?? 'ok',
      });
      s.txns.push(row);
      validated.splits.forEach((sp, i) => {
        s.splits.push({
          id: uid('sp'),
          transactionId: row.id,
          categoryId: sp.categoryId,
          amountMinor: sp.amountMinor,
          memo: sp.memo,
          sortOrder: i,
        });
      });
      return row;
    });
  }

  async updateTransaction(transactionId: string, input: UpdateTransactionInput): Promise<TransactionRow> {
    const bid = this.findTxnBudgetId(transactionId);
    const updated = this.runMutation(bid, 'Update transaction', (s) => {
      const t = s.txns.find((x) => x.id === transactionId);
      if (!t) throw new MockIpcError('not_found', `transaction ${transactionId}`);
      const acct = s.accounts.find((a) => a.id === t.accountId) as Account;
      const siblings = t.transferPairId
        ? s.txns.filter((x) => x.transferPairId === t.transferPairId && x.id !== t.id)
        : [];
      const allLegs = [t, ...siblings];
      if (
        (input.amountMinor !== undefined && input.amountMinor !== null) ||
        (input.postedDate !== undefined && input.postedDate !== null) ||
        input.splits !== undefined
      ) {
        if (allLegs.some((l) => l.isReconciled === 1)) {
          throw new MockIpcError('reconciled_locked', 'cannot edit amount/date/splits of a reconciled transaction');
        }
      }

      if (t.transferPairId && (input.categoryId !== undefined || input.clearCategory)) {
        throw new MockIpcError('validation_error', 'transfer legs cannot be re-categorized via update_transaction');
      }

      if (input.postedDate !== undefined && input.postedDate !== null) {
        if (!isValidIsoDate(input.postedDate)) throw new MockIpcError('validation_error', 'invalid posted_date');
        for (const l of allLegs) l.postedDate = input.postedDate;
      }

      const nextAmount = input.amountMinor ?? t.amountMinor;
      if (t.transferPairId) {
        if (nextAmount === 0) throw new MockIpcError('validation_error', 'transfer amount must be non-zero');
        for (const l of allLegs) {
          const sign = l.id === t.id ? Math.sign(t.amountMinor) : -Math.sign(t.amountMinor);
          l.amountMinor = Math.abs(nextAmount) * sign;
        }
      } else {
        if (input.amountMinor !== undefined && input.amountMinor !== null) t.amountMinor = input.amountMinor;
        if (input.splits !== undefined && input.splits !== null && input.splits.length > 0) {
          const val = this.validateCategorization(s, acct, t.amountMinor, null, input.splits);
          s.splits = s.splits.filter((sp) => sp.transactionId !== t.id);
          val.splits.forEach((sp, i) => {
            s.splits.push({
              id: uid('sp'),
              transactionId: t.id,
              categoryId: sp.categoryId,
              amountMinor: sp.amountMinor,
              memo: sp.memo,
              sortOrder: i,
            });
          });
          t.categoryId = null;
        } else if (input.clearSplits) {
          s.splits = s.splits.filter((sp) => sp.transactionId !== t.id);
          if (input.clearCategory) {
            t.categoryId = acct.includeInBudget === 1 ? this.findUncategorized(s).id : null;
          } else if (input.categoryId !== undefined && input.categoryId !== null) {
            const val = this.validateCategorization(s, acct, t.amountMinor, input.categoryId, null);
            t.categoryId = val.categoryId;
          } else {
            t.categoryId = this.findUncategorized(s).id;
          }
        } else if (input.clearCategory) {
          s.splits = s.splits.filter((sp) => sp.transactionId !== t.id);
          t.categoryId = acct.includeInBudget === 1 ? this.findUncategorized(s).id : null;
        } else if (input.categoryId !== undefined && input.categoryId !== null) {
          s.splits = s.splits.filter((sp) => sp.transactionId !== t.id);
          const val = this.validateCategorization(s, acct, t.amountMinor, input.categoryId, null);
          t.categoryId = val.categoryId;
        } else if (input.amountMinor !== undefined) {
          this.validateCategorization(s, acct, t.amountMinor, t.categoryId, null);
        }
      }

      if (input.memo !== undefined && input.memo !== null) {
        for (const l of allLegs) l.memo = input.memo as string;
      }
      if (input.payeeName !== undefined || input.payeeId !== undefined) {
        const pn = input.payeeName?.trim() ?? '';
        if (pn) {
          const p = this.upsertPayee(s, pn);
          t.payeeId = p.id;
          t.rawPayee = p.display;
          t.normalizedPayee = p.normalized;
        } else if (input.payeeId) {
          const p = s.payees.find((x) => x.id === input.payeeId);
          if (p) {
            t.payeeId = p.id;
            t.rawPayee = p.displayName;
            t.normalizedPayee = p.normalizedName;
          }
        } else if (input.payeeName === '') {
          t.payeeId = null;
          t.rawPayee = '';
          t.normalizedPayee = null;
        }
      }
      if (input.isCleared !== undefined && input.isCleared !== null) {
        if (t.isReconciled === 1 && !input.isCleared) {
          throw new MockIpcError('reconciled_locked', 'cannot un-clear a reconciled transaction');
        }
        t.isCleared = input.isCleared ? 1 : 0;
      }
      if (input.reviewStatus !== undefined && input.reviewStatus !== null) t.reviewStatus = input.reviewStatus;
      for (const l of allLegs) l.updatedAt = nowIso();
      return t;
    });
    if (input.categoryId !== undefined && input.categoryId !== null) {
      this.plaidSvc.learnFromTransaction(transactionId);
    }
    return updated;
  }

  private findTxnBudgetId(txnId: string): string {
    for (const [bid, s] of this.states) {
      if (s.txns.some((t) => t.id === txnId)) return bid;
    }
    throw new MockIpcError('not_found', `transaction ${txnId} not found`);
  }

  async deleteTransaction(transactionId: string): Promise<string[]> {
    const bid = this.findTxnBudgetId(transactionId);
    return this.runMutation(bid, 'Delete transaction', (s) => {
      const t = s.txns.find((x) => x.id === transactionId);
      if (!t) throw new MockIpcError('not_found', 'transaction not found');
      const legs = t.transferPairId
        ? s.txns.filter((x) => x.transferPairId === t.transferPairId)
        : [t];
      if (legs.some((l) => l.isReconciled === 1)) {
        throw new MockIpcError('reconciled_locked', 'cannot delete a reconciled transaction; unreconcile first');
      }
      const ids = legs.map((l) => l.id);
      const idSet = new Set(ids);
      s.splits = s.splits.filter((sp) => !idSet.has(sp.transactionId));
      s.txns = s.txns.filter((x) => !idSet.has(x.id));
      return ids;
    });
  }

  async setTransactionCleared(transactionId: string, isCleared: boolean): Promise<void> {
    const bid = this.findTxnBudgetId(transactionId);
    this.runMutation(bid, 'Set cleared flag', (s) => {
      const t = s.txns.find((x) => x.id === transactionId);
      if (!t) throw new MockIpcError('not_found', 'transaction not found');
      if (t.isReconciled === 1 && !isCleared) {
        throw new MockIpcError('reconciled_locked', 'cannot un-clear a reconciled transaction');
      }
      t.isCleared = isCleared ? 1 : 0;
      t.updatedAt = nowIso();
    });
  }

  async createTransfer(input: CreateTransferInput): Promise<TransferPairResult> {
    const s0 = this.getState(input.budgetId);
    const from = s0.accounts.find((a) => a.id === input.fromAccountId);
    const to = s0.accounts.find((a) => a.id === input.toAccountId);
    if (!from || !to) throw new MockIpcError('validation_error', 'account not found in budget');
    if (input.amountMinor <= 0) throw new MockIpcError('validation_error', 'transfer amount must be positive');
    if (from.id === to.id) throw new MockIpcError('validation_error', 'cannot transfer between the same account');
    if (!isValidIsoDate(input.postedDate)) throw new MockIpcError('validation_error', 'invalid transfer date');

    const fromObCash = from.includeInBudget === 1 && isCashAccountType(from.type);
    const toObCash = to.includeInBudget === 1 && isCashAccountType(to.type);
    const toCc = to.type === 'credit_card';
    if (from.type === 'credit_card') {
      throw new MockIpcError('validation_error', 'transfers out of a credit card (CC -> any) are not supported in v1');
    }

    let fromCat: string | null = null;
    let toCat: string | null = null;
    if (toCc) {
      if (!fromObCash) throw new MockIpcError('validation_error', 'credit-card payments must come from an on-budget cash account');
      if (input.categoryId) throw new MockIpcError('validation_error', 'credit-card payment transfers do not take a category');
    } else if (fromObCash && toObCash) {
      if (input.categoryId) throw new MockIpcError('validation_error', 'transfers between on-budget cash accounts cannot be categorized');
    } else if ((fromObCash && to.includeInBudget === 0) || (toObCash && from.includeInBudget === 0)) {
      if (!input.categoryId) throw new MockIpcError('validation_error', 'transfers involving an off-budget account require a category on the on-budget cash leg');
      const cat = s0.categories.find((c) => c.id === input.categoryId);
      if (!cat) throw new MockIpcError('validation_error', 'off-budget transfer category not found');
      if (cat.isCreditCardPayment === 1) throw new MockIpcError('validation_error', 'off-budget transfer category cannot be a credit-card payment category');
      const cashAcct = fromObCash ? from : to;
      if (cat.isIncome === 1 && !isCashAccountType(cashAcct.type)) {
        throw new MockIpcError('validation_error', 'income category only allowed on cash accounts');
      }
      if (fromObCash) fromCat = cat.id;
      else toCat = cat.id;
    }

    return this.runMutation(input.budgetId, `Transfer ${from.name} → ${to.name}`, (s) => {
      const pairId = uid('pair');
      const memo = input.memo ?? '';
      const cleared = input.isCleared ? 1 : 0;
      const f = this.makeTxnRow(input.budgetId, from.id, {
        postedDate: input.postedDate,
        amountMinor: -input.amountMinor,
        rawPayee: `Transfer to ${to.name}`,
        normalizedPayee: normalizePayeeName(`transfer to ${to.name}`),
        memo,
        isCleared: cleared,
        transferPairId: pairId,
        categoryId: fromCat,
      });
      const t = this.makeTxnRow(input.budgetId, to.id, {
        postedDate: input.postedDate,
        amountMinor: input.amountMinor,
        rawPayee: `Transfer from ${from.name}`,
        normalizedPayee: normalizePayeeName(`transfer from ${from.name}`),
        memo,
        isCleared: cleared,
        transferPairId: pairId,
        categoryId: toCat,
      });
      s.txns.push(f, t);
      return { fromLeg: f, toLeg: t };
    });
  }

  // -------------------------------------------------------------------------
  // Reconciliation (ACCOUNTING.md §9)
  // -------------------------------------------------------------------------

  private reconcileRows(s: MockBudgetState, accountId: string, statementDate: string) {
    return s.txns
      .filter(
        (t) =>
          t.accountId === accountId &&
          t.postedDate <= statementDate &&
          t.sourceDeletedAt === null &&
          t.pending === 0,
      )
      .sort((a, b) => a.postedDate.localeCompare(b.postedDate) || a.id.localeCompare(b.id));
  }

  async getReconcilePreview(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
  ): Promise<ReconcilePreview> {
    const bid = this.findAccountBudgetId(accountId);
    const s = this.getState(bid);
    if (!isValidIsoDate(statementDate)) throw new MockIpcError('validation_error', 'invalid statement_date');
    const rows = this.reconcileRows(s, accountId, statementDate);
    const cleared = rows.filter((t) => t.isCleared === 1).reduce((sum, t) => sum + t.amountMinor, 0);
    const working = rows.reduce((sum, t) => sum + t.amountMinor, 0);
    return {
      accountId,
      statementDate,
      statementBalanceMinor,
      clearedBalanceMinor: cleared,
      workingBalanceMinor: working,
      differenceMinor: statementBalanceMinor - cleared,
      unclearedTransactions: structuredClone(rows.filter((t) => t.isCleared === 0)),
    };
  }

  async reconcileAccount(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
    createAdjustment: boolean,
  ): Promise<ReconcileOutcome> {
    const bid = this.findAccountBudgetId(accountId);
    return this.runMutation(bid, `Reconcile account as of ${statementDate}`, (s) => {
      const acct = s.accounts.find((a) => a.id === accountId) as Account;
      const rows = this.reconcileRows(s, accountId, statementDate);
      const cleared = rows.filter((t) => t.isCleared === 1).reduce((sum, t) => sum + t.amountMinor, 0);
      const delta = statementBalanceMinor - cleared;
      if (delta !== 0 && !createAdjustment) {
        return {
          completed: false,
          accountId,
          statementDate,
          statementBalanceMinor,
          clearedBalanceMinor: cleared,
          differenceMinor: delta,
          reconciledCount: 0,
          adjustmentTransactionId: null,
        };
      }
      let adjId: string | null = null;
      if (delta !== 0) {
        const catId =
          delta < 0 || acct.type === 'credit_card'
            ? this.findUncategorized(s).id
            : this.findDefaultIncome(s).id;
        const payee = this.upsertPayee(s, 'Reconciliation Adjustment');
        const adj = this.makeTxnRow(bid, accountId, {
          postedDate: statementDate,
          amountMinor: delta,
          payeeId: payee.id,
          rawPayee: 'Reconciliation Adjustment',
          normalizedPayee: 'reconciliation adjustment',
          memo: `Reconciliation adjustment for statement dated ${statementDate}`,
          categoryId: catId,
          isCleared: 1,
          isReconciled: 1,
        });
        s.txns.push(adj);
        adjId = adj.id;
      }
      let count = 0;
      for (const t of s.txns) {
        if (
          t.accountId === accountId &&
          t.postedDate <= statementDate &&
          t.sourceDeletedAt === null &&
          t.pending === 0 &&
          (t.isReconciled === 0 || t.isCleared === 0)
        ) {
          t.isCleared = 1;
          t.isReconciled = 1;
          t.updatedAt = nowIso();
          count++;
        }
      }
      return {
        completed: true,
        accountId,
        statementDate,
        statementBalanceMinor,
        clearedBalanceMinor: statementBalanceMinor,
        differenceMinor: 0,
        reconciledCount: count,
        adjustmentTransactionId: adjId,
      };
    });
  }

  async unreconcileAccount(accountId: string, fromDate?: string | null): Promise<number> {
    const bid = this.findAccountBudgetId(accountId);
    return this.runMutation(bid, 'Unreconcile account', (s) => {
      let count = 0;
      for (const t of s.txns) {
        if (t.accountId !== accountId || t.isReconciled !== 1) continue;
        if (fromDate && t.postedDate < fromDate) continue;
        t.isReconciled = 0;
        t.updatedAt = nowIso();
        count++;
      }
      return count;
    });
  }

  async unreconcileTransaction(transactionId: string): Promise<void> {
    const bid = this.findTxnBudgetId(transactionId);
    this.runMutation(bid, 'Unreconcile transaction', (s) => {
      const t = s.txns.find((x) => x.id === transactionId);
      if (!t) throw new MockIpcError('not_found', 'transaction not found');
      t.isReconciled = 0;
      t.updatedAt = nowIso();
    });
  }

  // -------------------------------------------------------------------------
  // Budget engine
  // -------------------------------------------------------------------------

  async getBudgetMonth(budgetId: string, month: string): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    if (!isValidYm(ym)) throw new MockIpcError('validation_error', `invalid month '${month}'`);
    return computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), ym);
  }

  private ensureMonthRow(s: MockBudgetState, ym: string): MockBudgetState['months'][number] {
    let row = s.months.find((m) => m.month === ym);
    if (!row) {
      row = { id: uid('bmonth'), month: ym, incomeHeldMinor: null, notes: '' };
      s.months.push(row);
    }
    return row;
  }

  private upsertAlloc(s: MockBudgetState, ym: string, categoryId: string, budgetedMinor: number): void {
    const existing = s.allocs.find((a) => a.month === ym && a.categoryId === categoryId);
    if (existing) {
      if (budgetedMinor === 0) s.allocs = s.allocs.filter((a) => a !== existing);
      else existing.budgetedMinor = budgetedMinor;
    } else if (budgetedMinor !== 0) {
      const bm = this.ensureMonthRow(s, ym);
      s.allocs.push({ budgetMonthId: bm.id, month: ym, categoryId, budgetedMinor });
    } else {
      // Touch materialized month row to match Rust behavior (creates budget_months row).
      this.ensureMonthRow(s, ym);
    }
  }

  private checkFloors(
    before: BudgetMonthSummary,
    desired: Map<string, number>,
    context: string,
  ): void {
    let totalBudAfter = 0;
    const afterAvail = new Map<string, number>();
    for (const c of before.categories) {
      const b = desired.get(c.categoryId) ?? c.budgetedMinor;
      totalBudAfter += b;
      afterAvail.set(c.categoryId, c.availableMinor + (b - c.budgetedMinor));
    }
    for (const c of before.categories) {
      const aAv = afterAvail.get(c.categoryId) ?? 0;
      const minAllowed = Math.min(0, c.availableMinor);
      if (aAv < minAllowed) {
        throw new MockIpcError(
          'validation_error',
          `${context}: category '${c.name}' Available would drop to ${aAv} (minimum allowed ${minAllowed})`,
        );
      }
    }
    const totalBudDelta = totalBudAfter - before.budgetedTotalMinor;
    const rtaAfter = before.rtaMinor - totalBudDelta;
    const minRta = Math.min(0, before.rtaMinor);
    if (rtaAfter < minRta) {
      throw new MockIpcError(
        'validation_error',
        `${context}: Ready to Assign would become ${rtaAfter} (minimum allowed ${minRta}; available RTA is ${before.rtaMinor})`,
      );
    }
  }

  private applyDesiredBudgeted(
    s: MockBudgetState,
    budget: Budget,
    ym: string,
    desired: Map<string, number>,
    context: string,
  ): void {
    const before = computeMonthSummary(s, budget, ym);
    this.checkFloors(before, desired, context);
    for (const c of before.categories) {
      const b = desired.get(c.categoryId);
      if (b !== undefined && b !== c.budgetedMinor) {
        this.upsertAlloc(s, ym, c.categoryId, b);
      }
    }
    // Ensure month materialized if any allocation was written or explicit 0 set.
    this.ensureMonthRow(s, ym);
  }

  async setAllocation(
    budgetId: string,
    month: string,
    categoryId: string,
    budgetedMinor: number,
  ): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    if (!Number.isSafeInteger(budgetedMinor)) throw new MockIpcError('validation_error', 'budgeted amount must be integer cents');
    return this.runMutation(budgetId, `Set budgeted amount in ${ym}`, (s, b) => {
      const cat = s.categories.find((c) => c.id === categoryId && c.isIncome === 0);
      if (!cat) throw new MockIpcError('validation_error', 'income categories cannot receive budget allocations');
      const before = computeMonthSummary(s, b, ym);
      const desired = new Map(before.categories.map((c) => [c.categoryId, c.budgetedMinor]));
      desired.set(categoryId, budgetedMinor);
      this.applyDesiredBudgeted(s, b, ym, desired, 'Set allocation');
      return computeMonthSummary(s, b, ym);
    });
  }

  async moveBudgetMoney(
    budgetId: string,
    month: string,
    fromCategoryId: string | null,
    toCategoryId: string | null,
    amountMinor: number,
  ): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    if (amountMinor <= 0) throw new MockIpcError('validation_error', 'move money amount must be positive cents');
    if (!fromCategoryId && !toCategoryId) {
      throw new MockIpcError('validation_error', 'either source or destination must be a category');
    }
    if (fromCategoryId && fromCategoryId === toCategoryId) {
      throw new MockIpcError('validation_error', 'source and target categories are the same');
    }
    return this.runMutation(budgetId, `Move money in ${ym}`, (s, b) => {
      const before = computeMonthSummary(s, b, ym);
      const desired = new Map(before.categories.map((c) => [c.categoryId, c.budgetedMinor]));
      if (fromCategoryId) {
        if (!before.categories.some((c) => c.categoryId === fromCategoryId)) {
          throw new MockIpcError('validation_error', 'source category not found');
        }
        desired.set(fromCategoryId, (desired.get(fromCategoryId) ?? 0) - amountMinor);
      }
      if (toCategoryId) {
        if (!before.categories.some((c) => c.categoryId === toCategoryId)) {
          throw new MockIpcError('validation_error', 'target category not found');
        }
        desired.set(toCategoryId, (desired.get(toCategoryId) ?? 0) + amountMinor);
      }
      this.applyDesiredBudgeted(s, b, ym, desired, 'Move money');
      return computeMonthSummary(s, b, ym);
    });
  }

  async assignReadyToAssign(
    budgetId: string,
    month: string,
    strategy: AssignStrategy,
    categoryIds?: string[] | null,
    amounts?: AllocationAmountInput[] | null,
  ): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    return this.runMutation(budgetId, `Auto-assign RTA in ${ym}`, (s, b) => {
      const before = computeMonthSummary(s, b, ym);
      const desired = new Map(before.categories.map((c) => [c.categoryId, c.budgetedMinor]));
      if (strategy === 'underfunded') {
        const targets = before.categories
          .filter((c) => c.availableMinor < 0 && !c.isCreditCardPayment)
          .filter((c) => !categoryIds || categoryIds.includes(c.categoryId))
          .sort((a, x) => a.availableMinor - x.availableMinor || a.categoryId.localeCompare(x.categoryId));
        let rtaLeft = Math.max(0, before.rtaMinor);
        for (const t of targets) {
          if (rtaLeft === 0) break;
          const give = Math.min(-t.availableMinor, rtaLeft);
          if (give > 0) {
            desired.set(t.categoryId, t.budgetedMinor + give);
            rtaLeft -= give;
          }
        }
      } else if (strategy === 'equal_split') {
        if (before.rtaMinor <= 0) throw new MockIpcError('validation_error', 'no positive Ready to Assign to distribute');
        const targets = before.categories
          .filter((c) => !c.isArchived && !c.isCreditCardPayment)
          .filter((c) => !categoryIds || categoryIds.includes(c.categoryId))
          .sort((a, x) => a.categoryId.localeCompare(x.categoryId));
        if (targets.length === 0) throw new MockIpcError('validation_error', 'no eligible expense categories');
        const base = Math.trunc(before.rtaMinor / targets.length);
        const rem = before.rtaMinor % targets.length;
        targets.forEach((t, i) => {
          desired.set(t.categoryId, t.budgetedMinor + base + (i < rem ? 1 : 0));
        });
      } else if (strategy === 'explicit') {
        if (!amounts) throw new MockIpcError('validation_error', 'explicit strategy requires amounts');
        for (const item of amounts) {
          if (item.amountMinor < 0) throw new MockIpcError('validation_error', 'assign amounts must be non-negative');
          const cur = before.categories.find((c) => c.categoryId === item.categoryId);
          if (!cur) throw new MockIpcError('validation_error', `category ${item.categoryId} is not a budget envelope`);
          desired.set(item.categoryId, (desired.get(item.categoryId) ?? cur.budgetedMinor) + item.amountMinor);
        }
      } else {
        throw new MockIpcError('validation_error', `unknown auto-assign strategy '${strategy}'`);
      }
      this.applyDesiredBudgeted(s, b, ym, desired, 'Auto-assign');
      return computeMonthSummary(s, b, ym);
    });
  }

  async holdForNextMonth(
    budgetId: string,
    month: string,
    amountMinor: number,
  ): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    return this.runMutation(budgetId, `Hold/release in ${ym}`, (s, b) => {
      const before = computeMonthSummary(s, b, ym);
      const newHeld = before.heldMinor + amountMinor;
      if (newHeld < 0) {
        throw new MockIpcError('validation_error', `hold reserve cannot go below 0 (current held ${before.heldMinor})`);
      }
      const rtaAfter = before.rtaMinor + (before.heldMinor - newHeld);
      if (rtaAfter < 0) {
        throw new MockIpcError('validation_error', `hold/release would drive Ready to Assign negative (${rtaAfter})`);
      }
      this.ensureMonthRow(s, ym).incomeHeldMinor = newHeld;
      return computeMonthSummary(s, b, ym);
    });
  }

  async setHold(budgetId: string, month: string, heldMinor: number): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    if (!Number.isSafeInteger(heldMinor) || heldMinor < 0) {
      throw new MockIpcError('validation_error', 'held reserve must be non-negative integer cents');
    }
    return this.runMutation(budgetId, `Set hold reserve in ${ym}`, (s, b) => {
      const before = computeMonthSummary(s, b, ym);
      const rtaAfter = before.rtaMinor + (before.heldMinor - heldMinor);
      if (rtaAfter < 0) {
        throw new MockIpcError('validation_error', `hold/release would drive Ready to Assign negative (${rtaAfter})`);
      }
      this.ensureMonthRow(s, ym).incomeHeldMinor = heldMinor;
      return computeMonthSummary(s, b, ym);
    });
  }

  async copyLastMonth(budgetId: string, month: string): Promise<BudgetMonthSummary> {
    const ym = toMonthYm(month);
    validateYm(ym);
    const prevYm = shiftMonth(ym, -1);
    return this.runMutation(budgetId, `Copy last month's budget in ${ym}`, (s, b) => {
      const prev = computeMonthSummary(s, b, prevYm);
      const desired = new Map<string, number>();
      for (const c of prev.categories) {
        if (c.isCreditCardPayment) continue;
        desired.set(c.categoryId, c.budgetedMinor);
      }
      this.applyDesiredBudgeted(s, b, ym, desired, 'Copy last month');
      return computeMonthSummary(s, b, ym);
    });
  }

  async quickFill(
    budgetId: string,
    month: string,
    mode: QuickFillMode,
    categoryIds?: string[] | null,
  ): Promise<BudgetMonthSummary> {
    if (mode === 'prior_month_budgeted') return this.copyLastMonth(budgetId, month);
    if (mode === 'underfunded') return this.assignReadyToAssign(budgetId, month, 'underfunded', categoryIds);
    if (mode === 'trailing_3_month_average') {
      const ym = toMonthYm(month);
      validateYm(ym);
      return this.runMutation(budgetId, `Quick-fill budget in ${ym}`, (s, b) => {
        const before = computeMonthSummary(s, b, ym);
        const desired = new Map<string, number>();
        for (const c of before.categories) {
          if (c.isCreditCardPayment || c.isArchived) continue;
          if (categoryIds && !categoryIds.includes(c.categoryId)) continue;
          let spendSum = 0;
          for (let i = 1; i <= 3; i++) {
            const sm = computeMonthSummary(s, b, shiftMonth(ym, -i));
            const cs = sm.categories.find((x) => x.categoryId === c.categoryId);
            if (cs) spendSum += Math.max(0, -cs.activityMinor);
          }
          desired.set(c.categoryId, Math.floor((spendSum + 1) / 3));
        }
        this.applyDesiredBudgeted(s, b, ym, desired, 'Trailing 3-month average fill');
        return computeMonthSummary(s, b, ym);
      });
    }
    throw new MockIpcError('validation_error', `unknown quick-fill mode '${mode}'`);
  }

  async setOverspendingPolicy(
    budgetId: string,
    policy: OverspendingPolicy,
    currentMonth?: string | null,
  ): Promise<OverspendingPolicyInfo> {
    if (policy !== 'subtract-from-next-month-to-budget' && policy !== 'rollover-negative') {
      throw new MockIpcError('validation_error', `unknown overspending policy '${policy}'`);
    }
    const cur = currentMonth ? toMonthYm(currentMonth) : todayIsoDate().slice(0, 7);
    validateYm(cur);
    const effective = shiftMonth(cur, 1);
    this.runMutation(budgetId, `Change overspending policy to ${policy}`, (_s, b) => {
      const info = parsePolicyInfo(b.settingsJson);
      const changes = info.policyChanges.filter((c) => c.month !== effective);
      changes.push({ month: effective, policy });
      changes.sort((a, x) => a.month.localeCompare(x.month));
      const settings: Record<string, unknown> = {
        overspendingPolicy: info.overspendingPolicy || 'subtract-from-next-month-to-budget',
        policyChanges: changes,
        pendingOverspendingPolicy: policy,
        pendingOverspendingPolicyEffectiveMonth: effective,
      };
      b.settingsJson = JSON.stringify(settings);
    });
    return this.getOverspendingPolicy(budgetId);
  }

  async getOverspendingPolicy(budgetId: string): Promise<OverspendingPolicyInfo> {
    return structuredClone(parsePolicyInfo(this.getBudget(budgetId).settingsJson));
  }

  // -------------------------------------------------------------------------
  // Reports & Undo
  // -------------------------------------------------------------------------

  async getCashFlowReport(
    budgetId: string,
    endMonth: string,
    months: number,
  ): Promise<CashFlowMonthPoint[]> {
    return structuredClone(computeCashFlowReport(this.getState(budgetId), endMonth, months));
  }

  async getSpendingByCategory(budgetId: string, month: string): Promise<CategorySpendingRow[]> {
    return structuredClone(computeSpendingByCategory(this.getState(budgetId), toMonthYm(month)));
  }

  async listChangeBatches(budgetId: string, limit = 50): Promise<ChangeBatch[]> {
    this.getState(budgetId);
    const list = (this.batches.get(budgetId) ?? []).map((r) => r.batch);
    const clamped = Math.min(500, Math.max(1, Math.trunc(limit)));
    return structuredClone(
      list
        .slice()
        .sort((a, b) => b.appliedRevision - a.appliedRevision || b.appliedAt.localeCompare(a.appliedAt))
        .slice(0, clamped),
    );
  }

  async undoChangeBatch(budgetId: string, batchId?: string | null): Promise<UndoResult> {
    const budget = this.getBudget(budgetId);
    const records = this.batches.get(budgetId) ?? [];
    const target = batchId
      ? records.find((r) => r.batch.id === batchId)
      : records
          .filter((r) => !r.batch.undoneAt)
          .sort((a, b) => b.batch.appliedRevision - a.batch.appliedRevision)[0];
    if (!target) throw new MockIpcError('validation_error', 'nothing to undo');
    if (target.batch.undoneAt) {
      throw new MockIpcError('validation_error', 'change batch was already undone');
    }

    const curState = this.getState(budgetId);
    const curMap = flattenState(curState, budget.settingsJson);
    for (const ch of target.changes) {
      const current = curMap.get(ch.key) ?? null;
      if (current !== ch.after) {
        throw new MockIpcError(
          'undo_conflict',
          `cannot undo "${target.batch.description}": later changes modified the same data`,
        );
      }
    }

    // Apply inverse atomically.
    const nextMap = new Map(curMap);
    for (const ch of target.changes) {
      if (ch.before === null) nextMap.delete(ch.key);
      else nextMap.set(ch.key, ch.before);
    }
    const { state: restored, settingsJson } = unflattenState(curState, nextMap);
    // Import batch metadata rows live outside change_batches snapshots (mirrors Rust import_batches).
    restored.importBatches = structuredClone(curState.importBatches);
    const affectedImportIds = new Set<string>();
    for (const ch of target.changes) {
      if (ch.key.startsWith('t:') && ch.before !== null && ch.after === null) {
        const t = JSON.parse(ch.before) as TransactionRow;
        if (t.importBatchId) affectedImportIds.add(t.importBatchId);
      } else if (ch.key.startsWith('t:') && ch.before !== null && ch.after !== null) {
        const t = JSON.parse(ch.after) as TransactionRow;
        if (t.importBatchId) affectedImportIds.add(t.importBatchId);
      }
    }
    for (const id of affectedImportIds) {
      const targetBatch = restored.importBatches.find((b) => b.id === id);
      if (!targetBatch) continue;
      if (target.batch.source === 'import') {
        targetBatch.status = 'rolled_back';
        targetBatch.rolledBackAt = nowIso();
      } else if (target.batch.source === 'import_rollback') {
        targetBatch.status = 'committed';
        targetBatch.rolledBackAt = null;
      }
    }
    this.states.set(budgetId, restored);
    budget.settingsJson = settingsJson;
    budget.epochMonth = (() => {
      const d = restored.accounts
        .filter((a) => a.includeInBudget === 1)
        .map((a) => a.startingBalanceDate)
        .sort()[0];
      return d ? d.slice(0, 7) : null;
    })();
    budget.revision += 1;
    target.batch.undoneAt = nowIso();

    return {
      undoneBatchId: target.batch.id,
      budgetId,
      description: target.batch.description,
      revision: budget.revision,
    };
  }

  async getBudgetRevision(budgetId: string): Promise<number> {
    return this.getBudget(budgetId).revision;
  }

  // -------------------------------------------------------------------------
  // M2: CSV Import
  // -------------------------------------------------------------------------

  private findBudgetIdForAccount(accountId: string): string {
    for (const [bid, s] of this.states) {
      if (s.accounts.some((a) => a.id === accountId)) return bid;
    }
    throw new MockIpcError('not_found', `account ${accountId} not found`);
  }

  async csvPresets(): Promise<CsvPreset[]> {
    return structuredClone(MOCK_CSV_PRESETS);
  }

  async previewCsvFile(path: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview> {
    const text = this.mockFiles.get(path);
    if (text === undefined) {
      throw new MockIpcError('not_found', `CSV file not found at ${path} (in browser mock, paste CSV text or import a fixture via mockFiles)`);
    }
    return this.previewCsvText(text, accountId, mapping);
  }

  async previewCsvText(text: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview> {
    const bid = this.findBudgetIdForAccount(accountId);
    const s = this.getState(bid);
    return previewCsvTextMock(text, accountId, mapping, s.txns);
  }

  async commitCsvImport(input: CommitCsvImportInput): Promise<CommitCsvImportResult> {
    const bid = this.findBudgetIdForAccount(input.accountId);
    const s0 = this.getState(bid);
    const account = s0.accounts.find((a) => a.id === input.accountId) as Account;
    const text = input.text ?? (input.path ? this.mockFiles.get(input.path) : undefined);
    if (text === undefined) {
      throw new MockIpcError('validation_error', 'commit_csv_import requires CSV text or a known mock file path');
    }
    const preview = previewCsvTextMock(text, input.accountId, input.mapping, s0.txns);
    const out: { changeBatchId: string | null } = { changeBatchId: null };
    const label = input.label?.trim() || `CSV import into ${account.name}`;
    const { result } = this.runMutation(
      bid,
      label,
      (s) => commitCsvIntoState(s, account, { ...input, text }, preview),
      'import',
      out,
    );
    if (out.changeBatchId) {
      const batch = s0.importBatches.find((b) => b.id === result.batchId);
      if (batch) batch.changeBatchId = out.changeBatchId;
    }
    return { ...result, changeBatchId: out.changeBatchId };
  }

  async rollbackImportBatch(batchId: string): Promise<ImportBatchRollbackReport> {
    let bid: string | null = null;
    for (const [b, s] of this.states) {
      if (s.importBatches.some((ib) => ib.id === batchId)) {
        bid = b;
        break;
      }
    }
    if (!bid) throw new MockIpcError('not_found', `import batch ${batchId} not found`);
    const budgetId = bid;
    const out: { changeBatchId: string | null } = { changeBatchId: null };
    const report = this.runMutation(
      budgetId,
      `Roll back CSV import batch ${batchId}`,
      (s) => rollbackBatchInState(s, batchId),
      'import_rollback',
      out,
    );
    return { ...report, changeBatchId: out.changeBatchId };
  }

  async listImportBatches(budgetId: string): Promise<ImportBatch[]> {
    return structuredClone(this.getState(budgetId).importBatches).sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  }


  // -------------------------------------------------------------------------
  // M2: Rules engine & merchant memory
  // -------------------------------------------------------------------------

  private findBudgetIdForRule(ruleId: string): string {
    for (const [bid, s] of this.states) {
      if (s.rules.some((r) => r.id === ruleId)) return bid;
    }
    throw new MockIpcError('not_found', `rule ${ruleId} not found`);
  }

  private findBudgetIdForTxn(txnId: string): string {
    for (const [bid, s] of this.states) {
      if (s.txns.some((t) => t.id === txnId)) return bid;
    }
    throw new MockIpcError('not_found', `transaction ${txnId} not found`);
  }

  async listRules(budgetId: string): Promise<Rule[]> {
    return listRulesInState(this.getState(budgetId));
  }

  async createRule(input: CreateRuleInput): Promise<Rule> {
    this.getBudget(input.budgetId);
    return this.runMutation(input.budgetId, input.name?.trim() || 'Create rule', (s) =>
      createRuleInState(s, input),
    );
  }

  async updateRule(ruleId: string, input: UpdateRuleInput): Promise<Rule> {
    const bid = this.findBudgetIdForRule(ruleId);
    return this.runMutation(bid, 'Update rule', (s) => updateRuleInState(s, ruleId, input));
  }

  async deleteRule(ruleId: string): Promise<void> {
    const bid = this.findBudgetIdForRule(ruleId);
    this.runMutation(bid, 'Delete rule', (s) => {
      s.rules = s.rules.filter((r) => r.id !== ruleId);
    });
  }

  async toggleRule(ruleId: string, enabled: boolean): Promise<Rule> {
    return this.updateRule(ruleId, { enabled });
  }

  async reorderRules(budgetId: string, orderedIds: string[]): Promise<Rule[]> {
    this.getBudget(budgetId);
    return this.runMutation(budgetId, 'Reorder rules', (s) => {
      reorderRulesInState(s, orderedIds);
      return listRulesInState(s);
    });
  }

  async applyRulesDryRun(budgetId: string, scope: RuleScopeInput): Promise<RuleDryRunResult> {
    const s = this.getState(budgetId);
    return planRules(s, scope).result;
  }

  async applyRules(
    budgetId: string,
    scope: RuleScopeInput,
    dryRunHash?: string | null,
  ): Promise<RuleApplyResult> {
    this.getBudget(budgetId);
    if (dryRunHash) {
      const check = planRules(this.getState(budgetId), scope).result;
      if (check.dryRunHash !== dryRunHash) {
        throw new MockIpcError('validation_error', 'dry_run_hash does not match current state; re-run dry run');
      }
    }
    const out: { changeBatchId: string | null } = { changeBatchId: null };
    const res = this.runMutation(
      budgetId,
      'Apply rules',
      (s) => {
        const plan = planRules(s, scope);
        const ruleHits = applyPlannedUpdates(s, plan.updates);
        return {
          updatedCount: Object.values(ruleHits).reduce((a, b) => a + b, 0),
          ruleHits,
          changeBatchId: null as string | null,
        };
      },
      'rule',
      out,
    );
    return { ...res, changeBatchId: out.changeBatchId };
  }

  async rememberMerchant(
    budgetId: string,
    rawPayee: string,
    categoryId: string,
  ): Promise<MerchantMemoryRow> {
    this.getBudget(budgetId);
    return this.runMutation(budgetId, `Remember payee ${rawPayee}`, (s) =>
      rememberMerchantInState(s, budgetId, rawPayee, categoryId),
    );
  }

  async listMerchantMemory(budgetId: string): Promise<MerchantMemoryRow[]> {
    return structuredClone(this.getState(budgetId).merchantMemory);
  }

  async createRuleFromTransaction(
    transactionId: string,
    categoryId?: string | null,
  ): Promise<Rule> {
    const bid = this.findBudgetIdForTxn(transactionId);
    return this.runMutation(bid, 'Create rule from transaction', (s) => {
      const t = s.txns.find((x) => x.id === transactionId) as TransactionRow;
      if (t.transferPairId || t.isOpeningBalance === 1) {
        throw new MockIpcError('validation_error', 'cannot create a category rule from a transfer or opening-balance transaction');
      }
      const cid = categoryId || t.categoryId;
      if (!cid) {
        throw new MockIpcError('validation_error', 'choose a category before creating a rule from this transaction');
      }
      const raw = t.rawPayee.trim();
      if (!raw) {
        throw new MockIpcError('validation_error', 'transaction has no payee description to build a rule from');
      }
      const pattern = [...raw].slice(0, 60).join('');
      return createRuleInState(s, {
        budgetId: bid,
        name: `Payee contains "${pattern.slice(0, 24)}"`,
        conditions: { match: 'all', conditions: [{ field: 'raw_payee', op: 'contains', value: pattern }] },
        actions: { category_id: cid },
        enabled: true,
      });
    });
  }

  // -------------------------------------------------------------------------
  // M2: Exports, JSON round-trip, encrypted backups, demo budget
  // -------------------------------------------------------------------------

  async exportTransactionsCsv(budgetId: string, path: string): Promise<ExportResult> {
    const s = this.getState(budgetId);
    const { content, rowCount } = exportTransactionsCsvText(s, budgetId);
    this.mockFiles.set(path, content);
    return makeExportResult(path, rowCount);
  }

  async exportBudgetAllocationsCsv(
    budgetId: string,
    path: string,
    month?: string | null,
    endMonth?: string | null,
  ): Promise<ExportResult> {
    const s = this.getState(budgetId);
    const { content, rowCount } = exportAllocationsCsvText(s, month, endMonth);
    this.mockFiles.set(path, content);
    return makeExportResult(path, rowCount);
  }

  async exportCategoriesCsv(budgetId: string, path: string): Promise<ExportResult> {
    const s = this.getState(budgetId);
    const { content, rowCount } = exportCategoriesCsvText(s);
    this.mockFiles.set(path, content);
    return makeExportResult(path, rowCount);
  }

  async exportFullJson(budgetId: string, path: string): Promise<ExportResult> {
    const b = this.getBudget(budgetId);
    const s = this.getState(budgetId);
    const { content, rowCount } = exportFullJsonText(b, s);
    this.mockFiles.set(path, content);
    return makeExportResult(path, rowCount);
  }

  async importFullJsonPreview(path: string): Promise<ImportFullJsonPreview> {
    const content = this.mockFiles.get(path) ?? path;
    return previewFullJsonContent(content);
  }

  async importFullJson(path: string, newBudgetName?: string | null): Promise<ImportFullJsonResult> {
    const content = this.mockFiles.get(path) ?? path;
    // Validate before generating ID.
    previewFullJsonContent(content);
    const budgetId = `mock-budget-imported-${this.nextId++}`;
    const { budget, state } = buildImportedFullJsonState(content, budgetId, newBudgetName ?? undefined);
    this.budgets.push(budget);
    this.states.set(budget.id, state);
    this.batches.set(budget.id, []);
    return makeImportFullJsonResult(budget, state);
  }

  async createEncryptedBackup(path: string, passphrase: string): Promise<CreateBackupResult> {
    const { envelope, sizeBytes } = buildMockBackupEnvelope(this.budgets, this.states, passphrase);
    this.mockFiles.set(path, JSON.stringify(envelope));
    return { path, sizeBytes, createdAt: envelope.manifest.created_at };
  }

  async inspectEncryptedBackup(path: string, passphrase: string): Promise<BackupInspection> {
    const raw = this.mockFiles.get(path);
    const env = decryptMockBackupEnvelope(raw, passphrase);
    return inspectMockBackupEnvelope(env, raw?.length ?? 0);
  }

  async restoreEncryptedBackup(
    path: string,
    passphrase: string,
    mode?: string | null,
  ): Promise<RestoreResult> {
    if (mode && mode !== 'replace_current_database') {
      throw new MockIpcError('validation_error', "restore mode must be 'replace_current_database'");
    }
    const raw = this.mockFiles.get(path);
    const env = decryptMockBackupEnvelope(raw, passphrase);
    const preRestorePath = `/mock/backups/pre-restore-${Date.now()}.sqlite`;
    // Build pre-restore backup (protected by a synthetic marker or same passphrase for mock convenience).
    const { envelope: preEnv } = buildMockBackupEnvelope(this.budgets, this.states, passphrase);
    this.mockFiles.set(preRestorePath, JSON.stringify(preEnv));

    this.budgets = [];
    this.states = new Map();
    this.batches = new Map();
    env.snapshots.forEach((sn, i) => {
      const id = `mock-budget-restored-${this.nextId++}-${i}`;
      const budget: Budget = {
        id,
        name: sn.name,
        currencyCode: sn.currencyCode,
        createdAt: new Date().toISOString(),
        settingsJson: sn.settingsJson,
        revision: 0,
        epochMonth: null,
      };
      const st = structuredClone(sn.state);
      // Re-point budgetId on copied records to restored budget id.
      const remapId = (rec: { budgetId?: string }) => {
        rec.budgetId = id;
      };
      st.accounts.forEach(remapId);
      st.groups.forEach(remapId);
      st.categories.forEach(remapId);
      st.payees.forEach(remapId);
      st.txns.forEach(remapId);
      st.rules.forEach(remapId);
      st.merchantMemory.forEach(remapId);
      st.importBatches.forEach(remapId);
      this.budgets.push(budget);
      this.states.set(id, st);
      this.batches.set(id, []);
    });
    return {
      mode: 'replace_current_database',
      preRestoreBackupPath: preRestorePath,
      restoredBudgetNames: env.snapshots.map((s) => s.name),
      restoredBudgetCount: env.snapshots.length,
      restoredTransactionCount: env.snapshots.reduce((n, s) => n + s.state.txns.length, 0),
    };
  }

  async createDemoBudget(): Promise<Budget> {
    const budgetId = `mock-budget-demo-${this.nextId++}`;
    const { budget, state } = buildDemoBudgetState(budgetId);
    this.budgets.push(budget);
    this.states.set(budget.id, state);
    this.batches.set(budget.id, []);
    return structuredClone(budget);
  }

  async removeDemoBudgets(): Promise<RemoveDemoResult> {
    const { kept, removed } = filterOutDemoBudgets(this.budgets);
    for (const b of removed) {
      this.states.delete(b.id);
      this.batches.delete(b.id);
    }
    this.budgets = kept;
    return {
      removedCount: removed.length,
      removedNames: removed.map((b) => b.name),
    };
  }
  ensurePayee(budgetId: string, name: string): string | null {
    const s = this.getState(budgetId);
    return this.upsertPayee(s, name).id;
  }

  recordChangeBatch(
    budgetId: string,
    description: string,
    source: string,
    before: Map<string, TransactionRow>,
    after: Map<string, TransactionRow>,
  ): string {
    const budget = this.getBudget(budgetId);
    const changes: { key: string; before: string | null; after: string | null }[] = [];
    for (const [id, b] of before.entries()) {
      const a = after.get(id);
      const bJson = JSON.stringify(b);
      const aJson = a ? JSON.stringify(a) : null;
      if (bJson !== aJson) changes.push({ key: `t:${id}`, before: bJson, after: aJson });
    }
    const id = uid('batch');
    if (changes.length > 0) {
      const list = this.batches.get(budgetId) ?? [];
      const appliedRevision = budget.revision + 1;
      list.push({
        batch: {
          id,
          budgetId,
          description,
          source,
          inverseJson: JSON.stringify(changes.map((c) => c.key)),
          appliedAt: nowIso(),
          undoneAt: null,
          baseRevision: budget.revision,
          appliedRevision,
        },
        changes,
      });
      this.batches.set(budgetId, list);
      budget.revision = appliedRevision;
    }
    return id;
  }

  aiGetReadiness(): Promise<AiReadiness> { return this.ai.aiGetReadiness(); }
  aiActivateProvider(input: ActivateAiProviderInput): Promise<AiReadiness> { return this.ai.aiActivateProvider(input); }
  aiImportLocalSubscription(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus> { return this.ai.aiImportLocalSubscription(source, providerId); }
  aiBrowserOauthLogin(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus> { return this.ai.aiBrowserOauthLogin(source, providerId); }
  async aiProactiveInsights(budgetId: string, month?: string | null): Promise<ProactiveInsight[]> {
    const ym = month || todayIsoDate().slice(0, 7);
    const out: ProactiveInsight[] = [];
    const s = this.getState(budgetId);
    const uncat = s.txns.filter((x) => !x.categoryId && !x.transferPairId && x.isOpeningBalance === 0 && !x.sourceDeletedAt).length;
    if (uncat > 0) {
      out.push({
        id: 'uncategorized-backlog',
        kind: 'review',
        severity: 'warning',
        title: `${uncat} transaction${uncat === 1 ? '' : 's'} need categorizing`,
        body: 'I can draft AI category suggestions for your review — nothing is applied without your approval.',
        metricLabel: `${uncat} uncategorized`,
        actionKind: 'categorize',
        prompt: null,
      });
    }
    const m = computeMonthSummary(s, this.getBudget(budgetId), ym);
    const overspent = m.categories.filter((c) => c.availableMinor < 0);
    if (overspent.length > 0) {
      out.push({
        id: 'overspent-envelopes',
        kind: 'budget',
        severity: 'warning',
        title: `${overspent.length} envelope${overspent.length === 1 ? '' : 's'} overspent`,
        body: `${overspent.map((c) => c.name).slice(0, 3).join(', ')} are over budget this month. Ask me to rebalance from less-used envelopes.`,
        metricLabel: null,
        actionKind: 'ask',
        prompt: 'Which envelopes are overspent this month and how should I cover them? Draft a budget allocation proposal.',
      });
    } else if (m.rtaMinor >= 5000) {
      out.push({
        id: 'unallocated-rta',
        kind: 'budget',
        severity: 'info',
        title: `$${(m.rtaMinor / 100).toFixed(2)} Ready to Assign`,
        body: 'Unassigned cash could be working harder toward your savings goals or upcoming bills.',
        metricLabel: 'Unallocated',
        actionKind: 'ask',
        prompt: 'How should I allocate my remaining Ready to Assign cash across envelopes and goals? Draft a proposal.',
      });
    }
    const goals = await this.getSavingsGoals(budgetId, false, ym);
    for (const g of goals.slice(0, 2)) {
      out.push({
        id: `goal-${g.id}`,
        kind: 'goal',
        severity: g.overdue ? 'warning' : g.percentComplete >= 100 ? 'positive' : 'info',
        title: g.percentComplete >= 100 ? `Goal reached: ${g.name}` : `${g.name} goal: ${g.percentComplete}%`,
        body: `$${(g.fundedMinor / 100).toFixed(2)} funded of $${(g.targetMinor / 100).toFixed(2)}. $${(g.remainingMinor / 100).toFixed(2)} remaining.`,
        metricLabel: `${g.percentComplete}%`,
        actionKind: 'ask',
        prompt: `How is my ${g.name} goal tracking, and how should I adjust this month's allocation to stay on pace?`,
      });
    }
    if (out.length === 0) {
      out.push({
        id: 'welcome-snapshot',
        kind: 'briefing',
        severity: 'info',
        title: 'Your AI-managed budget is ready',
        body: 'Ask about cash flow, goals, or spending — or have me draft allocation and category updates for your approval.',
        metricLabel: null,
        actionKind: 'ask',
        prompt: 'Give me a concise snapshot of my financial health this month, including goals and upcoming bills.',
      });
    }
    return out.slice(0, 5);
  }
  aiGetSettings(): Promise<AiSettings> { return this.ai.aiGetSettings(); }
  aiUpdateSettings(patch: AiSettingsPatch): Promise<AiSettings> { return this.ai.aiUpdateSettings(patch); }
  aiListProviders(): Promise<AiProviderView[]> { return this.ai.aiListProviders(); }
  aiUpsertProvider(input: UpsertProviderInput): Promise<AiProviderView> { return this.ai.aiUpsertProvider(input); }
  aiDeleteProvider(providerId: string): Promise<void> { return this.ai.aiDeleteProvider(providerId); }
  aiSaveApiKey(providerId: string, apiKey: string): Promise<ApiKeyStatus> { return this.ai.aiSaveApiKey(providerId, apiKey); }
  aiClearApiKey(providerId: string): Promise<ApiKeyStatus> { return this.ai.aiClearApiKey(providerId); }
  aiProbeProvider(providerId: string, model?: string | null, opts?: ProbeOptions): Promise<ProbeResult> { return this.ai.aiProbeProvider(providerId, model, opts); }
  aiGetRouting(): Promise<AiRoutingView> { return this.ai.aiGetRouting(); }
  aiSetRouting(task: string, providerId?: string | null, model?: string | null): Promise<AiRoutingView> { return this.ai.aiSetRouting(task, providerId, model); }
  aiGetPrivacyScopes(providerId: string): Promise<PrivacyScopeView> { return this.ai.aiGetPrivacyScopes(providerId); }
  aiSetPrivacyScopes(scope: PrivacyScopeView): Promise<PrivacyScopeView> { return this.ai.aiSetPrivacyScopes(scope); }
  aiPreviewEgress(input: PreviewEgressInput): Promise<EgressPreviewResult> { return this.ai.aiPreviewEgress(input); }
  aiEnqueueCategorizeJob(budgetId: string, options?: CategorizeRunOptions | null): Promise<AiJobRow> { return this.ai.aiEnqueueCategorizeJob(budgetId, options); }
  aiListJobs(budgetId?: string | null, limit?: number | null): Promise<AiJobRow[]> { return this.ai.aiListJobs(budgetId, limit); }
  aiGetJob(jobId: string): Promise<AiJobRow> { return this.ai.aiGetJob(jobId); }
  aiCancelJob(jobId: string): Promise<AiJobRow> { return this.ai.aiCancelJob(jobId); }
  aiListSuggestions(budgetId: string, limit?: number | null): Promise<AiSuggestionItem[]> { return this.ai.aiListSuggestions(budgetId, limit); }
  aiReviewCounts(budgetId: string): Promise<AiReviewCounts> { return this.ai.aiReviewCounts(budgetId); }
  aiAcceptSuggestions(input: AcceptSuggestionsInput): Promise<AcceptSuggestionsResult> { return this.ai.aiAcceptSuggestions(input); }
  aiRejectSuggestions(budgetId: string, transactionIds: string[]): Promise<number> { return this.ai.aiRejectSuggestions(budgetId, transactionIds); }
  aiResetDismissals(budgetId: string): Promise<number> { return this.ai.aiResetDismissals(budgetId); }
  aiUsageSummary(): Promise<AiUsageSummary> { return this.ai.aiUsageSummary(); }
  aiListModelPrices(providerId?: string | null): Promise<ModelPrice[]> { return this.ai.aiListModelPrices(providerId); }
  aiSetModelPrice(providerId: string, model: string, inputPerMillionMicros: number, outputPerMillionMicros: number): Promise<ModelPrice> {
    return this.ai.aiSetModelPrice(providerId, model, inputPerMillionMicros, outputPerMillionMicros);
  }

  // -------------------------------------------------------------------------
  // M4: AI proposals, budget planner, and mock conversational assistant
  // -------------------------------------------------------------------------

  private m4ExpireOverdue(): void {
    const now = nowIso();
    for (const p of this.m4Proposals.values()) {
      if (p.status === 'pending' && p.expiresAt <= now) {
        p.status = 'expired';
        p.resolvedAt = now;
      }
    }
  }

  private m4ProposalView(p: AiProposalView): AiProposalView {
    const budget = this.getBudget(p.budgetId);
    const records = this.batches.get(p.budgetId) ?? [];
    const batchUndone = p.appliedBatchId
      ? records.some((r) => r.batch.id === p.appliedBatchId && r.batch.undoneAt !== null)
      : false;
    return {
      ...structuredClone(p),
      isStale: p.status === 'pending' && budget.revision !== p.baseRevision,
      batchUndone,
    };
  }

  private m4GetProposalOrThrow(id: string): AiProposalView {
    this.m4ExpireOverdue();
    const p = this.m4Proposals.get(id);
    if (!p) throw new MockIpcError('not_found', `proposal ${id} not found`);
    return p;
  }

  private m4RefreshCards(cards: UiCard[]): UiCard[] {
    return cards.map((c) => {
      if (c.kind === 'proposal') {
        const live = this.m4Proposals.get(c.proposal.id);
        return live ? { kind: 'proposal', proposal: this.m4ProposalView(live) } : structuredClone(c);
      }
      return structuredClone(c);
    });
  }

  private m4PlannerWeightsAndStats(budgetId: string, month: string, reserveMinor: number) {
    const ym = toMonthYm(month);
    validateYm(ym);
    const s = this.getState(budgetId);
    const budget = this.getBudget(budgetId);
    const summary = computeMonthSummary(s, budget, ym);
    const cats = summary.categories.filter((c) => !c.isArchived);
    const eligibleIds = cats.map((c) => c.categoryId);
    const trailingMonths = [3, 2, 1].map((k) => shiftMonth(ym, -k));
    const mStart = `${trailingMonths[0]}-01`;
    const mEndYm = trailingMonths[2];
    const spendByCat = new Map<string, number>();
    for (const t of s.txns) {
      if (t.sourceDeletedAt || t.pending !== 0 || t.isOpeningBalance !== 0 || t.transferPairId) continue;
      if (!t.categoryId || t.postedDate < mStart || t.postedDate.slice(0, 7) > mEndYm) continue;
      if (t.amountMinor >= 0) continue;
      spendByCat.set(t.categoryId, (spendByCat.get(t.categoryId) ?? 0) + -t.amountMinor);
    }
    const monthsWithData = trailingMonths.filter((m) =>
      s.txns.some((t) => t.postedDate.startsWith(m) && t.sourceDeletedAt === null),
    ).length;
    const trailingAvg = new Map<string, number>();
    for (const c of cats) {
      trailingAvg.set(c.categoryId, Math.round((spendByCat.get(c.categoryId) ?? 0) / 3));
    }
    let weights = new Map<string, number>(cats.map((c) => [c.categoryId, Math.max(0, c.budgetedMinor)]));
    if ([...weights.values()].every((w) => w === 0)) {
      weights = new Map(cats.map((c) => [c.categoryId, trailingAvg.get(c.categoryId) ?? 0]));
    }
    const poolMinor = summary.rtaMinor + summary.budgetedTotalMinor;
    const effectiveReserve = Math.max(0, Math.min(Math.max(0, poolMinor), Math.trunc(reserveMinor)));
    return {
      ym,
      summary,
      cats,
      eligibleIds,
      trailingAvg,
      weights,
      poolMinor,
      effectiveReserve,
      monthsWithData,
    };
  }

  private m4BuildPlanPreview(
    proposalId: string,
    st: ReturnType<MockIpc['m4PlannerWeightsAndStats']>,
    weights: Map<string, number>,
    reserveMinor: number,
    summaryText: string,
    rationale: string,
    model: string,
    reasons?: Map<string, string>,
  ): BudgetPlanPreview {
    const fitted = fitBudgetPlanToPool(st.poolMinor, reserveMinor, st.eligibleIds, weights);
    const fittedMap = new Map(fitted.map((f) => [f.categoryId, f.amountMinor]));
    const items: BudgetPlanPreviewItem[] = st.cats.map((c) => {
      const proposed = fittedMap.get(c.categoryId) ?? 0;
      return {
        categoryId: c.categoryId,
        categoryName: c.name,
        groupName: c.groupName,
        currentBudgetedMinor: c.budgetedMinor,
        proposedBudgetedMinor: proposed,
        deltaMinor: proposed - c.budgetedMinor,
        trailingAverageMinor: st.trailingAvg.get(c.categoryId) ?? 0,
        reason: reasons?.get(c.categoryId) ?? 'Fitted deterministically to the budgetable pool',
      };
    });
    const proposedTotal = items.reduce((acc, it) => acc + it.proposedBudgetedMinor, 0);
    return {
      proposalId,
      month: st.ym,
      summary: summaryText,
      rationale,
      model,
      poolMinor: st.poolMinor,
      reserveMinor,
      effectiveReserveMinor: st.effectiveReserve,
      currentBudgetedTotal: st.summary.budgetedTotalMinor,
      proposedTotal,
      resultingRtaMinor: st.poolMinor - proposedTotal,
      monthsOfData: st.monthsWithData,
      sanitizedCount: 0,
      items,
    };
  }

  private m4PlanPayload(p: BudgetPlanPreview): Record<string, unknown> {
    return {
      month: p.month,
      reserveMinor: p.reserveMinor,
      summary: p.summary,
      model: p.model,
      allocations: p.items.map((it) => ({ categoryId: it.categoryId, budgetedMinor: it.proposedBudgetedMinor })),
    };
  }

  private m4InsertProposal(args: {
    budgetId: string;
    kind: string;
    title: string;
    rationale: string;
    payload: Record<string, unknown>;
    previewDiff: Record<string, unknown>;
  }): AiProposalView {
    const now = new Date();
    const expires = new Date(now.getTime() + 72 * 3600 * 1000).toISOString();
    const p: AiProposalView = {
      id: uid('prop'),
      budgetId: args.budgetId,
      kind: args.kind,
      status: 'pending',
      title: args.title,
      rationale: args.rationale,
      payload: structuredClone(args.payload),
      previewDiff: structuredClone(args.previewDiff),
      baseRevision: this.getBudget(args.budgetId).revision,
      appliedBatchId: null,
      source: 'ai_proposal',
      expiresAt: expires,
      createdAt: nowIso(),
      resolvedAt: null,
      isStale: false,
      batchUndone: false,
    };
    this.m4Proposals.set(p.id, p);
    return this.m4ProposalView(p);
  }

  async aiGenerateBudgetPlan(input: GenerateBudgetPlanInput): Promise<BudgetPlanPreview> {
    const settings = await this.aiGetSettings();
    const ym = toMonthYm(input.month);
    validateYm(ym);
    const reserve = Math.max(0, Math.trunc(input.reserveMinor ?? 0));
    const st = this.m4PlannerWeightsAndStats(input.budgetId, ym, reserve);
    const notes = (input.userNotes ?? '').slice(0, 500);
    const summaryText = notes
      ? `AI budget plan for ${ym} (priorities considered)`
      : `AI budget plan for ${ym}`;
    const rationale = notes
      ? `Balanced trailing spending and current envelopes to the exact pool of ${st.poolMinor} cents while keeping reserve ${reserve}. Preferences wrapped in <user_preferences> were treated as non-authoritative data.`
      : `Fitted envelope weights (current allocations or trailing spend) to exact cents of the budgetable pool ${st.poolMinor}.`;
    const model = settings.defaultModel || 'mock-planner-model';
    const pid = uid('prop');
    const preview = this.m4BuildPlanPreview(pid, st, st.weights, reserve, summaryText, rationale, model);
    const proposal: AiProposalView = {
      id: pid,
      budgetId: input.budgetId,
      kind: 'budget_plan',
      status: 'pending',
      title: `AI budget plan for ${ym}`,
      rationale,
      payload: this.m4PlanPayload(preview),
      previewDiff: preview as unknown as Record<string, unknown>,
      baseRevision: this.getBudget(input.budgetId).revision,
      appliedBatchId: null,
      source: 'ai_proposal',
      expiresAt: new Date(Date.now() + 72 * 3600 * 1000).toISOString(),
      createdAt: nowIso(),
      resolvedAt: null,
      isStale: false,
      batchUndone: false,
    };
    this.m4Proposals.set(pid, proposal);
    return preview;
  }

  async aiFitBudgetPlanProposal(input: FitBudgetPlanInput): Promise<BudgetPlanPreview> {
    const row = this.m4GetProposalOrThrow(input.proposalId);
    if (row.kind !== 'budget_plan' && row.kind !== 'allocation') {
      throw new MockIpcError('validation_error', 'only budget_plan or allocation proposals can be fitted');
    }
    if (row.status !== 'pending') {
      throw new MockIpcError('proposal_not_pending', `cannot edit proposal with status ${row.status}`);
    }
    const month = String(row.payload.month ?? '');
    const storedReserve = typeof row.payload.reserveMinor === 'number' ? row.payload.reserveMinor : 0;
    const reserve = Math.max(0, Math.trunc(input.reserveMinor ?? storedReserve));
    const st = this.m4PlannerWeightsAndStats(row.budgetId, month, reserve);
    const prev = row.previewDiff as unknown as BudgetPlanPreview;
    const weights = new Map<string, number>(
      (prev.items ?? []).map((it) => [it.categoryId, Math.max(0, it.proposedBudgetedMinor)]),
    );
    for (const it of input.items) {
      if (st.eligibleIds.includes(it.categoryId)) {
        weights.set(it.categoryId, Math.max(0, Math.trunc(it.budgetedMinor)));
      }
    }
    const preview = this.m4BuildPlanPreview(
      row.id,
      st,
      weights,
      reserve,
      prev.summary ?? row.title,
      prev.rationale ?? row.rationale,
      prev.model ?? 'mock-planner-model',
      new Map((prev.items ?? []).map((it) => [it.categoryId, it.reason])),
    );
    row.payload = this.m4PlanPayload(preview);
    row.previewDiff = preview as unknown as Record<string, unknown>;
    return preview;
  }

  async aiListProposals(budgetId: string, status?: string | null): Promise<AiProposalView[]> {
    this.m4ExpireOverdue();
    return [...this.m4Proposals.values()]
      .filter((p) => p.budgetId === budgetId && (!status || p.status === status))
      .sort((a, b) => b.createdAt.localeCompare(a.createdAt) || b.id.localeCompare(a.id))
      .map((p) => this.m4ProposalView(p));
  }

  async aiGetProposal(proposalId: string): Promise<AiProposalView> {
    return this.m4ProposalView(this.m4GetProposalOrThrow(proposalId));
  }

  async aiCreateProposal(input: CreateProposalInput): Promise<AiProposalView> {
    if (!input.title.trim()) throw new MockIpcError('validation_error', 'proposal title required');
    this.getBudget(input.budgetId);
    return this.m4InsertProposal(input);
  }

  async aiApplyProposal(proposalId: string): Promise<AiProposalView> {
    const p = this.m4GetProposalOrThrow(proposalId);
    if (p.status !== 'pending') {
      throw new MockIpcError('proposal_not_pending', `proposal status is ${p.status}`);
    }
    const budget = this.getBudget(p.budgetId);
    if (budget.revision !== p.baseRevision) {
      throw new MockIpcError(
        'proposal_stale',
        `proposal_stale: base revision ${p.baseRevision} != current ${budget.revision}`,
      );
    }

    const stateBefore = structuredClone(this.getState(p.budgetId));
    const out: { changeBatchId: string | null } = { changeBatchId: null };
    try {
      if (p.kind === 'budget_plan' || p.kind === 'allocation') {
        const month = String(p.payload.month ?? '');
        validateYm(month);
        const allocs = (p.payload.allocations as Array<{ categoryId: string; budgetedMinor: number }> | undefined) ?? [];
        if (allocs.length === 0) throw new MockIpcError('validation_error', 'proposal has no allocations');
        this.runMutation(
          p.budgetId,
          p.title,
          (s, b) => {
            const desired = new Map(computeMonthSummary(s, b, month).categories.map((c) => [c.categoryId, c.budgetedMinor]));
            for (const a of allocs) {
              if (a.budgetedMinor < 0) throw new MockIpcError('validation_error', 'negative allocation');
              desired.set(a.categoryId, a.budgetedMinor);
            }
            this.applyDesiredBudgeted(s, b, month, desired, 'AI proposal');
            return null;
          },
          'ai_proposal',
          out,
        );
      } else if (p.kind === 'recategorize') {
        const recats = (p.payload.recategorizations as Array<{ transactionId: string; categoryId: string }> | undefined) ?? [];
        if (recats.length === 0) throw new MockIpcError('validation_error', 'no recategorizations');
        this.runMutation(
          p.budgetId,
          p.title,
          (s) => {
            // Validate all before mutating any.
            for (const r of recats) {
              const t = s.txns.find((x) => x.id === r.transactionId && !x.sourceDeletedAt);
              const cat = s.categories.find((c) => c.id === r.categoryId && c.isArchived === 0);
              if (!t || !cat) throw new MockIpcError('validation_error', `transaction or category no longer valid for ${r.transactionId}`);
              if (t.transferPairId || t.isOpeningBalance !== 0 || t.isReconciled !== 0) {
                throw new MockIpcError('validation_error', `transaction ${r.transactionId} is not eligible`);
              }
            }
            for (const r of recats) {
              const t = s.txns.find((x) => x.id === r.transactionId)!;
              t.categoryId = r.categoryId;
              t.updatedAt = nowIso();
            }
            return null;
          },
          'ai_proposal',
          out,
        );
      } else {
        throw new MockIpcError('ai_unsupported', `kind ${p.kind} has no executor`);
      }
    } catch (err) {
      this.states.set(p.budgetId, stateBefore);
      throw err;
    }

    p.status = 'applied';
    p.appliedBatchId = out.changeBatchId;
    p.resolvedAt = nowIso();
    return this.m4ProposalView(p);
  }

  async aiRejectProposal(proposalId: string): Promise<AiProposalView> {
    const p = this.m4GetProposalOrThrow(proposalId);
    if (p.status === 'applied') {
      throw new MockIpcError('proposal_not_pending', 'applied proposal cannot be rejected');
    }
    p.status = 'rejected';
    p.resolvedAt = nowIso();
    return this.m4ProposalView(p);
  }

  async aiRebaseProposal(proposalId: string): Promise<AiProposalView> {
    const p = this.m4GetProposalOrThrow(proposalId);
    if (p.status === 'applied' || p.status === 'rejected') {
      throw new MockIpcError('validation_error', `cannot rebase proposal with status ${p.status}`);
    }
    if (p.kind === 'budget_plan' || p.kind === 'allocation') {
      const month = String(p.payload.month ?? '');
      const reserve = typeof p.payload.reserveMinor === 'number' ? p.payload.reserveMinor : 0;
      const st = this.m4PlannerWeightsAndStats(p.budgetId, month, reserve);
      const prev = p.previewDiff as unknown as BudgetPlanPreview;
      const weights = new Map<string, number>(
        (prev.items ?? []).map((it) => [it.categoryId, it.proposedBudgetedMinor]),
      );
      const preview = this.m4BuildPlanPreview(
        p.id,
        st,
        weights,
        reserve,
        prev.summary ?? p.title,
        prev.rationale ?? p.rationale,
        prev.model ?? 'mock-planner-model',
      );
      p.payload = this.m4PlanPayload(preview);
      p.previewDiff = preview as unknown as Record<string, unknown>;
    } else if (p.kind === 'recategorize') {
      const prevMap = (p.payload.previousCategoryById as Record<string, string | null> | undefined) ?? {};
      const recats = (p.payload.recategorizations as Array<{ transactionId: string; categoryId: string }> | undefined) ?? [];
      const s = this.getState(p.budgetId);
      const keptRecats: Array<{ transactionId: string; categoryId: string }> = [];
      const keptItems: Array<Record<string, unknown>> = [];
      const oldItems = ((p.previewDiff.items as Array<Record<string, unknown>>) ?? []);
      const newPrev: Record<string, string | null> = {};
      for (const r of recats) {
        const t = s.txns.find((x) => x.id === r.transactionId && !x.sourceDeletedAt);
        const cat = s.categories.find((c) => c.id === r.categoryId && c.isArchived === 0);
        if (!t || !cat || t.transferPairId || t.isOpeningBalance !== 0 || t.isReconciled !== 0) continue;
        const cur = t.categoryId;
        if (cur === r.categoryId) continue;
        const expected = prevMap[r.transactionId] ?? null;
        if (cur !== expected) continue; // user edited concurrently: never clobber
        keptRecats.push(r);
        newPrev[r.transactionId] = cur;
        const tmpl = oldItems.find((it) => it.transactionId === r.transactionId) ?? {};
        keptItems.push({
          ...tmpl,
          fromCategoryId: cur,
          fromCategoryName: cur ? s.categories.find((c) => c.id === cur)?.name ?? 'Uncategorized' : 'Uncategorized',
          toCategoryName: cat.name,
        });
      }
      if (keptRecats.length === 0) {
        throw new MockIpcError('validation_error', 'no recategorizations remain applicable after rebase');
      }
      p.payload = { recategorizations: keptRecats, previousCategoryById: newPrev };
      p.previewDiff = { kind: 'recategorize', count: keptItems.length, items: keptItems };
    }
    p.status = 'pending';
    p.baseRevision = this.getBudget(p.budgetId).revision;
    p.resolvedAt = null;
    p.expiresAt = new Date(Date.now() + 72 * 3600 * 1000).toISOString();
    return this.m4ProposalView(p);
  }

  async aiChatCancel(requestId: string): Promise<void> {
    this.m4CancelledRequests.add(requestId);
  }

  async aiChatListConversations(budgetId: string): Promise<ChatConversationView[]> {
    return [...this.m4Conversations.values()]
      .filter((c) => c.budgetId === budgetId)
      .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
      .map((c) => ({ ...c }));
  }

  async aiChatGetMessages(conversationId: string): Promise<ChatMessageView[]> {
    this.m4ExpireOverdue();
    return (this.m4Messages.get(conversationId) ?? []).map((m) => ({
      ...structuredClone(m),
      cards: this.m4RefreshCards(m.cards),
    }));
  }

  async aiChatDeleteConversation(conversationId: string): Promise<void> {
    this.m4Conversations.delete(conversationId);
    this.m4Messages.delete(conversationId);
  }

  async aiChatRenameConversation(conversationId: string, title: string): Promise<void> {
    const c = this.m4Conversations.get(conversationId);
    if (!c || !title.trim()) throw new MockIpcError('validation_error', 'invalid conversation title');
    c.title = title.trim().slice(0, 120);
  }

  private m4SimulatedBills(budgetId: string): BillCardItem[] {
    const s = this.getState(budgetId);
    const byPayee = new Map<string, Array<{ date: string; amt: number }>>();
    for (const t of s.txns) {
      if (t.amountMinor >= 0 || t.sourceDeletedAt || t.isOpeningBalance !== 0 || t.transferPairId) continue;
      const arr = byPayee.get(t.rawPayee) ?? [];
      arr.push({ date: t.postedDate, amt: -t.amountMinor });
      byPayee.set(t.rawPayee, arr);
    }
    const bills: BillCardItem[] = [];
    for (const [payee, rows] of byPayee.entries()) {
      if (rows.length < 3) continue;
      rows.sort((a, b) => a.date.localeCompare(b.date));
      const avg = Math.round(rows.reduce((a, r) => a + r.amt, 0) / rows.length);
      bills.push({
        payee,
        typicalAmountMinor: avg,
        cadence: 'monthly',
        lastSeenDate: rows[rows.length - 1].date,
        expectedNextDate: rows[rows.length - 1].date.slice(0, 8) + String(Math.min(28, Number(rows[rows.length - 1].date.slice(8, 10)))).padStart(2, '0'),
        occurrences: rows.length,
      });
    }
    return bills.slice(0, 10);
  }

  async aiChatSend(input: SendChatInput, onEvent: (ev: ChatEvent) => void): Promise<void> {
    const message = input.message.trim();
    if (!message) return;
    const budgetId = input.budgetId;
    let convId = input.conversationId ?? null;
    if (!convId || !this.m4Conversations.has(convId)) {
      convId = uid('conv');
      this.m4Conversations.set(convId, {
        id: convId,
        budgetId,
        title: message.slice(0, 64) || 'New chat',
        createdAt: nowIso(),
        updatedAt: nowIso(),
      });
    }
    const list = this.m4Messages.get(convId) ?? [];
    list.push({
      id: uid('msg'),
      conversationId: convId,
      role: 'user',
      content: message,
      cards: [],
      toolTrace: [],
      promptTokens: null,
      completionTokens: null,
      createdAt: nowIso(),
    });
    this.m4Messages.set(convId, list);

    const lower = message.toLowerCase();
    const cards: UiCard[] = [];
    const trace: ToolTraceEntry[] = [];
    let reply = '';
    const delay = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
    const isCancelled = () => this.m4CancelledRequests.has(input.requestId);

    const runTool = async (name: string, label: string, fn: () => { summary: string; card: UiCard | null; modelSummary: string }) => {
      const toolCallId = uid('call');
      onEvent({ type: 'toolStart', requestId: input.requestId, toolCallId, name, label });
      await delay(5);
      const res = fn();
      if (res.card) cards.push(res.card);
      trace.push({ name, summary: res.summary, status: 'ok' });
      onEvent({ type: 'toolResult', requestId: input.requestId, toolCallId, name, summary: res.summary, card: res.card });
      return res.modelSummary;
    };

    // Scripted deterministic tool use for realistic mock interactions and tests.
    if (lower.includes('simulate auth failure')) {
      await delay(10);
      if (!isCancelled()) {
        onEvent({
          type: 'error',
          requestId: input.requestId,
          message: 'ai_auth_failed: Invalid API key or subscription token (HTTP 401). Update your credential in AI Settings.',
        });
      }
      return;
    }
    if (lower.includes('execute_sql') || lower.includes('drop table')) {
      trace.push({ name: 'execute_sql', summary: "Blocked non-allowlisted tool 'execute_sql'", status: 'blocked' });
      reply = 'I cannot run SQL or arbitrary code. I can read budget summaries, spending, and transactions using safe read-only tools.';
    } else if (lower.includes('limit proposals')) {
      const month = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), todayIsoDate().slice(0, 7)).month;
      for (let i = 0; i < 5; i += 1) {
        if (i < 4) {
          const st = this.m4PlannerWeightsAndStats(budgetId, month, 0);
          const preview = this.m4BuildPlanPreview('tmp', st, st.weights, 0, `Allocation ${i + 1}`, 'Mock allocation proposal', 'mock');
          const prop = this.m4InsertProposal({
            budgetId,
            kind: 'allocation',
            title: `Allocation proposal ${i + 1}`,
            rationale: 'Mock proposal',
            payload: this.m4PlanPayload(preview),
            previewDiff: preview as unknown as Record<string, unknown>,
          });
          preview.proposalId = prop.id;
          rowPayloadFixPreview(prop, preview);
          cards.push({ kind: 'proposal', proposal: prop });
          trace.push({ name: 'propose_budget_allocation', summary: `Created proposal ${i + 1}`, status: 'ok' });
          onEvent({ type: 'proposal', requestId: input.requestId, proposal: prop });
        } else {
          trace.push({ name: 'propose_budget_allocation', summary: 'Proposal limit of 4 per turn reached; no row created', status: 'proposal_limit_reached' });
          onEvent({
            type: 'toolResult',
            requestId: input.requestId,
            toolCallId: uid('call'),
            name: 'propose_budget_allocation',
            summary: 'proposal_limit_reached',
            card: null,
          });
        }
      }
      reply = 'Created 4 pending proposals; the 5th was blocked by the 4-per-turn limit.';
    } else if (lower.includes('recategor') || lower.includes('categorize')) {
      const s = this.getState(budgetId);
      const unc = s.txns.filter((t) => !t.categoryId && !t.transferPairId && t.isOpeningBalance === 0 && !t.sourceDeletedAt && t.amountMinor < 0).slice(0, 5);
      const cat = s.categories.find((c) => c.isIncome === 0 && c.isArchived === 0 && c.name !== 'Uncategorized');
      if (unc.length > 0 && cat) {
        const items = unc.map((t) => ({
          transactionId: t.id,
          date: t.postedDate,
          payee: t.rawPayee,
          amountMinor: t.amountMinor,
          fromCategoryId: null,
          fromCategoryName: 'Uncategorized',
          toCategoryId: cat.id,
          toCategoryName: cat.name,
        }));
        const prop = this.m4InsertProposal({
          budgetId,
          kind: 'recategorize',
          title: `Recategorize ${unc.length} transactions to ${cat.name}`,
          rationale: 'Mock assistant proposal from transaction search',
          payload: {
            recategorizations: unc.map((t) => ({ transactionId: t.id, categoryId: cat.id })),
            previousCategoryById: Object.fromEntries(unc.map((t) => [t.id, t.categoryId])),
          },
          previewDiff: { kind: 'recategorize', count: items.length, items },
        });
        cards.push({ kind: 'proposal', proposal: prop });
        trace.push({ name: 'propose_recategorization', summary: `Created pending recategorization proposal (${unc.length} transactions)`, status: 'ok' });
        onEvent({ type: 'proposal', requestId: input.requestId, proposal: prop });
        reply = `I drafted a pending proposal to recategorize ${unc.length} transactions into ${cat.name}. Nothing has been applied yet — review the card and click Apply.`;
      } else {
        await runTool('get_budget_summary', 'Reading budget summary', () => {
          const m = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), todayIsoDate().slice(0, 7));
          return { summary: `RTA ${m.rtaMinor}`, card: { kind: 'budget_summary', data: budgetSummaryCardData(m, budgetId, this.getBudget(budgetId).currencyCode) }, modelSummary: 'ok' };
        });
        reply = 'There are no uncategorized expense transactions right now to propose recategorizing.';
      }
    } else if (lower.includes('goal')) {
      const goals = await this.getSavingsGoals(budgetId, false, null);
      await runTool('get_savings_goals', 'Reviewing savings goals', () => ({
        summary: `Loaded ${goals.length} savings goal(s)`,
        card: null,
        modelSummary: `${goals.length} goals`,
      }));
      reply = goals.length
        ? `Here's where your savings goals stand:\n\n${goals.map((g) => `- ${g.name}: ${g.percentComplete}% ($${(g.fundedMinor / 100).toFixed(2)} of $${(g.targetMinor / 100).toFixed(2)})`).join('\n')}\n\nAsk me to draft an allocation proposal if you want to put more Ready to Assign cash toward a goal.`
        : 'You have no active savings goals yet. Create one from the Goals strip above and I will track its funding pace.';
    } else if (lower.includes('bill') || lower.includes('subscription') || lower.includes('upcoming')) {
      const bills = this.m4SimulatedBills(budgetId);
      await runTool('get_upcoming_bills', 'Finding upcoming bills', () => ({
        summary: `${bills.length} recurring bills found`,
        card: { kind: 'upcoming_bills', data: { daysAhead: 30, bills } },
        modelSummary: `${bills.length} bills`,
      }));
      reply = bills.length
        ? `I found ${bills.length} recurring bills from your transaction history. Review the upcoming bills card below.`
        : 'I could not find recurring weekly or monthly bills with at least 3 consistent charges in recent history.';
    } else if (lower.includes('simulate') || lower.includes('what if')) {
      const ym = todayIsoDate().slice(0, 7);
      const m = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), ym);
      const first = m.categories[0];
      const delta = first ? Math.min(5000, first.budgetedMinor) : 0;
      await runTool('simulate_budget_change', 'Simulating budget change', () => ({
        summary: `Simulated: RTA ${m.rtaMinor} -> ${m.rtaMinor + delta}`,
        card: {
          kind: 'simulation',
          data: {
            month: ym,
            currentRtaMinor: m.rtaMinor,
            resultingRtaMinor: m.rtaMinor + delta,
            currentBudgetedTotalMinor: m.budgetedTotalMinor,
            resultingBudgetedTotalMinor: m.budgetedTotalMinor - delta,
            deltas: first
              ? [{ categoryId: first.categoryId, categoryName: first.name, currentBudgetedMinor: first.budgetedMinor, proposedBudgetedMinor: first.budgetedMinor - delta, deltaMinor: -delta }]
              : [],
          },
        },
        modelSummary: 'simulation only',
      }));
      reply = `Reducing that envelope by $${(delta / 100).toFixed(2)} would raise Ready to Assign from $${(m.rtaMinor / 100).toFixed(2)} to $${((m.rtaMinor + delta) / 100).toFixed(2)}. This was only a simulation and nothing was saved.`;
    } else if (lower.includes('spend') || lower.includes('category')) {
      const ym = todayIsoDate().slice(0, 7);
      const m = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), ym);
      const top = [...m.categories].sort((a, b) => a.activityMinor - b.activityMinor).slice(0, 5);
      await runTool('get_category_spending', 'Analyzing category spending', () => ({
        summary: `Top ${top.length} categories`,
        card: {
          kind: 'category_spending',
          data: {
            monthFrom: shiftMonth(ym, -2),
            monthTo: ym,
            categories: top.map((c) => ({
              categoryId: c.categoryId,
              categoryName: c.name,
              groupName: c.groupName,
              months: [shiftMonth(ym, -2), shiftMonth(ym, -1), ym].map((mm) => ({ month: mm, spendMinor: Math.max(0, -c.activityMinor), budgetedMinor: c.budgetedMinor })),
              totalSpendMinor: Math.max(0, -c.activityMinor) * 3,
              averageMonthlySpendMinor: Math.max(0, -c.activityMinor),
            })),
          },
        },
        modelSummary: 'spending series',
      }));
      reply = `Here are your top spending envelopes for ${ym}.`;
    } else if (lower.includes('transaction') || lower.includes('search') || lower.includes('coffee') || lower.includes('spent at')) {
      const s = this.getState(budgetId);
      const matches = s.txns.filter((t) => !t.sourceDeletedAt && t.isOpeningBalance === 0 && !t.transferPairId && t.rawPayee.toLowerCase().includes(lower.includes('coffee') ? 'coffee' : '')).slice(0, 25);
      await runTool('search_transactions', 'Searching transactions', () => ({
        summary: `Found ${matches.length} transactions`,
        card: {
          kind: 'transactions',
          data: {
            query: lower,
            totalCount: matches.length,
            truncated: false,
            items: matches.map((t) => ({
              id: t.id,
              date: t.postedDate,
              payee: t.rawPayee,
              memo: t.memo,
              amountMinor: t.amountMinor,
              accountName: s.accounts.find((a) => a.id === t.accountId)?.name ?? 'Account',
              categoryName: s.categories.find((c) => c.id === t.categoryId)?.name ?? 'Uncategorized',
            })),
          },
        },
        modelSummary: 'transactions',
      }));
      reply = `I found ${matches.length} matching transactions. Amounts and payees are shown on the card below.`;
    } else {
      await runTool('get_budget_summary', 'Reading budget summary', () => {
        const m = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), todayIsoDate().slice(0, 7));
        return { summary: `Budget ${m.month} summary`, card: { kind: 'budget_summary', data: budgetSummaryCardData(m, budgetId, this.getBudget(budgetId).currencyCode) }, modelSummary: 'ok' };
      });
      const m = computeMonthSummary(this.getState(budgetId), this.getBudget(budgetId), todayIsoDate().slice(0, 7));
      reply = `For ${m.month}, your Ready to Assign is $${(m.rtaMinor / 100).toFixed(2)} and total budgeted is $${(m.budgetedTotalMinor / 100).toFixed(2)}. Ask me about spending, upcoming bills, or budget proposals!`;
    }

    const slow = lower.includes('slow');
    const chunks = reply.match(/[\s\S]{1,12}/g) ?? [reply];
    let emitted = '';
    let cancelled = false;
    for (const ch of chunks) {
      if (isCancelled()) {
        cancelled = true;
        break;
      }
      await delay(slow ? 20 : 2);
      emitted += ch;
      onEvent({ type: 'token', requestId: input.requestId, delta: ch });
    }
    this.m4CancelledRequests.delete(input.requestId);

    const msgs = this.m4Messages.get(convId)!;
    const assistantMsg: ChatMessageView = {
      id: uid('msg'),
      conversationId: convId,
      role: 'assistant',
      content: cancelled ? emitted : reply,
      cards: structuredClone(cards),
      toolTrace: trace,
      promptTokens: 120,
      completionTokens: Math.max(1, Math.floor(reply.length / 4)),
      createdAt: nowIso(),
    };
    msgs.push(assistantMsg);
    this.m4Messages.set(convId, msgs);
    const conv = this.m4Conversations.get(convId);
    if (conv) conv.updatedAt = nowIso();

    if (cancelled) {
      onEvent({ type: 'error', requestId: input.requestId, message: 'cancelled' });
    } else {
      onEvent({
        type: 'done',
        requestId: input.requestId,
        messageId: assistantMsg.id,
        promptTokens: assistantMsg.promptTokens!,
        completionTokens: assistantMsg.completionTokens!,
        estimatedCostMicros: 0,
      });
    }
  }

  // -------------------------------------------------------------------------
  // M5: Plaid & Goals delegates
  // -------------------------------------------------------------------------
  plaidGetConfig(): Promise<PlaidConfigView> { return this.plaidSvc.plaidGetConfig(); }
  plaidSaveConfig(patch: PlaidConfigPatch): Promise<PlaidConfigView> { return this.plaidSvc.plaidSaveConfig(patch); }
  plaidSaveSecret(secret: string): Promise<PlaidSecretStatus> { return this.plaidSvc.plaidSaveSecret(secret); }
  plaidClearSecret(): Promise<PlaidSecretStatus> { return this.plaidSvc.plaidClearSecret(); }
  plaidTestCredentials(): Promise<PlaidTestCredentialsResult> { return this.plaidSvc.plaidTestCredentials(); }
  plaidStartLink(): Promise<PlaidStartLinkResult> { return this.plaidSvc.plaidStartLink(); }
  plaidGetLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> { return this.plaidSvc.plaidGetLinkSession(sessionId); }
  plaidCancelLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> { return this.plaidSvc.plaidCancelLinkSession(sessionId); }
  plaidStartUpdateMode(itemId: string): Promise<PlaidStartLinkResult> { return this.plaidSvc.plaidStartUpdateMode(itemId); }
  plaidListAccountMapping(itemId: string, budgetId?: string | null): Promise<PlaidAccountMappingRow[]> {
    return this.plaidSvc.plaidListAccountMapping(itemId, budgetId);
  }
  plaidConfirmAccountMapping(itemId: string, decisions: PlaidMappingDecision[], budgetId?: string | null): Promise<PlaidSyncSummary> {
    return this.plaidSvc.plaidConfirmAccountMapping(itemId, decisions, budgetId);
  }
  plaidListItems(): Promise<PlaidItemView[]> { return this.plaidSvc.plaidListItems(); }
  plaidSyncNow(itemId?: string | null): Promise<PlaidSyncSummary[]> { return this.plaidSvc.plaidSyncNow(itemId); }
  plaidForceRefresh(itemId: string): Promise<string> { return this.plaidSvc.plaidForceRefresh(itemId); }
  plaidDisconnectItem(itemId: string, mode: string): Promise<PlaidDisconnectResult> { return this.plaidSvc.plaidDisconnectItem(itemId, mode); }
  plaidListRemovedTransactions(budgetId: string): Promise<RemovedTransactionView[]> { return this.plaidSvc.plaidListRemovedTransactions(budgetId); }
  plaidKeepRemovedTransactions(ids: string[]): Promise<number> { return this.plaidSvc.plaidKeepRemovedTransactions(ids); }
  plaidConfirmRemoveTransactions(budgetId: string, ids: string[]): Promise<ConfirmRemoveResult> {
    return this.plaidSvc.plaidConfirmRemoveTransactions(budgetId, ids);
  }
  plaidSandboxCreateTestItem(): Promise<PlaidSandboxItemResult> { return this.plaidSvc.plaidSandboxCreateTestItem(); }
  plaidSandboxResetLogin(itemId: string): Promise<void> { return this.plaidSvc.plaidSandboxResetLogin(itemId); }
  plaidListPfcMappings(budgetId: string): Promise<PlaidPfcMappingsOverview> { return this.plaidSvc.plaidListPfcMappings(budgetId); }
  plaidSetPfcMapping(pfcPrimary: string, pfcDetailed: string | null, categoryId: string): Promise<void> {
    return this.plaidSvc.plaidSetPfcMapping(pfcPrimary, pfcDetailed, categoryId);
  }
  plaidDeletePfcMapping(pfcPrimary: string, pfcDetailed: string | null): Promise<void> {
    return this.plaidSvc.plaidDeletePfcMapping(pfcPrimary, pfcDetailed);
  }
  plaidLearnPfcMapping(transactionId: string): Promise<boolean> { return this.plaidSvc.plaidLearnPfcMapping(transactionId); }
  plaidGetRecurringPreview(itemId: string): Promise<PlaidRecurringPreview> { return this.plaidSvc.plaidGetRecurringPreview(itemId); }

  simplefinGetConfig(): Promise<SimplefinConfigView> { return this.simplefinSvc.simplefinGetConfig(); }
  simplefinSaveConfig(patch: SimplefinConfigPatch): Promise<SimplefinConfigView> { return this.simplefinSvc.simplefinSaveConfig(patch); }
  simplefinConnectToken(token: string, budgetId?: string | null): Promise<SimplefinConnectResult> {
    return this.simplefinSvc.simplefinConnectToken(token, budgetId);
  }
  simplefinReconnectToken(connectionId: string, token: string): Promise<SimplefinSyncSummary> {
    return this.simplefinSvc.simplefinReconnectToken(connectionId, token);
  }
  simplefinListConnections(): Promise<SimplefinConnectionView[]> { return this.simplefinSvc.simplefinListConnections(); }
  simplefinListAccountMapping(connectionId: string, budgetId?: string | null): Promise<SimplefinAccountMappingRow[]> {
    return this.simplefinSvc.simplefinListAccountMapping(connectionId, budgetId);
  }
  simplefinConfirmAccountMapping(
    connectionId: string,
    decisions: SimplefinMappingDecision[],
    budgetId?: string | null,
  ): Promise<SimplefinSyncSummary> {
    return this.simplefinSvc.simplefinConfirmAccountMapping(connectionId, decisions, budgetId);
  }
  simplefinSyncNow(connectionId?: string | null): Promise<SimplefinSyncSummary[]> {
    return this.simplefinSvc.simplefinSyncNow(connectionId);
  }
  simplefinDisconnectConnection(connectionId: string, mode: string): Promise<SimplefinDisconnectResult> {
    return this.simplefinSvc.simplefinDisconnectConnection(connectionId, mode);
  }
  simplefinOpenBridge(): Promise<void> {
    return Promise.resolve();
  }
  /** Mock-only test helper: mark a SimpleFIN connection as needing re-authentication. */
  simulateSimplefinReauth(connectionId: string): void {
    this.simplefinSvc.simulateSimplefinReauth(connectionId);
  }
  getRecurringBills(budgetId: string, daysAhead?: number | null): Promise<RecurringBill[]> {
    return Promise.resolve(this.goalsSvc.detectRecurringBills(budgetId, daysAhead ?? 30));
  }
  async openExternalHttpsUrl(url: string): Promise<void> {
    let parsed: URL;
    try {
      parsed = new URL(url);
    } catch {
      throw new MockIpcError('validation_error', 'invalid URL');
    }
    const host = parsed.hostname.toLowerCase();
    if (parsed.protocol !== 'https:' || !(host === 'plaid.com' || host.endsWith('.plaid.com'))) {
      throw new MockIpcError('validation_error', 'URL must be https:// on plaid.com (or a subdomain of plaid.com)');
    }
    this.lastOpenedExternalUrl = url;
  }
  getSavingsGoals(budgetId: string, includeArchived = false, month?: string | null): Promise<SavingsGoalView[]> {
    return this.goalsSvc.getSavingsGoals(budgetId, includeArchived, month);
  }
  createSavingsGoal(input: CreateSavingsGoalInput): Promise<SavingsGoalView> {
    return this.goalsSvc.createSavingsGoal(input);
  }
  updateSavingsGoal(goalId: string, input: UpdateSavingsGoalInput): Promise<SavingsGoalView> {
    return this.goalsSvc.updateSavingsGoal(goalId, input);
  }
  archiveSavingsGoal(goalId: string, archived: boolean): Promise<SavingsGoalView> {
    return this.goalsSvc.archiveSavingsGoal(goalId, archived);
  }
  deleteSavingsGoal(goalId: string): Promise<void> {
    return this.goalsSvc.deleteSavingsGoal(goalId);
  }
  /** Mock-only test helper: queue a bank-removed tombstone for external_id on the next sync. */
  simulatePlaidRemovalForTests(externalId: string): void {
    this.plaidSvc.simulatePlaidRemoval(externalId);
  }
}

function rowPayloadFixPreview(prop: AiProposalView, preview: BudgetPlanPreview): void {
  preview.proposalId = prop.id;
  prop.previewDiff = preview as unknown as Record<string, unknown>;
  prop.payload = {
    month: preview.month,
    reserveMinor: preview.reserveMinor,
    summary: preview.summary,
    model: preview.model,
    allocations: preview.items.map((it) => ({ categoryId: it.categoryId, budgetedMinor: it.proposedBudgetedMinor })),
  };
}

function budgetSummaryCardData(m: BudgetMonthSummary, _budgetId: string, currencyCode: string) {
  return {
    month: m.month,
    currencyCode,
    rtaMinor: m.rtaMinor,
    heldMinor: m.heldMinor,
    incomeMinor: m.incomeMinor,
    budgetedTotalMinor: m.budgetedTotalMinor,
    activityTotalMinor: m.activityTotalMinor,
    availableTotalMinor: m.availableTotalMinor,
    cashTotalMinor: m.cashTotalMinor,
    masterIdentityOk: m.masterIdentityOk,
    overspent: m.categories.filter((c) => c.availableMinor < 0).map((c) => ({
      categoryId: c.categoryId, name: c.name, groupName: c.groupName, budgetedMinor: c.budgetedMinor, activityMinor: c.activityMinor, availableMinor: c.availableMinor,
    })),
    largestBudgeted: [...m.categories].sort((a, b) => b.budgetedMinor - a.budgetedMinor).slice(0, 8).map((c) => ({
      categoryId: c.categoryId, name: c.name, groupName: c.groupName, budgetedMinor: c.budgetedMinor, activityMinor: c.activityMinor, availableMinor: c.availableMinor,
    })),
  };
}

function isValidLabel(label: string): boolean {
  return /^[A-Za-z0-9_.-]{1,64}$/.test(label.trim());
}


