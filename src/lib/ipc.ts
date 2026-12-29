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

export class TauriIpc implements IpcBridge {
  getAppHealth(): Promise<AppHealth> {
    return invoke<AppHealth>('get_app_health');
  }

  listBudgets(): Promise<Budget[]> {
    return invoke<Budget[]>('list_budgets');
  }

  createBudget(name: string, currencyCode: string): Promise<Budget> {
    return invoke<Budget>('create_budget', { name, currencyCode });
  }

  secretPutStatus(label: string, secret: string): Promise<SecretPutStatus> {
    return invoke<SecretPutStatus>('secret_put_status', { label, secret });
  }

  secretHas(label: string): Promise<boolean> {
    return invoke<boolean>('secret_has', { label });
  }

  secretDelete(label: string): Promise<void> {
    return invoke<void>('secret_delete', { label });
  }

  unlockVault(passphrase: string): Promise<void> {
    return invoke<void>('unlock_vault', { passphrase });
  }

  listAccounts(budgetId: string): Promise<AccountWithBalance[]> {
    return invoke<AccountWithBalance[]>('list_accounts', { budgetId });
  }

  createAccount(input: CreateAccountInput): Promise<Account> {
    return invoke<Account>('create_account', { input });
  }

  updateAccount(accountId: string, input: UpdateAccountInput): Promise<Account> {
    return invoke<Account>('update_account', { accountId, input });
  }

  setAccountClosed(accountId: string, isClosed: boolean): Promise<Account> {
    return invoke<Account>('set_account_closed', { accountId, isClosed });
  }

  deleteAccount(accountId: string): Promise<void> {
    return invoke<void>('delete_account', { accountId });
  }

  listCategoryTree(budgetId: string): Promise<CategoryTree> {
    return invoke<CategoryTree>('list_category_tree', { budgetId });
  }

  createCategoryGroup(input: CreateCategoryGroupInput): Promise<CategoryGroup> {
    return invoke<CategoryGroup>('create_category_group', { input });
  }

  updateCategoryGroup(groupId: string, patch: CategoryGroupPatch): Promise<CategoryGroup> {
    return invoke<CategoryGroup>('update_category_group', {
      groupId,
      name: patch.name ?? null,
      sortOrder: patch.sortOrder ?? null,
      isArchived: patch.isArchived ?? null,
    });
  }

  createCategory(input: CreateCategoryInput): Promise<Category> {
    return invoke<Category>('create_category', { input });
  }

  updateCategory(categoryId: string, patch: CategoryPatch): Promise<Category> {
    return invoke<Category>('update_category', {
      categoryId,
      name: patch.name ?? null,
      groupId: patch.groupId ?? null,
      sortOrder: patch.sortOrder ?? null,
      isArchived: patch.isArchived ?? null,
    });
  }

  deleteCategory(categoryId: string): Promise<void> {
    return invoke<void>('delete_category', { categoryId });
  }

  listPayees(budgetId: string): Promise<Payee[]> {
    return invoke<Payee[]>('list_payees', { budgetId });
  }

  deletePayee(payeeId: string): Promise<void> {
    return invoke<void>('delete_payee', { payeeId });
  }

  listTransactions(budgetId: string, filter: TransactionFilter = {}): Promise<TransactionPage> {
    return invoke<TransactionPage>('list_transactions', { budgetId, filter });
  }

  createTransaction(input: CreateTransactionInput): Promise<TransactionRow> {
    return invoke<TransactionRow>('create_transaction', { input });
  }

  updateTransaction(
    transactionId: string,
    input: UpdateTransactionInput,
  ): Promise<TransactionRow> {
    return invoke<TransactionRow>('update_transaction', { transactionId, input });
  }

  deleteTransaction(transactionId: string): Promise<string[]> {
    return invoke<string[]>('delete_transaction', { transactionId });
  }

  setTransactionCleared(transactionId: string, isCleared: boolean): Promise<void> {
    return invoke<void>('set_transaction_cleared', { transactionId, isCleared });
  }

  createTransfer(input: CreateTransferInput): Promise<TransferPairResult> {
    return invoke<TransferPairResult>('create_transfer', { input });
  }

  getReconcilePreview(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
  ): Promise<ReconcilePreview> {
    return invoke<ReconcilePreview>('get_reconcile_preview', {
      accountId,
      statementDate,
      statementBalanceMinor,
    });
  }

  reconcileAccount(
    accountId: string,
    statementDate: string,
    statementBalanceMinor: number,
    createAdjustment: boolean,
  ): Promise<ReconcileOutcome> {
    return invoke<ReconcileOutcome>('reconcile_account', {
      accountId,
      statementDate,
      statementBalanceMinor,
      createAdjustment,
    });
  }

  unreconcileAccount(accountId: string, fromDate?: string | null): Promise<number> {
    return invoke<number>('unreconcile_account', { accountId, fromDate: fromDate ?? null });
  }

  unreconcileTransaction(transactionId: string): Promise<void> {
    return invoke<void>('unreconcile_transaction', { transactionId });
  }

  getBudgetMonth(budgetId: string, month: string): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('get_budget_month', { budgetId, month });
  }

  setAllocation(
    budgetId: string,
    month: string,
    categoryId: string,
    budgetedMinor: number,
  ): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('set_allocation', {
      budgetId,
      month,
      categoryId,
      budgetedMinor,
    });
  }

  moveBudgetMoney(
    budgetId: string,
    month: string,
    fromCategoryId: string | null,
    toCategoryId: string | null,
    amountMinor: number,
  ): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('move_budget_money', {
      budgetId,
      month,
      fromCategoryId,
      toCategoryId,
      amountMinor,
    });
  }

  assignReadyToAssign(
    budgetId: string,
    month: string,
    strategy: AssignStrategy,
    categoryIds?: string[] | null,
    amounts?: AllocationAmountInput[] | null,
  ): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('assign_ready_to_assign', {
      budgetId,
      month,
      strategy,
      categoryIds: categoryIds ?? null,
      amounts: amounts ?? null,
    });
  }

  holdForNextMonth(
    budgetId: string,
    month: string,
    amountMinor: number,
  ): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('hold_for_next_month', { budgetId, month, amountMinor });
  }

  setHold(budgetId: string, month: string, heldMinor: number): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('set_hold', { budgetId, month, heldMinor });
  }

  copyLastMonth(budgetId: string, month: string): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('copy_last_month', { budgetId, month });
  }

  quickFill(
    budgetId: string,
    month: string,
    mode: QuickFillMode,
    categoryIds?: string[] | null,
  ): Promise<BudgetMonthSummary> {
    return invoke<BudgetMonthSummary>('quick_fill', {
      budgetId,
      month,
      mode,
      categoryIds: categoryIds ?? null,
    });
  }

  setOverspendingPolicy(
    budgetId: string,
    policy: OverspendingPolicy,
    currentMonth?: string | null,
  ): Promise<OverspendingPolicyInfo> {
    return invoke<OverspendingPolicyInfo>('set_overspending_policy', {
      budgetId,
      policy,
      currentMonth: currentMonth ?? null,
    });
  }

  getOverspendingPolicy(budgetId: string): Promise<OverspendingPolicyInfo> {
    return invoke<OverspendingPolicyInfo>('get_overspending_policy', { budgetId });
  }

  getCashFlowReport(
    budgetId: string,
    endMonth: string,
    months: number,
  ): Promise<CashFlowMonthPoint[]> {
    return invoke<CashFlowMonthPoint[]>('get_cash_flow_report', { budgetId, endMonth, months });
  }

  getSpendingByCategory(budgetId: string, month: string): Promise<CategorySpendingRow[]> {
    return invoke<CategorySpendingRow[]>('get_spending_by_category', { budgetId, month });
  }

  listChangeBatches(budgetId: string, limit = 50): Promise<ChangeBatch[]> {
    return invoke<ChangeBatch[]>('list_change_batches', { budgetId, limit });
  }

  undoChangeBatch(budgetId: string, batchId?: string | null): Promise<UndoResult> {
    return invoke<UndoResult>('undo_change_batch', { budgetId, batchId: batchId ?? null });
  }

  getBudgetRevision(budgetId: string): Promise<number> {
    return invoke<number>('get_budget_revision', { budgetId });
  }
  // M2: CSV Import
  csvPresets(): Promise<CsvPreset[]> {
    return invoke<CsvPreset[]>('csv_presets');
  }
  previewCsvFile(path: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview> {
    return invoke<CsvPreview>('preview_csv_file', { path, accountId, mapping });
  }
  previewCsvText(text: string, accountId: string, mapping: CsvMapping): Promise<CsvPreview> {
    return invoke<CsvPreview>('preview_csv_text', { text, accountId, mapping });
  }
  commitCsvImport(input: CommitCsvImportInput): Promise<CommitCsvImportResult> {
    return invoke<CommitCsvImportResult>('commit_csv_import', { input });
  }
  rollbackImportBatch(batchId: string): Promise<ImportBatchRollbackReport> {
    return invoke<ImportBatchRollbackReport>('rollback_import_batch', { batchId });
  }
  listImportBatches(budgetId: string): Promise<ImportBatch[]> {
    return invoke<ImportBatch[]>('list_import_batches', { budgetId });
  }

  // M2: Rules & merchant memory
  listRules(budgetId: string): Promise<Rule[]> {
    return invoke<Rule[]>('list_rules', { budgetId });
  }
  createRule(input: CreateRuleInput): Promise<Rule> {
    return invoke<Rule>('create_rule', { input });
  }
  updateRule(ruleId: string, input: UpdateRuleInput): Promise<Rule> {
    return invoke<Rule>('update_rule', { ruleId, input });
  }
  deleteRule(ruleId: string): Promise<void> {
    return invoke<void>('delete_rule', { ruleId });
  }
  toggleRule(ruleId: string, enabled: boolean): Promise<Rule> {
    return invoke<Rule>('toggle_rule', { ruleId, enabled });
  }
  reorderRules(budgetId: string, orderedIds: string[]): Promise<Rule[]> {
    return invoke<Rule[]>('reorder_rules', { budgetId, orderedIds });
  }
  applyRulesDryRun(budgetId: string, scope: RuleScopeInput): Promise<RuleDryRunResult> {
    return invoke<RuleDryRunResult>('apply_rules_dry_run', { budgetId, scope });
  }
  applyRules(budgetId: string, scope: RuleScopeInput, dryRunHash?: string | null): Promise<RuleApplyResult> {
    return invoke<RuleApplyResult>('apply_rules', { budgetId, scope, dryRunHash: dryRunHash ?? null });
  }
  rememberMerchant(budgetId: string, rawPayee: string, categoryId: string): Promise<MerchantMemoryRow> {
    return invoke<MerchantMemoryRow>('remember_merchant', { budgetId, rawPayee, categoryId });
  }
  listMerchantMemory(budgetId: string): Promise<MerchantMemoryRow[]> {
    return invoke<MerchantMemoryRow[]>('list_merchant_memory', { budgetId });
  }
  createRuleFromTransaction(transactionId: string, categoryId?: string | null): Promise<Rule> {
    return invoke<Rule>('create_rule_from_transaction', { transactionId, categoryId: categoryId ?? null });
  }

  // M2: Export, backup/restore, JSON round-trip, demo
  exportTransactionsCsv(budgetId: string, path: string): Promise<ExportResult> {
    return invoke<ExportResult>('export_transactions_csv', { budgetId, path });
  }
  exportBudgetAllocationsCsv(budgetId: string, path: string, month?: string | null, endMonth?: string | null): Promise<ExportResult> {
    return invoke<ExportResult>('export_budget_allocations_csv', { budgetId, path, month: month ?? null, endMonth: endMonth ?? null });
  }
  exportCategoriesCsv(budgetId: string, path: string): Promise<ExportResult> {
    return invoke<ExportResult>('export_categories_csv', { budgetId, path });
  }
  exportFullJson(budgetId: string, path: string): Promise<ExportResult> {
    return invoke<ExportResult>('export_full_json', { budgetId, path });
  }
  importFullJsonPreview(path: string): Promise<ImportFullJsonPreview> {
    return invoke<ImportFullJsonPreview>('import_full_json_preview', { path });
  }
  importFullJson(path: string, newBudgetName?: string | null): Promise<ImportFullJsonResult> {
    return invoke<ImportFullJsonResult>('import_full_json', { path, newBudgetName: newBudgetName ?? null });
  }
  createEncryptedBackup(path: string, passphrase: string): Promise<CreateBackupResult> {
    return invoke<CreateBackupResult>('create_encrypted_backup', { path, passphrase });
  }
  inspectEncryptedBackup(path: string, passphrase: string): Promise<BackupInspection> {
    return invoke<BackupInspection>('inspect_encrypted_backup', { path, passphrase });
  }
  restoreEncryptedBackup(path: string, passphrase: string, mode?: string | null): Promise<RestoreResult> {
    return invoke<RestoreResult>('restore_encrypted_backup', { path, passphrase, mode: mode ?? null });
  }
  createDemoBudget(): Promise<Budget> {
    return invoke<Budget>('create_demo_budget');
  }
  removeDemoBudgets(): Promise<RemoveDemoResult> {
    return invoke<RemoveDemoResult>('remove_demo_budgets');
  }
  // M3: AI
  aiGetReadiness(): Promise<AiReadiness> {
    return invoke<AiReadiness>('ai_get_readiness');
  }
  aiActivateProvider(input: ActivateAiProviderInput): Promise<AiReadiness> {
    return invoke<AiReadiness>('ai_activate_provider', {
      providerId: input.providerId,
      model: input.model ?? null,
      apiKey: input.apiKey ?? null,
    });
  }
  aiImportLocalSubscription(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus> {
    return invoke<ApiKeyStatus>('ai_import_local_subscription', { source, providerId });
  }

  aiBrowserOauthLogin(source: 'claude_code' | 'codex_cli', providerId: string): Promise<ApiKeyStatus> {
    return invoke<ApiKeyStatus>('ai_browser_oauth_login', { source, providerId });
  }
  aiProactiveInsights(budgetId: string, month?: string | null): Promise<ProactiveInsight[]> {
    return invoke<ProactiveInsight[]>('ai_proactive_insights', { budgetId, month: month ?? null });
  }
  aiGetSettings(): Promise<AiSettings> {
    return invoke<AiSettings>('ai_get_settings');
  }
  aiUpdateSettings(patch: AiSettingsPatch): Promise<AiSettings> {
    return invoke<AiSettings>('ai_update_settings', { patch });
  }
  aiListProviders(): Promise<AiProviderView[]> {
    return invoke<AiProviderView[]>('ai_list_providers');
  }
  aiUpsertProvider(input: UpsertProviderInput): Promise<AiProviderView> {
    return invoke<AiProviderView>('ai_upsert_provider', { input });
  }
  aiDeleteProvider(providerId: string): Promise<void> {
    return invoke<void>('ai_delete_provider', { providerId });
  }
  aiSaveApiKey(providerId: string, apiKey: string): Promise<ApiKeyStatus> {
    return invoke<ApiKeyStatus>('ai_save_api_key', { providerId, apiKey });
  }
  aiClearApiKey(providerId: string): Promise<ApiKeyStatus> {
    return invoke<ApiKeyStatus>('ai_clear_api_key', { providerId });
  }
  aiProbeProvider(providerId: string, model?: string | null, opts?: ProbeOptions): Promise<ProbeResult> {
    return invoke<ProbeResult>('ai_probe_provider', { providerId, model: model ?? null, opts: opts ?? null });
  }
  aiGetRouting(): Promise<AiRoutingView> {
    return invoke<AiRoutingView>('ai_get_routing');
  }
  aiSetRouting(task: string, providerId?: string | null, model?: string | null): Promise<AiRoutingView> {
    return invoke<AiRoutingView>('ai_set_routing', { task, providerId: providerId ?? null, model: model ?? null });
  }
  aiGetPrivacyScopes(providerId: string): Promise<PrivacyScopeView> {
    return invoke<PrivacyScopeView>('ai_get_privacy_scopes', { providerId });
  }
  aiSetPrivacyScopes(scope: PrivacyScopeView): Promise<PrivacyScopeView> {
    return invoke<PrivacyScopeView>('ai_set_privacy_scopes', { scope });
  }
  aiGenerateBudgetPlan(input: GenerateBudgetPlanInput): Promise<BudgetPlanPreview> {
    return invoke<BudgetPlanPreview>('ai_generate_budget_plan', {
      budgetId: input.budgetId,
      month: input.month,
      userNotes: input.userNotes ?? null,
      reserveMinor: input.reserveMinor ?? null,
    });
  }
  aiFitBudgetPlanProposal(input: FitBudgetPlanInput): Promise<BudgetPlanPreview> {
    return invoke<BudgetPlanPreview>('ai_fit_budget_plan_proposal', {
      proposalId: input.proposalId,
      items: input.items,
      reserveMinor: input.reserveMinor ?? null,
    });
  }
  aiListProposals(budgetId: string, status?: string | null): Promise<AiProposalView[]> {
    return invoke<AiProposalView[]>('ai_list_proposals', { budgetId, status: status ?? null });
  }
  aiGetProposal(proposalId: string): Promise<AiProposalView> {
    return invoke<AiProposalView>('ai_get_proposal', { proposalId });
  }
  aiCreateProposal(input: CreateProposalInput): Promise<AiProposalView> {
    return invoke<AiProposalView>('ai_create_proposal', {
      budgetId: input.budgetId,
      kind: input.kind,
      title: input.title,
      rationale: input.rationale,
      payload: input.payload,
      previewDiff: input.previewDiff,
    });
  }
  aiApplyProposal(proposalId: string): Promise<AiProposalView> {
    return invoke<AiProposalView>('ai_apply_proposal', { proposalId });
  }
  aiRejectProposal(proposalId: string): Promise<AiProposalView> {
    return invoke<AiProposalView>('ai_reject_proposal', { proposalId });
  }
  aiRebaseProposal(proposalId: string): Promise<AiProposalView> {
    return invoke<AiProposalView>('ai_rebase_proposal', { proposalId });
  }
  async aiChatSend(input: SendChatInput, onEvent: (ev: ChatEvent) => void): Promise<void> {
    const channel = new Channel<ChatEvent>();
    channel.onmessage = onEvent;
    await invoke('ai_chat_send', { input, onEvent: channel });
  }
  aiChatCancel(requestId: string): Promise<void> {
    return invoke<void>('ai_chat_cancel', { requestId });
  }
  aiChatListConversations(budgetId: string): Promise<ChatConversationView[]> {
    return invoke<ChatConversationView[]>('ai_chat_list_conversations', { budgetId });
  }
  aiChatGetMessages(conversationId: string): Promise<ChatMessageView[]> {
    return invoke<ChatMessageView[]>('ai_chat_get_messages', { conversationId });
  }
  aiChatDeleteConversation(conversationId: string): Promise<void> {
    return invoke<void>('ai_chat_delete_conversation', { conversationId });
  }
  aiChatRenameConversation(conversationId: string, title: string): Promise<void> {
    return invoke<void>('ai_chat_rename_conversation', { conversationId, title });
  }
  aiPreviewEgress(input: PreviewEgressInput): Promise<EgressPreviewResult> {
    return invoke<EgressPreviewResult>('ai_preview_egress', { input });
  }
  aiEnqueueCategorizeJob(budgetId: string, options?: CategorizeRunOptions | null): Promise<AiJobRow> {
    return invoke<AiJobRow>('ai_enqueue_categorize_job', { budgetId, options: options ?? null });
  }
  aiListJobs(budgetId?: string | null, limit?: number | null): Promise<AiJobRow[]> {
    return invoke<AiJobRow[]>('ai_list_jobs', { budgetId: budgetId ?? null, limit: limit ?? null });
  }
  aiGetJob(jobId: string): Promise<AiJobRow> {
    return invoke<AiJobRow>('ai_get_job', { jobId });
  }
  aiCancelJob(jobId: string): Promise<AiJobRow> {
    return invoke<AiJobRow>('ai_cancel_job', { jobId });
  }
  aiListSuggestions(budgetId: string, limit?: number | null): Promise<AiSuggestionItem[]> {
    return invoke<AiSuggestionItem[]>('ai_list_suggestions', { budgetId, limit: limit ?? null });
  }
  aiReviewCounts(budgetId: string): Promise<AiReviewCounts> {
    return invoke<AiReviewCounts>('ai_review_counts', { budgetId });
  }
  aiAcceptSuggestions(input: AcceptSuggestionsInput): Promise<AcceptSuggestionsResult> {
    return invoke<AcceptSuggestionsResult>('ai_accept_suggestions', { input });
  }
  aiRejectSuggestions(budgetId: string, transactionIds: string[]): Promise<number> {
    return invoke<number>('ai_reject_suggestions', { budgetId, transactionIds });
  }
  aiResetDismissals(budgetId: string): Promise<number> {
    return invoke<number>('ai_reset_dismissals', { budgetId });
  }
  aiUsageSummary(): Promise<AiUsageSummary> {
    return invoke<AiUsageSummary>('ai_usage_summary');
  }
  aiListModelPrices(providerId?: string | null): Promise<ModelPrice[]> {
    return invoke<ModelPrice[]>('ai_list_model_prices', { providerId: providerId ?? null });
  }
  aiSetModelPrice(providerId: string, model: string, inputPerMillionMicros: number, outputPerMillionMicros: number): Promise<ModelPrice> {
    return invoke<ModelPrice>('ai_set_model_price', { providerId, model, inputPerMillionMicros, outputPerMillionMicros });
  }

  plaidGetConfig(): Promise<PlaidConfigView> {
    return invoke<PlaidConfigView>('plaid_get_config');
  }
  plaidSaveConfig(patch: PlaidConfigPatch): Promise<PlaidConfigView> {
    return invoke<PlaidConfigView>('plaid_save_config', { patch });
  }
  plaidSaveSecret(secret: string): Promise<PlaidSecretStatus> {
    return invoke<PlaidSecretStatus>('plaid_save_secret', { secret });
  }
  plaidClearSecret(): Promise<PlaidSecretStatus> {
    return invoke<PlaidSecretStatus>('plaid_clear_secret');
  }
  plaidTestCredentials(): Promise<PlaidTestCredentialsResult> {
    return invoke<PlaidTestCredentialsResult>('plaid_test_credentials');
  }
  plaidStartLink(): Promise<PlaidStartLinkResult> {
    return invoke<PlaidStartLinkResult>('plaid_start_link');
  }
  plaidGetLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> {
    return invoke<PlaidLinkSessionStatus>('plaid_get_link_session', { sessionId });
  }
  plaidCancelLinkSession(sessionId: string): Promise<PlaidLinkSessionStatus> {
    return invoke<PlaidLinkSessionStatus>('plaid_cancel_link_session', { sessionId });
  }
  plaidStartUpdateMode(itemId: string): Promise<PlaidStartLinkResult> {
    return invoke<PlaidStartLinkResult>('plaid_start_update_mode', { itemId });
  }
  plaidListAccountMapping(itemId: string, budgetId?: string | null): Promise<PlaidAccountMappingRow[]> {
    return invoke<PlaidAccountMappingRow[]>('plaid_list_account_mapping', { itemId, budgetId: budgetId ?? null });
  }
  plaidConfirmAccountMapping(itemId: string, decisions: PlaidMappingDecision[], budgetId?: string | null): Promise<PlaidSyncSummary> {
    return invoke<PlaidSyncSummary>('plaid_confirm_account_mapping', { itemId, decisions, budgetId: budgetId ?? null });
  }
  plaidListItems(): Promise<PlaidItemView[]> {
    return invoke<PlaidItemView[]>('plaid_list_items');
  }
  plaidSyncNow(itemId?: string | null): Promise<PlaidSyncSummary[]> {
    return invoke<PlaidSyncSummary[]>('plaid_sync_now', { itemId: itemId ?? null });
  }
  plaidForceRefresh(itemId: string): Promise<string> {
    return invoke<string>('plaid_force_refresh', { itemId });
  }
  plaidDisconnectItem(itemId: string, mode: string): Promise<PlaidDisconnectResult> {
    return invoke<PlaidDisconnectResult>('plaid_disconnect_item', { itemId, mode });
  }
  plaidListRemovedTransactions(budgetId: string): Promise<RemovedTransactionView[]> {
    return invoke<RemovedTransactionView[]>('plaid_list_removed_transactions', { budgetId });
  }
  plaidKeepRemovedTransactions(ids: string[]): Promise<number> {
    return invoke<number>('plaid_keep_removed_transactions', { ids });
  }
  plaidConfirmRemoveTransactions(budgetId: string, ids: string[]): Promise<ConfirmRemoveResult> {
    return invoke<ConfirmRemoveResult>('plaid_confirm_remove_transactions', { budgetId, ids });
  }
  plaidSandboxCreateTestItem(): Promise<PlaidSandboxItemResult> {
    return invoke<PlaidSandboxItemResult>('plaid_sandbox_create_test_item');
  }
  plaidSandboxResetLogin(itemId: string): Promise<void> {
    return invoke<void>('plaid_sandbox_reset_login', { itemId });
  }
  plaidListPfcMappings(budgetId: string): Promise<PlaidPfcMappingsOverview> {
    return invoke<PlaidPfcMappingsOverview>('plaid_list_pfc_mappings', { budgetId });
  }
  plaidSetPfcMapping(pfcPrimary: string, pfcDetailed: string | null, categoryId: string): Promise<void> {
    return invoke<void>('plaid_set_pfc_mapping', { pfcPrimary, pfcDetailed, categoryId });
  }
  plaidDeletePfcMapping(pfcPrimary: string, pfcDetailed: string | null): Promise<void> {
    return invoke<void>('plaid_delete_pfc_mapping', { pfcPrimary, pfcDetailed });
  }
  plaidLearnPfcMapping(transactionId: string): Promise<boolean> {
    return invoke<boolean>('plaid_learn_pfc_mapping', { transactionId });
  }
  plaidGetRecurringPreview(itemId: string): Promise<PlaidRecurringPreview> {
    return invoke<PlaidRecurringPreview>('plaid_get_recurring_preview', { itemId });
  }
  getRecurringBills(budgetId: string, daysAhead?: number | null): Promise<RecurringBill[]> {
    return invoke<RecurringBill[]>('get_recurring_bills', { budgetId, daysAhead: daysAhead ?? null });
  }
  openExternalHttpsUrl(url: string): Promise<void> {
    return invoke<unknown>('open_external_https_url', { url }).then(() => undefined);
  }
  getSavingsGoals(budgetId: string, includeArchived = false, month?: string | null): Promise<SavingsGoalView[]> {
    return invoke<SavingsGoalView[]>('get_savings_goals', { budgetId, includeArchived, month: month ?? null });
  }
  createSavingsGoal(input: CreateSavingsGoalInput): Promise<SavingsGoalView> {
    return invoke<SavingsGoalView>('create_savings_goal', { input });
  }
  updateSavingsGoal(goalId: string, input: UpdateSavingsGoalInput): Promise<SavingsGoalView> {
    return invoke<SavingsGoalView>('update_savings_goal', { goalId, input });
  }
  archiveSavingsGoal(goalId: string, archived: boolean): Promise<SavingsGoalView> {
    return invoke<SavingsGoalView>('archive_savings_goal', { goalId, archived });
  }
  deleteSavingsGoal(goalId: string): Promise<void> {
    return invoke<void>('delete_savings_goal', { goalId });
  }

  simplefinGetConfig(): Promise<SimplefinConfigView> {
    return invoke<SimplefinConfigView>('simplefin_get_config');
  }
  simplefinSaveConfig(patch: SimplefinConfigPatch): Promise<SimplefinConfigView> {
    return invoke<SimplefinConfigView>('simplefin_save_config', { patch });
  }
  simplefinConnectToken(token: string, budgetId?: string | null): Promise<SimplefinConnectResult> {
    return invoke<SimplefinConnectResult>('simplefin_connect_token', { token, budgetId: budgetId ?? null });
  }
  simplefinReconnectToken(connectionId: string, token: string): Promise<SimplefinSyncSummary> {
    return invoke<SimplefinSyncSummary>('simplefin_reconnect_token', { connectionId, token });
  }
  simplefinListConnections(): Promise<SimplefinConnectionView[]> {
    return invoke<SimplefinConnectionView[]>('simplefin_list_connections');
  }
  simplefinListAccountMapping(connectionId: string, budgetId?: string | null): Promise<SimplefinAccountMappingRow[]> {
    return invoke<SimplefinAccountMappingRow[]>('simplefin_list_account_mapping', {
      connectionId,
      budgetId: budgetId ?? null,
    });
  }
  simplefinConfirmAccountMapping(
    connectionId: string,
    decisions: SimplefinMappingDecision[],
    budgetId?: string | null,
  ): Promise<SimplefinSyncSummary> {
    return invoke<SimplefinSyncSummary>('simplefin_confirm_account_mapping', {
      connectionId,
      decisions,
      budgetId: budgetId ?? null,
    });
  }
  simplefinSyncNow(connectionId?: string | null): Promise<SimplefinSyncSummary[]> {
    return invoke<SimplefinSyncSummary[]>('simplefin_sync_now', { connectionId: connectionId ?? null });
  }
  simplefinDisconnectConnection(connectionId: string, mode: string): Promise<SimplefinDisconnectResult> {
    return invoke<SimplefinDisconnectResult>('simplefin_disconnect_connection', { connectionId, mode });
  }
  simplefinOpenBridge(): Promise<void> {
    return invoke<unknown>('simplefin_open_bridge').then(() => undefined);
  }

  getAppFlags(): Promise<AppFlags> {
    return invoke<AppFlags>('get_app_flags');
  }

  setAppFlag(key: AppFlagKey | string, value: string): Promise<AppFlags> {
    return invoke<AppFlags>('set_app_flag', { key, value });
  }

  requestNotificationPermission(): Promise<string> {
    return invoke<string>('request_notification_permission');
  }

  getNotificationPermission(): Promise<string> {
    return invoke<string>('get_notification_permission');
  }

  updaterCheck(): Promise<UpdateCheckInfo> {
    return invoke<UpdateCheckInfo>('updater_check');
  }

  updaterInstallAndRestart(): Promise<void> {
    return invoke<void>('updater_install_and_restart');
  }

  async onUpdaterProgress(callback: (progress: UpdateProgress) => void): Promise<() => void> {
    const { listen } = await import('@tauri-apps/api/event');
    return listen<UpdateProgress>('updater-progress', (event) => callback(event.payload));
  }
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
        singleton = new TauriIpc();
      } else {
        const { MockIpc } = await import('./mockIpc');
        singleton = new MockIpc();
      }
      return singleton;
    })();
  }
  return pending;
}
