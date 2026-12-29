import type {
  AcceptSuggestionsInput,
  AcceptSuggestionsResult,
  ActivateAiProviderInput,
  AiJobRow,
  AiReadiness,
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
  GenerateBudgetPlanInput,
  FitBudgetPlanInput,
  CreateProposalInput,
  BudgetPlanPreview,
  AiProposalView,
  ChatEvent,
  ChatConversationView,
  ChatMessageView,
  SendChatInput,
  PreviewEgressInput,
  PrivacyScopeView,
  ProbeOptions,
  ProbeResult,
  ProactiveInsight,
  UpsertProviderInput,
} from '../types';
import { Channel, invoke } from '@tauri-apps/api/core';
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
  TransactionFilter,
  TransactionPage,
  TransactionRow,
  TransferPairResult,
  UndoResult,
  UpdateAccountInput,
  UpdateTransactionInput,
  CsvMapping,
  CsvPreset,
  CsvPreview,
  CommitCsvImportInput,
  CommitCsvImportResult,
  ImportBatch,
  ImportBatchRollbackReport,
  Rule,
  CreateRuleInput,
  UpdateRuleInput,
  RuleScopeInput,
  RuleDryRunResult,
  RuleApplyResult,
  MerchantMemoryRow,
  ExportResult,
  ImportFullJsonPreview,
  ImportFullJsonResult,
  CreateBackupResult,
  BackupInspection,
  RestoreResult,
  RemoveDemoResult,
} from '../types';
import type {
  PlaidConfigView,
  PlaidConfigPatch,
  PlaidSecretStatus,
  PlaidTestCredentialsResult,
  PlaidStartLinkResult,
  PlaidLinkSessionStatus,
  PlaidAccountMappingRow,
  PlaidMappingDecision,
  PlaidItemView,
  PlaidSyncSummary,
  PlaidDisconnectResult,
  RemovedTransactionView,
  ConfirmRemoveResult,
  PlaidSandboxItemResult,
  PlaidPfcMappingsOverview,
  PlaidRecurringPreview,
  SimplefinConfigView,
  SimplefinConfigPatch,
  SimplefinConnectResult,
  SimplefinConnectionView,
  SimplefinAccountMappingRow,
  SimplefinMappingDecision,
  SimplefinSyncSummary,
  SimplefinDisconnectResult,
  RecurringBill,
  SavingsGoalView,
  CreateSavingsGoalInput,
  UpdateSavingsGoalInput,
  AppFlagKey,
  AppFlags,
  UpdateCheckInfo,
  UpdateProgress,
} from '../types';
export interface IpcBridge {
  getAppHealth(): Promise<AppHealth>;
  listBudgets(): Promise<Budget[]>;
  createBudget(name: string, currencyCode: string): Promise<Budget>;
  secretPutStatus(label: string, secret: string): Promise<SecretPutStatus>;
  secretHas(label: string): Promise<boolean>;
  secretDelete(label: string): Promise<void>;
  unlockVault(passphrase: string): Promise<void>;

  // Accounts
  listAccounts(budgetId: string): Promise<AccountWithBalance[]>;
  createAccount(input: CreateAccountInput): Promise<Account>;
  updateAccount(accountId: string, input: UpdateAccountInput): Promise<Account>;
  setAccountClosed(accountId: string, isClosed: boolean): Promise<Account>;
  deleteAccount(accountId: string): Promise<void>;

  // Categories & groups
  listCategoryTree(budgetId: string): Promise<CategoryTree>;
  createCategoryGroup(input: CreateCategoryGroupInput): Promise<CategoryGroup>;
  updateCategoryGroup(groupId: string, patch: CategoryGroupPatch): Promise<CategoryGroup>;
  createCategory(input: CreateCategoryInput): Promise<Category>;
  updateCategory(categoryId: string, patch: CategoryPatch): Promise<Category>;
  deleteCategory(categoryId: string): Promise<void>;

  // Payees
  listPayees(budgetId: string): Promise<Payee[]>;
  deletePayee(payeeId: string): Promise<void>;

  // Transactions & transfers
  listTransactions(budgetId: string, filter?: TransactionFilter): Promise<TransactionPage>;
  createTransaction(input: CreateTransactionInput): Promise<TransactionRow>;
  updateTransaction(transactionId: string, input: UpdateTransactionInput): Promise<TransactionRow>;
  deleteTransaction(transactionId: string): Promise<string[]>;
  setTransactionCleared(transactionId: string, isCleared: boolean): Promise<void>;
  createTransfer(input: CreateTransferInput): Promise<TransferPairResult>;

  // Reconciliation
  getReconcilePreview(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
  ): Promise<ReconcilePreview>;
  reconcileAccount(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
    createAdjustment: boolean,
  ): Promise<ReconcileOutcome>;
  unreconcileAccount(accountId: string, fromDate?: string | null): Promise<number>;
  unreconcileTransaction(transactionId: string): Promise<void>;

  // Budget engine
  getBudgetMonth(budgetId: string, month: string): Promise<BudgetMonthSummary>;
  setAllocation(
    budgetId: string,
    month: string,
    categoryId: string,
    budgetedMinor: number,
  ): Promise<BudgetMonthSummary>;
  moveBudgetMoney(
    budgetId: string,
    month: string,
    fromCategoryId: string | null,
    toCategoryId: string | null,
    amountMinor: number,
  ): Promise<BudgetMonthSummary>;
  assignReadyToAssign(
    budgetId: string,
    month: string,
    strategy: AssignStrategy,
    categoryIds?: string[] | null,
    amounts?: AllocationAmountInput[] | null,
  ): Promise<BudgetMonthSummary>;
  holdForNextMonth(
    budgetId: string,
    month: string,
    amountMinor: number,
  ): Promise<BudgetMonthSummary>;
  setHold(budgetId: string, month: string, heldMinor: number): Promise<BudgetMonthSummary>;
  copyLastMonth(budgetId: string, month: string): Promise<BudgetMonthSummary>;
  quickFill(
    budgetId: string,
    month: string,
    mode: QuickFillMode,
    categoryIds?: string[] | null,
  ): Promise<BudgetMonthSummary>;
  setOverspendingPolicy(
    budgetId: string,
    policy: OverspendingPolicy,
    currentMonth?: string | null,
  ): Promise<OverspendingPolicyInfo>;
  getOverspendingPolicy(budgetId: string): Promise<OverspendingPolicyInfo>;

  // Reports
  getCashFlowReport(
    budgetId: string,
    endMonth: string,
    months: number,
  ): Promise<CashFlowMonthPoint[]>;
  getSpendingByCategory(budgetId: string, month: string): Promise<CategorySpendingRow[]>;

  // Undo history
  listChangeBatches(budgetId: string, limit?: number): Promise<ChangeBatch[]>;
  undoChangeBatch(budgetId: string, batchId?: string | null): Promise<UndoResult>;
  getBudgetRevision(budgetId: string): Promise<number>;

  // M2: CSV Import
  csvPresets(): Promise<CsvPreset[]>;
  previewCsvFile(path: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview>;
  previewCsvText(text: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview>;
  commitCsvImport(input: CommitCsvImportInput): Promise<CommitCsvImportResult>;
  rollbackImportBatch(batchId: string): Promise<ImportBatchRollbackReport>;
  listImportBatches(budgetId: string): Promise<ImportBatch[]>;


  // M3: AI settings, providers, routing, privacy, jobs, suggestions, usage
  aiGetReadiness(): Promise<AiReadiness>;
  aiActivateProvider(input: ActivateAiProviderInput): Promise<AiReadiness>;
  aiImportLocalSubscription(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus>;
  aiBrowserOauthLogin(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus>;
  aiProactiveInsights(budgetId: string, month?: string | null): Promise<ProactiveInsight[]>;
  aiGetSettings(): Promise<AiSettings>;
  aiUpdateSettings(patch: AiSettingsPatch): Promise<AiSettings>;
  aiListProviders(): Promise<AiProviderView[]>;
  aiUpsertProvider(input: UpsertProviderInput): Promise<AiProviderView>;
  aiDeleteProvider(providerId: string): Promise<void>;
  aiSaveApiKey(providerId: string, apiKey: string): Promise<ApiKeyStatus>;
  aiClearApiKey(providerId: string): Promise<ApiKeyStatus>;
  aiProbeProvider(providerId: string, model?: string | null, opts?: ProbeOptions): Promise<ProbeResult>;
  aiGetRouting(): Promise<AiRoutingView>;
  aiSetRouting(task: string, providerId?: string | null, model?: string | null): Promise<AiRoutingView>;
  aiGetPrivacyScopes(providerId: string): Promise<PrivacyScopeView>;
  aiSetPrivacyScopes(scope: PrivacyScopeView): Promise<PrivacyScopeView>;
  aiGenerateBudgetPlan(input: GenerateBudgetPlanInput): Promise<BudgetPlanPreview>;
  aiFitBudgetPlanProposal(input: FitBudgetPlanInput): Promise<BudgetPlanPreview>;
  aiListProposals(budgetId: string, status?: string | null): Promise<AiProposalView[]>;
  aiGetProposal(proposalId: string): Promise<AiProposalView>;
  aiCreateProposal(input: CreateProposalInput): Promise<AiProposalView>;
  aiApplyProposal(proposalId: string): Promise<AiProposalView>;
  aiRejectProposal(proposalId: string): Promise<AiProposalView>;
  aiRebaseProposal(proposalId: string): Promise<AiProposalView>;
  aiChatSend(input: SendChatInput, onEvent: (ev: ChatEvent) => void): Promise<void>;
  aiChatCancel(requestId: string): Promise<void>;
  aiChatListConversations(budgetId: string): Promise<ChatConversationView[]>;
  aiChatGetMessages(conversationId: string): Promise<ChatMessageView[]>;
  aiChatDeleteConversation(conversationId: string): Promise<void>;
  aiChatRenameConversation(conversationId: string, title: string): Promise<void>;
  aiPreviewEgress(input: PreviewEgressInput): Promise<EgressPreviewResult>;
  aiEnqueueCategorizeJob(budgetId: string, options?: CategorizeRunOptions | null): Promise<AiJobRow>;
  aiListJobs(budgetId?: string | null, limit?: number | null): Promise<AiJobRow[]>;
  aiGetJob(jobId: string): Promise<AiJobRow>;
  aiCancelJob(jobId: string): Promise<AiJobRow>;
  aiListSuggestions(budgetId: string, limit?: number | null): Promise<AiSuggestionItem[]>;
  aiReviewCounts(budgetId: string): Promise<AiReviewCounts>;
  aiAcceptSuggestions(input: AcceptSuggestionsInput): Promise<AcceptSuggestionsResult>;
  aiRejectSuggestions(budgetId: string, transactionIds: string[]): Promise<number>;
  aiResetDismissals(budgetId: string): Promise<number>;
  aiUsageSummary(): Promise<AiUsageSummary>;
  aiListModelPrices(providerId?: string | null): Promise<ModelPrice[]>;
  aiSetModelPrice(providerId: string, model: string, inputPerMillionMicros: number, outputPerMillionMicros: number): Promise<ModelPrice>;

  // M2: Rules & merchant memory
  listRules(budgetId: string): Promise<Rule[]>;
  createRule(input: CreateRuleInput): Promise<Rule>;
  updateRule(ruleId: string, input: UpdateRuleInput): Promise<Rule>;
  deleteRule(ruleId: string): Promise<void>;
  toggleRule(ruleId: string, enabled: boolean): Promise<Rule>;
  reorderRules(budgetId: string, orderedIds: string[]): Promise<Rule[]>;
  applyRulesDryRun(budgetId: string, scope: RuleScopeInput): Promise<RuleDryRunResult>;
  applyRules(budgetId: string, scope: RuleScopeInput, dryRunHash?: string | null): Promise<RuleApplyResult>;
  rememberMerchant(budgetId: string, rawPayee: string, categoryId: string): Promise<MerchantMemoryRow>;
  listMerchantMemory(budgetId: string): Promise<MerchantMemoryRow[]>;
  createRuleFromTransaction(transactionId: string, categoryId?: string | null): Promise<Rule>;

  // M2: Export, backup/restore, JSON round-trip, demo
  exportTransactionsCsv(budgetId: string, path: string): Promise<ExportResult>;
  exportBudgetAllocationsCsv(budgetId: string, path: string, month?: string | null, endMonth?: string | null): Promise<ExportResult>;
  exportCategoriesCsv(budgetId: string, path: string): Promise<ExportResult>;
  exportFullJson(budgetId: string, path: string): Promise<ExportResult>;
  importFullJsonPreview(path: string): Promise<ImportFullJsonPreview>;
  importFullJson(path: string, newBudgetName?: string | null): Promise<ImportFullJsonResult>;
  createEncryptedBackup(path: string, passphrase: string): Promise<CreateBackupResult>;
  inspectEncryptedBackup(path: string, passphrase: string): Promise<BackupInspection>;
  restoreEncryptedBackup(path: string, passphrase: string, mode?: string | null): Promise<RestoreResult>;
  createDemoBudget(): Promise<Budget>;
  removeDemoBudgets(): Promise<RemoveDemoResult>;

  // M5: Plaid bank sync, recurring bills, savings goals
  plaidGetConfig(): Promise<PlaidConfigView>;
  plaidSaveConfig(patch: PlaidConfigPatch): Promise<PlaidConfigView>;
  plaidSaveSecret(secret: string): Promise<PlaidSecretStatus>;
  plaidClearSecret(): Promise<PlaidSecretStatus>;
  plaidTestCredentials(): Promise<PlaidTestCredentialsResult>;
  plaidStartLink(): Promise<PlaidStartLinkResult>;
  plaidGetLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus>;
  plaidCancelLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus>;
  plaidStartUpdateMode(itemId: string): Promise<PlaidStartLinkResult>;
  plaidListAccountMapping(itemId: string, budgetId?: string | null): Promise<PlaidAccountMappingRow[]>;
  plaidConfirmAccountMapping(itemId: string, decisions: PlaidMappingDecision[], budgetId?: string | null): Promise<PlaidSyncSummary>;
  plaidListItems(): Promise<PlaidItemView[]>;
  plaidSyncNow(itemId?: string | null): Promise<PlaidSyncSummary[]>;
  plaidForceRefresh(itemId: string): Promise<string>;
  plaidDisconnectItem(itemId: string, mode: 'keep_history' | 'delete_imported_history' | string): Promise<PlaidDisconnectResult>;
  plaidListRemovedTransactions(budgetId: string): Promise<RemovedTransactionView[]>;
  plaidKeepRemovedTransactions(ids: string[]): Promise<number>;
  plaidConfirmRemoveTransactions(budgetId: string, ids: string[]): Promise<ConfirmRemoveResult>;
  plaidSandboxCreateTestItem(): Promise<PlaidSandboxItemResult>;
  plaidSandboxResetLogin(itemId: string): Promise<void>;
  plaidListPfcMappings(budgetId: string): Promise<PlaidPfcMappingsOverview>;
  plaidSetPfcMapping(pfcPrimary: string, pfcDetailed: string | null, categoryId: string): Promise<void>;
  plaidDeletePfcMapping(pfcPrimary: string, pfcDetailed: string | null): Promise<void>;
  plaidLearnPfcMapping(transactionId: string): Promise<boolean>;
  plaidGetRecurringPreview(itemId: string): Promise<PlaidRecurringPreview>;
  getRecurringBills(budgetId: string, daysAhead?: number | null): Promise<RecurringBill[]>;
  openExternalHttpsUrl(url: string): Promise<void>;
  getSavingsGoals(budgetId: string, includeArchived?: boolean, month?: string | null): Promise<SavingsGoalView[]>;
  createSavingsGoal(input: CreateSavingsGoalInput): Promise<SavingsGoalView>;
  updateSavingsGoal(goalId: string, input: UpdateSavingsGoalInput): Promise<SavingsGoalView>;
  archiveSavingsGoal(goalId: string, archived: boolean): Promise<SavingsGoalView>;
  deleteSavingsGoal(goalId: string): Promise<void>;

  // SimpleFIN bank sync (open protocol)
  simplefinGetConfig(): Promise<SimplefinConfigView>;
  simplefinSaveConfig(patch: SimplefinConfigPatch): Promise<SimplefinConfigView>;
  simplefinConnectToken(token: string, budgetId?: string | null): Promise<SimplefinConnectResult>;
  simplefinReconnectToken(connectionId: string, token: string): Promise<SimplefinSyncSummary>;
  simplefinListConnections(): Promise<SimplefinConnectionView[]>;
  simplefinListAccountMapping(connectionId: string, budgetId?: string | null): Promise<SimplefinAccountMappingRow[]>;
  simplefinConfirmAccountMapping(
    connectionId: string,
    decisions: SimplefinMappingDecision[],
    budgetId?: string | null,
  ): Promise<SimplefinSyncSummary>;
  simplefinSyncNow(connectionId?: string | null): Promise<SimplefinSyncSummary[]>;
  simplefinDisconnectConnection(connectionId: string, mode: 'keep_history' | 'delete_imported_history' | string): Promise<SimplefinDisconnectResult>;
  simplefinOpenBridge(): Promise<void>;

  // M6: Desktop flags, notifications & updater (Rust-side plugins)
  getAppFlags(): Promise<AppFlags>;
  setAppFlag(key: AppFlagKey | string, value: string): Promise<AppFlags>;
  requestNotificationPermission(): Promise<string>;
  getNotificationPermission(): Promise<string>;
  updaterCheck(): Promise<UpdateCheckInfo>;
  updaterInstallAndRestart(): Promise<void>;
  onUpdaterProgress(callback: (progress: UpdateProgress) => void): Promise<() => void>;
}

/**
 * Declarative Tauri invoke route table. Each entry maps an `IpcBridge` method to the Rust
 * command name and the invoke payload keys, in payload order.
 *
 * By default `args[i]` is read from the method's i-th argument. Entries whose invoke payload is
 * not a positional copy of the method arguments (flattened patch/input objects) declare
 * `sources`, mapping each payload key to `[argumentIndex]` or `[argumentIndex, propertyName]`.
 */
type RouteSource = readonly [paramIndex: number] | readonly [paramIndex: number, prop: string];

export type RouteSpec = {
  readonly cmd: string;
  /** Invoke payload keys, in the order they are serialized to the Rust command. */
  readonly args: readonly string[];
  /** Optional per-key overrides of the default positional (`args[i]` <- arg `i`) sourcing. */
  readonly sources?: readonly RouteSource[];
  /**
   * Optional payload-key defaults substituted when the method argument is `undefined`
   * (mirrors TypeScript default parameters such as `filter = {}`).
   */
  readonly defaults?: Readonly<Record<string, unknown>>;
  /** Commands whose `invoke()` result is discarded (TS method returns `Promise<void>`). */
  readonly returnsVoid?: boolean;
};

type CustomIpcMethod = 'aiChatSend' | 'onUpdaterProgress';

/** Bridge methods that are not plain request/response invokes and stay hand-written below. */
export const CUSTOM_IPC_METHODS: readonly CustomIpcMethod[] = ['aiChatSend', 'onUpdaterProgress'];

export const TAURI_COMMAND_ROUTES = {
  getAppHealth: { cmd: 'get_app_health', args: [] },
  listBudgets: { cmd: 'list_budgets', args: [] },
  createBudget: { cmd: 'create_budget', args: ['name', 'currencyCode'] },
  secretPutStatus: { cmd: 'secret_put_status', args: ['label', 'secret'] },
  secretHas: { cmd: 'secret_has', args: ['label'] },
  secretDelete: { cmd: 'secret_delete', args: ['label'] },
  unlockVault: { cmd: 'unlock_vault', args: ['passphrase'] },
  listAccounts: { cmd: 'list_accounts', args: ['budgetId'] },
  createAccount: { cmd: 'create_account', args: ['input'] },
  updateAccount: { cmd: 'update_account', args: ['accountId', 'input'] },
  setAccountClosed: { cmd: 'set_account_closed', args: ['accountId', 'isClosed'] },
  deleteAccount: { cmd: 'delete_account', args: ['accountId'] },
  listCategoryTree: { cmd: 'list_category_tree', args: ['budgetId'] },
  createCategoryGroup: { cmd: 'create_category_group', args: ['input'] },
  updateCategoryGroup: {
    cmd: 'update_category_group',
    args: ['groupId', 'name', 'sortOrder', 'isArchived'],
    sources: [[0], [1, 'name'], [1, 'sortOrder'], [1, 'isArchived']],
  },
  createCategory: { cmd: 'create_category', args: ['input'] },
  updateCategory: {
    cmd: 'update_category',
    args: ['categoryId', 'name', 'groupId', 'sortOrder', 'isArchived'],
    sources: [[0], [1, 'name'], [1, 'groupId'], [1, 'sortOrder'], [1, 'isArchived']],
  },
  deleteCategory: { cmd: 'delete_category', args: ['categoryId'] },
  listPayees: { cmd: 'list_payees', args: ['budgetId'] },
  deletePayee: { cmd: 'delete_payee', args: ['payeeId'] },
  listTransactions: {
    cmd: 'list_transactions',
    args: ['budgetId', 'filter'],
    defaults: { filter: {} },
  },
  createTransaction: { cmd: 'create_transaction', args: ['input'] },
  updateTransaction: { cmd: 'update_transaction', args: ['transactionId', 'input'] },
  deleteTransaction: { cmd: 'delete_transaction', args: ['transactionId'] },
  setTransactionCleared: { cmd: 'set_transaction_cleared', args: ['transactionId', 'isCleared'] },
  createTransfer: { cmd: 'create_transfer', args: ['input'] },
  getReconcilePreview: {
    cmd: 'get_reconcile_preview',
    args: ['accountId', 'statementDate', 'statementBalanceMinor'],
  },
  reconcileAccount: {
    cmd: 'reconcile_account',
    args: ['accountId', 'statementDate', 'statementBalanceMinor', 'createAdjustment'],
  },
  unreconcileAccount: { cmd: 'unreconcile_account', args: ['accountId', 'fromDate'] },
  unreconcileTransaction: { cmd: 'unreconcile_transaction', args: ['transactionId'] },
  getBudgetMonth: { cmd: 'get_budget_month', args: ['budgetId', 'month'] },
  setAllocation: {
    cmd: 'set_allocation',
    args: ['budgetId', 'month', 'categoryId', 'budgetedMinor'],
  },
  moveBudgetMoney: {
    cmd: 'move_budget_money',
    args: ['budgetId', 'month', 'fromCategoryId', 'toCategoryId', 'amountMinor'],
  },
  assignReadyToAssign: {
    cmd: 'assign_ready_to_assign',
    args: ['budgetId', 'month', 'strategy', 'categoryIds', 'amounts'],
  },
  holdForNextMonth: { cmd: 'hold_for_next_month', args: ['budgetId', 'month', 'amountMinor'] },
  setHold: { cmd: 'set_hold', args: ['budgetId', 'month', 'heldMinor'] },
  copyLastMonth: { cmd: 'copy_last_month', args: ['budgetId', 'month'] },
  quickFill: { cmd: 'quick_fill', args: ['budgetId', 'month', 'mode', 'categoryIds'] },
  setOverspendingPolicy: {
    cmd: 'set_overspending_policy',
    args: ['budgetId', 'policy', 'currentMonth'],
  },
  getOverspendingPolicy: { cmd: 'get_overspending_policy', args: ['budgetId'] },
  getCashFlowReport: { cmd: 'get_cash_flow_report', args: ['budgetId', 'endMonth', 'months'] },
  getSpendingByCategory: { cmd: 'get_spending_by_category', args: ['budgetId', 'month'] },
  listChangeBatches: {
    cmd: 'list_change_batches',
    args: ['budgetId', 'limit'],
    defaults: { limit: 50 },
  },
  undoChangeBatch: { cmd: 'undo_change_batch', args: ['budgetId', 'batchId'] },
  getBudgetRevision: { cmd: 'get_budget_revision', args: ['budgetId'] },
  csvPresets: { cmd: 'csv_presets', args: [] },
  previewCsvFile: { cmd: 'preview_csv_file', args: ['path', 'accountId', 'mapping'] },
  previewCsvText: { cmd: 'preview_csv_text', args: ['text', 'accountId', 'mapping'] },
  commitCsvImport: { cmd: 'commit_csv_import', args: ['input'] },
  rollbackImportBatch: { cmd: 'rollback_import_batch', args: ['batchId'] },
  listImportBatches: { cmd: 'list_import_batches', args: ['budgetId'] },
  listRules: { cmd: 'list_rules', args: ['budgetId'] },
  createRule: { cmd: 'create_rule', args: ['input'] },
  updateRule: { cmd: 'update_rule', args: ['ruleId', 'input'] },
  deleteRule: { cmd: 'delete_rule', args: ['ruleId'] },
  toggleRule: { cmd: 'toggle_rule', args: ['ruleId', 'enabled'] },
  reorderRules: { cmd: 'reorder_rules', args: ['budgetId', 'orderedIds'] },
  applyRulesDryRun: { cmd: 'apply_rules_dry_run', args: ['budgetId', 'scope'] },
  applyRules: { cmd: 'apply_rules', args: ['budgetId', 'scope', 'dryRunHash'] },
  rememberMerchant: { cmd: 'remember_merchant', args: ['budgetId', 'rawPayee', 'categoryId'] },
  listMerchantMemory: { cmd: 'list_merchant_memory', args: ['budgetId'] },
  createRuleFromTransaction: {
    cmd: 'create_rule_from_transaction',
    args: ['transactionId', 'categoryId'],
  },
  exportTransactionsCsv: { cmd: 'export_transactions_csv', args: ['budgetId', 'path'] },
  exportBudgetAllocationsCsv: {
    cmd: 'export_budget_allocations_csv',
    args: ['budgetId', 'path', 'month', 'endMonth'],
  },
  exportCategoriesCsv: { cmd: 'export_categories_csv', args: ['budgetId', 'path'] },
  exportFullJson: { cmd: 'export_full_json', args: ['budgetId', 'path'] },
  importFullJsonPreview: { cmd: 'import_full_json_preview', args: ['path'] },
  importFullJson: { cmd: 'import_full_json', args: ['path', 'newBudgetName'] },
  createEncryptedBackup: { cmd: 'create_encrypted_backup', args: ['path', 'passphrase'] },
  inspectEncryptedBackup: { cmd: 'inspect_encrypted_backup', args: ['path', 'passphrase'] },
  restoreEncryptedBackup: { cmd: 'restore_encrypted_backup', args: ['path', 'passphrase', 'mode'] },
  createDemoBudget: { cmd: 'create_demo_budget', args: [] },
  removeDemoBudgets: { cmd: 'remove_demo_budgets', args: [] },
  aiGetReadiness: { cmd: 'ai_get_readiness', args: [] },
  aiActivateProvider: {
    cmd: 'ai_activate_provider',
    args: ['providerId', 'model', 'apiKey'],
    sources: [[0, 'providerId'], [0, 'model'], [0, 'apiKey']],
  },
  aiImportLocalSubscription: {
    cmd: 'ai_import_local_subscription',
    args: ['source', 'providerId'],
  },
  aiBrowserOauthLogin: { cmd: 'ai_browser_oauth_login', args: ['source', 'providerId'] },
  aiProactiveInsights: { cmd: 'ai_proactive_insights', args: ['budgetId', 'month'] },
  aiGetSettings: { cmd: 'ai_get_settings', args: [] },
  aiUpdateSettings: { cmd: 'ai_update_settings', args: ['patch'] },
  aiListProviders: { cmd: 'ai_list_providers', args: [] },
  aiUpsertProvider: { cmd: 'ai_upsert_provider', args: ['input'] },
  aiDeleteProvider: { cmd: 'ai_delete_provider', args: ['providerId'] },
  aiSaveApiKey: { cmd: 'ai_save_api_key', args: ['providerId', 'apiKey'] },
  aiClearApiKey: { cmd: 'ai_clear_api_key', args: ['providerId'] },
  aiProbeProvider: { cmd: 'ai_probe_provider', args: ['providerId', 'model', 'opts'] },
  aiGetRouting: { cmd: 'ai_get_routing', args: [] },
  aiSetRouting: { cmd: 'ai_set_routing', args: ['task', 'providerId', 'model'] },
  aiGetPrivacyScopes: { cmd: 'ai_get_privacy_scopes', args: ['providerId'] },
  aiSetPrivacyScopes: { cmd: 'ai_set_privacy_scopes', args: ['scope'] },
  aiGenerateBudgetPlan: {
    cmd: 'ai_generate_budget_plan',
    args: ['budgetId', 'month', 'userNotes', 'reserveMinor'],
    sources: [[0, 'budgetId'], [0, 'month'], [0, 'userNotes'], [0, 'reserveMinor']],
  },
  aiFitBudgetPlanProposal: {
    cmd: 'ai_fit_budget_plan_proposal',
    args: ['proposalId', 'items', 'reserveMinor'],
    sources: [[0, 'proposalId'], [0, 'items'], [0, 'reserveMinor']],
  },
  aiListProposals: { cmd: 'ai_list_proposals', args: ['budgetId', 'status'] },
  aiGetProposal: { cmd: 'ai_get_proposal', args: ['proposalId'] },
  aiCreateProposal: {
    cmd: 'ai_create_proposal',
    args: ['budgetId', 'kind', 'title', 'rationale', 'payload', 'previewDiff'],
    sources: [[0, 'budgetId'], [0, 'kind'], [0, 'title'], [0, 'rationale'], [0, 'payload'], [0, 'previewDiff']],
  },
  aiApplyProposal: { cmd: 'ai_apply_proposal', args: ['proposalId'] },
  aiRejectProposal: { cmd: 'ai_reject_proposal', args: ['proposalId'] },
  aiRebaseProposal: { cmd: 'ai_rebase_proposal', args: ['proposalId'] },
  aiChatCancel: { cmd: 'ai_chat_cancel', args: ['requestId'] },
  aiChatListConversations: { cmd: 'ai_chat_list_conversations', args: ['budgetId'] },
  aiChatGetMessages: { cmd: 'ai_chat_get_messages', args: ['conversationId'] },
  aiChatDeleteConversation: { cmd: 'ai_chat_delete_conversation', args: ['conversationId'] },
  aiChatRenameConversation: {
    cmd: 'ai_chat_rename_conversation',
    args: ['conversationId', 'title'],
  },
  aiPreviewEgress: { cmd: 'ai_preview_egress', args: ['input'] },
  aiEnqueueCategorizeJob: { cmd: 'ai_enqueue_categorize_job', args: ['budgetId', 'options'] },
  aiListJobs: { cmd: 'ai_list_jobs', args: ['budgetId', 'limit'] },
  aiGetJob: { cmd: 'ai_get_job', args: ['jobId'] },
  aiCancelJob: { cmd: 'ai_cancel_job', args: ['jobId'] },
  aiListSuggestions: { cmd: 'ai_list_suggestions', args: ['budgetId', 'limit'] },
  aiReviewCounts: { cmd: 'ai_review_counts', args: ['budgetId'] },
  aiAcceptSuggestions: { cmd: 'ai_accept_suggestions', args: ['input'] },
  aiRejectSuggestions: { cmd: 'ai_reject_suggestions', args: ['budgetId', 'transactionIds'] },
  aiResetDismissals: { cmd: 'ai_reset_dismissals', args: ['budgetId'] },
  aiUsageSummary: { cmd: 'ai_usage_summary', args: [] },
  aiListModelPrices: { cmd: 'ai_list_model_prices', args: ['providerId'] },
  aiSetModelPrice: {
    cmd: 'ai_set_model_price',
    args: ['providerId', 'model', 'inputPerMillionMicros', 'outputPerMillionMicros'],
  },
  plaidGetConfig: { cmd: 'plaid_get_config', args: [] },
  plaidSaveConfig: { cmd: 'plaid_save_config', args: ['patch'] },
  plaidSaveSecret: { cmd: 'plaid_save_secret', args: ['secret'] },
  plaidClearSecret: { cmd: 'plaid_clear_secret', args: [] },
  plaidTestCredentials: { cmd: 'plaid_test_credentials', args: [] },
  plaidStartLink: { cmd: 'plaid_start_link', args: [] },
  plaidGetLinkSession: { cmd: 'plaid_get_link_session', args: ['sessionId'] },
  plaidCancelLinkSession: { cmd: 'plaid_cancel_link_session', args: ['sessionId'] },
  plaidStartUpdateMode: { cmd: 'plaid_start_update_mode', args: ['itemId'] },
  plaidListAccountMapping: { cmd: 'plaid_list_account_mapping', args: ['itemId', 'budgetId'] },
  plaidConfirmAccountMapping: {
    cmd: 'plaid_confirm_account_mapping',
    args: ['itemId', 'decisions', 'budgetId'],
  },
  plaidListItems: { cmd: 'plaid_list_items', args: [] },
  plaidSyncNow: { cmd: 'plaid_sync_now', args: ['itemId'] },
  plaidForceRefresh: { cmd: 'plaid_force_refresh', args: ['itemId'] },
  plaidDisconnectItem: { cmd: 'plaid_disconnect_item', args: ['itemId', 'mode'] },
  plaidListRemovedTransactions: { cmd: 'plaid_list_removed_transactions', args: ['budgetId'] },
  plaidKeepRemovedTransactions: { cmd: 'plaid_keep_removed_transactions', args: ['ids'] },
  plaidConfirmRemoveTransactions: {
    cmd: 'plaid_confirm_remove_transactions',
    args: ['budgetId', 'ids'],
  },
  plaidSandboxCreateTestItem: { cmd: 'plaid_sandbox_create_test_item', args: [] },
  plaidSandboxResetLogin: { cmd: 'plaid_sandbox_reset_login', args: ['itemId'] },
  plaidListPfcMappings: { cmd: 'plaid_list_pfc_mappings', args: ['budgetId'] },
  plaidSetPfcMapping: {
    cmd: 'plaid_set_pfc_mapping',
    args: ['pfcPrimary', 'pfcDetailed', 'categoryId'],
  },
  plaidDeletePfcMapping: { cmd: 'plaid_delete_pfc_mapping', args: ['pfcPrimary', 'pfcDetailed'] },
  plaidLearnPfcMapping: { cmd: 'plaid_learn_pfc_mapping', args: ['transactionId'] },
  plaidGetRecurringPreview: { cmd: 'plaid_get_recurring_preview', args: ['itemId'] },
  getRecurringBills: { cmd: 'get_recurring_bills', args: ['budgetId', 'daysAhead'] },
  openExternalHttpsUrl: { cmd: 'open_external_https_url', args: ['url'], returnsVoid: true },
  getSavingsGoals: {
    cmd: 'get_savings_goals',
    args: ['budgetId', 'includeArchived', 'month'],
    defaults: { includeArchived: false },
  },
  createSavingsGoal: { cmd: 'create_savings_goal', args: ['input'] },
  updateSavingsGoal: { cmd: 'update_savings_goal', args: ['goalId', 'input'] },
  archiveSavingsGoal: { cmd: 'archive_savings_goal', args: ['goalId', 'archived'] },
  deleteSavingsGoal: { cmd: 'delete_savings_goal', args: ['goalId'] },
  simplefinGetConfig: { cmd: 'simplefin_get_config', args: [] },
  simplefinSaveConfig: { cmd: 'simplefin_save_config', args: ['patch'] },
  simplefinConnectToken: { cmd: 'simplefin_connect_token', args: ['token', 'budgetId'] },
  simplefinReconnectToken: { cmd: 'simplefin_reconnect_token', args: ['connectionId', 'token'] },
  simplefinListConnections: { cmd: 'simplefin_list_connections', args: [] },
  simplefinListAccountMapping: {
    cmd: 'simplefin_list_account_mapping',
    args: ['connectionId', 'budgetId'],
  },
  simplefinConfirmAccountMapping: {
    cmd: 'simplefin_confirm_account_mapping',
    args: ['connectionId', 'decisions', 'budgetId'],
  },
  simplefinSyncNow: { cmd: 'simplefin_sync_now', args: ['connectionId'] },
  simplefinDisconnectConnection: {
    cmd: 'simplefin_disconnect_connection',
    args: ['connectionId', 'mode'],
  },
  simplefinOpenBridge: { cmd: 'simplefin_open_bridge', args: [], returnsVoid: true },
  getAppFlags: { cmd: 'get_app_flags', args: [] },
  setAppFlag: { cmd: 'set_app_flag', args: ['key', 'value'] },
  requestNotificationPermission: { cmd: 'request_notification_permission', args: [] },
  getNotificationPermission: { cmd: 'get_notification_permission', args: [] },
  updaterCheck: { cmd: 'updater_check', args: [] },
  updaterInstallAndRestart: { cmd: 'updater_install_and_restart', args: [] },
} as const satisfies Record<Exclude<keyof IpcBridge, CustomIpcMethod>, RouteSpec>;

type RouteImplementation = (...args: unknown[]) => Promise<unknown>;

function buildRoute(spec: RouteSpec): RouteImplementation {
  const { cmd, args, sources, defaults, returnsVoid } = spec;
  return async (...params: unknown[]) => {
    if (args.length === 0) {
      const result = await invoke(cmd);
      return returnsVoid ? undefined : result;
    }
    const payload: Record<string, unknown> = {};
    for (let i = 0; i < args.length; i += 1) {
      const source: RouteSource = sources?.[i] ?? [i];
      const [paramIndex, prop] = source;
      const raw = params[paramIndex];
      const value =
        prop === undefined
          ? raw
          : (raw as Record<string, unknown> | null | undefined)?.[prop];
      // Tauri commands take `Option<T>` for nullable payload keys, so absent values are sent as null.
      payload[args[i]] = value ?? defaults?.[args[i]] ?? null;
    }
    const result = await invoke(cmd, payload);
    return returnsVoid ? undefined : result;
  };
}

export function createTauriIpc(): IpcBridge {
  const routes: Record<string, RouteImplementation> = {};
  for (const [method, spec] of Object.entries(TAURI_COMMAND_ROUTES)) {
    routes[method] = buildRoute(spec);
  }

  const custom: Pick<IpcBridge, CustomIpcMethod> = {
    async aiChatSend(input: SendChatInput, onEvent: (ev: ChatEvent) => void): Promise<void> {
      const channel = new Channel<ChatEvent>();
      channel.onmessage = onEvent;
      await invoke('ai_chat_send', { input, onEvent: channel });
    },
    async onUpdaterProgress(callback: (progress: UpdateProgress) => void): Promise<() => void> {
      const { listen } = await import('@tauri-apps/api/event');
      return listen<UpdateProgress>('updater-progress', (event) => callback(event.payload));
    },
  };

  // Single isolated boundary cast: `TAURI_COMMAND_ROUTES` covers every `IpcBridge` method except
  // `CustomIpcMethod`, and `custom` is typed to provide exactly those methods.
  return { ...routes, ...custom } as unknown as IpcBridge;
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function formatIpcError(err: unknown): string {
  if (err instanceof Error) {
    return err.message;
  }
  if (typeof err === 'string') {
    return err;
  }
  if (err && typeof err === 'object' && 'message' in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

let singleton: IpcBridge | null = null;
let pending: Promise<IpcBridge> | null = null;

export async function getDefaultIpc(): Promise<IpcBridge> {
  if (singleton) {
    return singleton;
  }
  if (!pending) {
    pending = (async () => {
      if (isTauriRuntime()) {
        singleton = createTauriIpc();
      } else {
        const { MockIpc } = await import('./mockIpc');
        singleton = new MockIpc();
      }
      return singleton;
    })();
  }
  return pending;
}
