export type SecretBackend = 'keyring' | 'encrypted-file';

export interface AppHealth {
  version: string;
  dbPath: string;
  dbReady: boolean;
  secretBackend: SecretBackend;
  migrationCount: number;
  secretVaultLocked: boolean;
}

export interface Budget {
  id: string;
  name: string;
  currencyCode: string;
  createdAt: string;
  settingsJson: string;
  revision: number;
  epochMonth: string | null;
}

export interface SecretPutStatus {
  stored: boolean;
  last4: string;
}

export type AccountType =
  | 'checking'
  | 'savings'
  | 'cash'
  | 'credit_card'
  | 'loan'
  | 'other_asset';

export const ACCOUNT_TYPES: AccountType[] = [
  'checking',
  'savings',
  'cash',
  'credit_card',
  'loan',
  'other_asset',
];

export function accountTypeLabel(type: string): string {
  switch (type) {
    case 'checking':
      return 'Checking';
    case 'savings':
      return 'Savings';
    case 'cash':
      return 'Cash';
    case 'credit_card':
      return 'Credit Card';
    case 'loan':
      return 'Loan';
    case 'other_asset':
      return 'Other Asset';
    default:
      return type;
  }
}

export function isCashAccountType(type: string): boolean {
  return type === 'checking' || type === 'savings' || type === 'cash' || type === 'other_asset';
}

export interface Account {
  id: string;
  budgetId: string;
  type: AccountType;
  name: string;
  mask: string | null;
  currencyCode: string;
  startingBalanceMinor: number;
  startingBalanceDate: string;
  isClosed: number;
  includeInBudget: number;
  plaidAccountId: string | null;
  plaidItemId: string | null;
  plaidBalanceCurrentMinor: number | null;
  plaidBalanceUpdatedAt: string | null;
  sortOrder: number;
  createdAt: string;
  updatedAt: string;
}

export type AccountWithBalance = Account & { balanceMinor: number };

export interface CreateAccountInput {
  budgetId: string;
  type: AccountType;
  name: string;
  mask?: string | null;
  startingBalanceMinor?: number | null;
  startingBalanceDate?: string | null;
  includeInBudget?: boolean | null;
  sortOrder?: number | null;
}

export interface UpdateAccountInput {
  name?: string | null;
  mask?: string | null;
  isClosed?: boolean | null;
  includeInBudget?: boolean | null;
  sortOrder?: number | null;
  startingBalanceMinor?: number | null;
  startingBalanceDate?: string | null;
}

export interface CategoryGroup {
  id: string;
  budgetId: string;
  name: string;
  sortOrder: number;
  isArchived: number;
}

export interface Category {
  id: string;
  budgetId: string;
  groupId: string;
  name: string;
  isIncome: number;
  isCreditCardPayment: number;
  accountId: string | null;
  sortOrder: number;
  isArchived: number;
}

export interface CategoryTree {
  groups: CategoryGroup[];
  categories: Category[];
}

export interface CreateCategoryGroupInput {
  budgetId: string;
  name: string;
  sortOrder?: number | null;
}

export interface CreateCategoryInput {
  budgetId: string;
  groupId: string;
  name: string;
  isIncome?: boolean | null;
  sortOrder?: number | null;
}

export interface CategoryGroupPatch {
  name?: string | null;
  sortOrder?: number | null;
  isArchived?: boolean | null;
}

export interface CategoryPatch {
  name?: string | null;
  groupId?: string | null;
  sortOrder?: number | null;
  isArchived?: boolean | null;
}

export interface Payee {
  id: string;
  budgetId: string;
  displayName: string;
  normalizedName: string;
  defaultCategoryId: string | null;
}

export interface TransactionSplit {
  id: string;
  transactionId: string;
  categoryId: string | null;
  amountMinor: number;
  memo: string;
  sortOrder: number;
}

export interface TransactionRow {
  id: string;
  budgetId: string;
  accountId: string;
  postedDate: string;
  amountMinor: number;
  payeeId: string | null;
  rawPayee: string;
  normalizedPayee: string | null;
  memo: string;
  isCleared: number;
  isReconciled: number;
  pending: number;
  source: string;
  isOpeningBalance: number;
  externalId: string | null;
  pendingTransactionId: string | null;
  importHash: string | null;
  importBatchId: string | null;
  transferPairId: string | null;
  categoryId: string | null;
  plaidPfcPrimary: string | null;
  plaidPfcDetailed: string | null;
  userEditedFieldsJson: string;
  sourceDeletedAt: string | null;
  reviewStatus: string;
  suggestedCategoryId?: string | null;
  suggestedPayee?: string | null;
  aiConfidence?: number | null;
  aiDismissed?: number;
  aiSuggestedAt?: string | null;
  createdAt: string;
  updatedAt: string;
}

/** Flattened Rust `TransactionView` (TransactionRow fields via `#[serde(flatten)]`). */
export interface TransactionView extends TransactionRow {
  payeeName: string | null;
  accountName: string;
  accountType: string;
  categoryName: string | null;
  transferAccountId: string | null;
  transferAccountName: string | null;
  splits: TransactionSplit[];
}

export interface TransactionPage {
  items: TransactionView[];
  totalCount: number;
}

export interface TransactionFilter {
  accountId?: string | null;
  categoryId?: string | null;
  uncategorizedOnly?: boolean | null;
  reviewStatus?: string | null;
  source?: string | null;
  search?: string | null;
  month?: string | null;
  fromDate?: string | null;
  toDate?: string | null;
  isCleared?: boolean | null;
  limit?: number | null;
  offset?: number | null;
  includeOpening?: boolean | null;
}

export interface SplitInput {
  categoryId: string | null;
  amountMinor: number;
  memo?: string | null;
}

export interface CreateTransactionInput {
  budgetId: string;
  accountId: string;
  postedDate: string;
  amountMinor: number;
  payeeName?: string | null;
  payeeId?: string | null;
  memo?: string | null;
  categoryId?: string | null;
  isCleared?: boolean | null;
  source?: string | null;
  reviewStatus?: string | null;
  splits?: SplitInput[] | null;
}

export interface UpdateTransactionInput {
  postedDate?: string | null;
  amountMinor?: number | null;
  payeeName?: string | null;
  payeeId?: string | null;
  memo?: string | null;
  categoryId?: string | null;
  clearCategory?: boolean | null;
  isCleared?: boolean | null;
  reviewStatus?: string | null;
  splits?: SplitInput[] | null;
  clearSplits?: boolean | null;
}

export interface CreateTransferInput {
  budgetId: string;
  fromAccountId: string;
  toAccountId: string;
  amountMinor: number;
  postedDate: string;
  memo?: string | null;
  categoryId?: string | null;
  isCleared?: boolean | null;
}

export interface TransferPairResult {
  fromLeg: TransactionRow;
  toLeg: TransactionRow;
}

export interface ReconcilePreview {
  accountId: string;
  statementDate: string;
  statementBalanceMinor: number;
  clearedBalanceMinor: number;
  workingBalanceMinor: number;
  differenceMinor: number;
  unclearedTransactions: TransactionRow[];
}

export interface ReconcileOutcome {
  completed: boolean;
  accountId: string;
  statementDate: string;
  statementBalanceMinor: number;
  clearedBalanceMinor: number;
  differenceMinor: number;
  reconciledCount: number;
  adjustmentTransactionId: string | null;
}

export type OverspendingPolicy = 'subtract-from-next-month-to-budget' | 'rollover-negative';

export interface PolicyChange {
  month: string;
  policy: string;
}

export interface OverspendingPolicyInfo {
  overspendingPolicy: string;
  pendingOverspendingPolicy: string | null;
  pendingOverspendingPolicyMonth: string | null;
  policyChanges: PolicyChange[];
}

export interface CategoryMonthSummary {
  categoryId: string;
  name: string;
  groupId: string;
  groupName: string;
  isCreditCardPayment: boolean;
  accountId: string | null;
  isArchived: boolean;
  carryInMinor: number;
  budgetedMinor: number;
  activityMinor: number;
  availableMinor: number;
}

export interface GroupMonthSummary {
  groupId: string;
  name: string;
  sortOrder: number;
  isArchived: boolean;
  budgetedMinor: number;
  activityMinor: number;
  availableMinor: number;
  categories: CategoryMonthSummary[];
}

export interface BudgetMonthSummary {
  month: string;
  rtaMinor: number;
  heldMinor: number;
  cashInMinor: number;
  incomeMinor: number;
  budgetedTotalMinor: number;
  activityTotalMinor: number;
  overspentTotalMinor: number;
  availableTotalMinor: number;
  priorOverspendDeductionMinor: number;
  cashTotalMinor: number;
  overspendingPolicy: string;
  masterIdentityOk: boolean;
  uncategorizedActivityMinor: number;
  groups: GroupMonthSummary[];
  categories: CategoryMonthSummary[];
}

export interface AllocationAmountInput {
  categoryId: string;
  amountMinor: number;
}

export type AssignStrategy = 'underfunded' | 'equal_split' | 'explicit';
export type QuickFillMode = 'prior_month_budgeted' | 'underfunded' | 'trailing_3_month_average';

export interface CashFlowMonthPoint {
  month: string;
  incomeMinor: number;
  spendingMinor: number;
  netMinor: number;
}

export interface CategorySpendingRow {
  categoryId: string;
  categoryName: string;
  groupName: string;
  spentMinor: number; // Net spend (`-activityMinor`), negative when refunds exceed gross spend
  activityMinor: number;
  budgetedMinor: number;
}

export interface ChangeBatch {
  id: string;
  budgetId: string;
  description: string;
  source: string;
  inverseJson?: string;
  appliedAt: string;
  undoneAt: string | null;
  baseRevision: number;
  appliedRevision: number;
}

export interface UndoResult {
  undoneBatchId: string;
  budgetId: string;
  description: string;
  revision: number;
}

export type IpcErrorCode =
  | 'db_error'
  | 'validation_error'
  | 'not_found'
  | 'reconciled_locked'
  | 'undo_conflict';

export interface IpcErrorShape {
  code: IpcErrorCode | string;
  message: string;
}

// ---------------------------------------------------------------------------
// Milestone M2: CSV import, rules engine, exports/backups, and demo data.
// ---------------------------------------------------------------------------

export interface CsvMapping {
  presetId?: string | null;
  delimiter?: string | null;
  hasHeader?: boolean | null;
  headerRow?: number | null;
  date?: string | null;
  payee?: string | null;
  memo?: string | null;
  amount?: string | null;
  debit?: string | null;
  credit?: string | null;
  account?: string | null;
  dateFormat?: string | null;
  signConvention?: string | null;
}

export interface CsvPreset {
  id: string;
  name: string;
  description: string;
  mapping: CsvMapping;
}

export type CsvRowKind = 'new' | 'exact' | 'possible' | 'error';

export interface CsvRowPreview {
  rowIndex: number;
  date: string | null;
  payee: string;
  memo: string;
  balanceImpactMinor: number | null;
  amountMinor: number | null;
  kind: CsvRowKind;
  message: string | null;
  matchedTransactionId: string | null;
}

export interface CsvPreview {
  headers: string[];
  delimiter: string;
  headerRow: number;
  encoding: string;
  mapping: CsvMapping;
  dateFormat: string;
  signConvention: string;
  totalRows: number;
  newCount: number;
  exactCount: number;
  possibleCount: number;
  errorCount: number;
  rows: CsvRowPreview[];
}

export interface CommitCsvImportInput {
  accountId: string;
  path?: string | null;
  text?: string | null;
  mapping: CsvMapping;
  importPossibleDuplicates?: boolean | null;
  selectedRowIndices?: number[] | null;
  applyRules?: boolean | null;
  label?: string | null;
}

export interface CommitCsvImportResult {
  batchId: string;
  changeBatchId: string | null;
  budgetId: string;
  importedCount: number;
  skippedDuplicateCount: number;
  skippedExactCount: number;
  skippedPossibleCount: number;
  errorRowCount: number;
}

export interface ImportBatch {
  id: string;
  budgetId: string;
  sourceType: string;
  label: string;
  rowCount: number;
  importedCount: number;
  skippedDuplicateCount: number;
  status: 'committed' | 'rolled_back' | string;
  rollbackJson: string;
  mappingJson: string;
  changeBatchId: string | null;
  createdAt: string;
  rolledBackAt: string | null;
}

export interface SkippedRollbackRow {
  transactionId: string;
  postedDate: string;
  rawPayee: string;
  reason: string;
}

export interface ImportBatchRollbackReport {
  batchId: string;
  status: string;
  deletedCount: number;
  skippedCount: number;
  skipped: SkippedRollbackRow[];
  changeBatchId: string | null;
}

export interface RuleCondition {
  field: string;
  op: string;
  value: unknown;
  value2?: unknown;
}

export interface RuleConditions {
  match: 'all' | 'any' | string;
  conditions: RuleCondition[];
}

export interface RuleActions {
  category_id?: string | null;
  payee_name?: string | null;
  memo?: string | null;
  mark_cleared?: boolean | null;
}

export interface Rule {
  id: string;
  budgetId: string;
  priority: number;
  name: string;
  conditionsJson: string;
  actionsJson: string;
  enabled: number;
  source: string;
  hitCount: number;
  createdAt: string;
  updatedAt: string;
}

export interface CreateRuleInput {
  budgetId: string;
  name?: string | null;
  priority?: number | null;
  conditions: RuleConditions | Record<string, unknown>;
  actions: RuleActions | Record<string, unknown>;
  enabled?: boolean | null;
  source?: string | null;
}

export interface UpdateRuleInput {
  name?: string | null;
  priority?: number | null;
  conditions?: RuleConditions | Record<string, unknown> | null;
  actions?: RuleActions | Record<string, unknown> | null;
  enabled?: boolean | null;
}

export type RuleScopeKind = 'all_uncategorized' | 'all' | 'selected_ids';

export interface RuleScopeInput {
  scope: RuleScopeKind | string;
  transactionIds?: string[] | null;
}

export interface RuleChangePreview {
  transactionId: string;
  postedDate: string;
  rawPayee: string;
  amountMinor: number;
  accountId: string;
  accountName: string;
  beforeCategoryId: string | null;
  beforeCategoryName: string | null;
  afterCategoryId: string | null;
  afterCategoryName: string | null;
  afterPayeeName: string | null;
  afterMemo: string | null;
  afterIsCleared: boolean | null;
  ruleId: string;
  ruleName: string;
}

export interface RuleDryRunResult {
  matchedCount: number;
  proposedChanges: RuleChangePreview[];
  dryRunHash: string;
}

export interface RuleApplyResult {
  updatedCount: number;
  ruleHits: Record<string, number>;
  changeBatchId: string | null;
}

export interface MerchantMemoryRow {
  id: string;
  budgetId: string;
  normalizedPayee: string;
  categoryId: string;
  confirmedCount: number;
  lastUsedAt: string;
  createdAt: string;
}

export interface ExportResult {
  path: string;
  rowCount: number;
}

export interface ImportFullJsonPreview {
  formatVersion: number;
  sourceBudgetName: string;
  currencyCode: string;
  accountCount: number;
  categoryCount: number;
  transactionCount: number;
  splitCount: number;
  ruleCount: number;
}

export interface ImportFullJsonResult {
  budgetId: string;
  budgetName: string;
  accountCount: number;
  transactionCount: number;
}

export interface CreateBackupResult {
  path: string;
  sizeBytes: number;
  createdAt: string;
}

export interface BackupInspection {
  appVersion: string;
  createdAt: string;
  schemaVersion: number;
  budgetNames: string[];
  budgetCount: number;
  accountCount: number;
  transactionCount: number;
  categoryCount: number;
  earliestTxnDate: string | null;
  latestTxnDate: string | null;
  fileSizeBytes: number;
}

export interface RestoreResult {
  mode: string;
  preRestoreBackupPath: string;
  restoredBudgetNames: string[];
  restoredBudgetCount: number;
  restoredTransactionCount: number;
}

export interface RemoveDemoResult {
  removedCount: number;
  removedNames: string[];
}

export function isDemoBudget(budget: Pick<Budget, 'settingsJson'> | null | undefined): boolean {
  if (!budget) return false;
  try {
    const parsed: unknown = JSON.parse(budget.settingsJson);
    return (
      typeof parsed === 'object' &&
      parsed !== null &&
      (parsed as Record<string, unknown>).isDemo === true
    );
  } catch {
    return false;
  }
}

// ---------------------------------------------------------------------------
// M3: BYOK AI settings, providers, jobs, suggestions, and usage
// ---------------------------------------------------------------------------

export interface TransactionRowAiFields {
  suggestedCategoryId: string | null;
  suggestedPayee: string | null;
  aiConfidence: number | null;
  aiDismissed: number;
  aiSuggestedAt: string | null;
}

export type AiProviderKind = 'openai' | 'anthropic' | 'openai_compatible';

export interface AiSettings {
  enabled: boolean;
  localOnlyMode: boolean;
  categorizeEnabled: boolean;
  autoApplyEnabled: boolean;
  autoApplyThreshold: number;
  monthlyCostCapMicros: number | null;
  allowAmountRounding: boolean;
  defaultMaxConcurrencyCloud: number;
  defaultMaxConcurrencyLocal: number;
  defaultProviderId: string | null;
  defaultModel: string | null;
}

export interface AiSettingsPatch {
  enabled?: boolean;
  localOnlyMode?: boolean;
  categorizeEnabled?: boolean;
  autoApplyEnabled?: boolean;
  autoApplyThreshold?: number;
  monthlyCostCapMicros?: number | null;
  allowAmountRounding?: boolean;
  defaultMaxConcurrencyCloud?: number;
  defaultMaxConcurrencyLocal?: number;
  defaultProviderId?: string | null;
  defaultModel?: string | null;
}

export interface AiProviderView {
  id: string;
  kind: AiProviderKind;
  name: string;
  baseUrl: string;
  allowPrivateNetwork: boolean;
  contextWindow: number;
  authMode: AiAuthMode;
  hasKey: boolean;
  /** Whether a refresh token is stored in the OS secret store for automatic OAuth renewal. */
  hasRefreshToken?: boolean;
  /** Local CLI source that linked auto-refresh ('claude_code' | 'codex_cli'), if any. */
  oauthSource?: string | null;
  /** ISO timestamp of the stored access token's expiry, if known. */
  oauthExpiresAt?: string | null;
  /** Terminal auto-refresh failure (e.g. revoked/expired session); non-null locks AI readiness. */
  autoRefreshError?: string | null;
  keyLast4: string | null;
  capabilities: Record<string, unknown> | null;
  probedAt: string | null;
  createdAt: string;
  updatedAt: string;
}

export type AiAuthMode = 'api_key' | 'oauth';

export interface UpsertProviderInput {
  id?: string | null;
  kind: AiProviderKind;
  name: string;
  baseUrl?: string | null;
  allowPrivateNetwork?: boolean | null;
  contextWindow?: number | null;
  authMode?: AiAuthMode;
}

export interface AiReadiness {
  ready: boolean;
  hasCredential: boolean;
  activated: boolean;
  vaultLocked: boolean;
  providerId: string | null;
  providerName: string | null;
  providerKind: string | null;
  authMode: AiAuthMode | string;
  model: string | null;
  keyLast4: string | null;
  lastVerifiedAt: string | null;
  reason: string;
}

export interface ProactiveInsight {
  id: string;
  kind: 'goal' | 'spending' | 'bills' | 'review' | 'budget' | 'briefing' | string;
  severity: 'warning' | 'positive' | 'info' | string;
  title: string;
  body: string;
  metricLabel: string | null;
  actionKind: 'ask' | 'categorize' | string;
  prompt: string | null;
}

export interface ActivateAiProviderInput {
  providerId: string;
  model?: string | null;
  apiKey?: string | null;
}

export interface ApiKeyStatus {
  hasKey: boolean;
  keyLast4: string | null;
}

export interface ProbeOptions {
  runInferenceTest?: boolean;
}

export interface ProbeResult {
  reachable: boolean;
  modelsFound: string[];
  supportsStructuredOutput: boolean;
  supportsTools: boolean;
  supportsVision: boolean;
  latencyMs: number;
  detail: string;
}

export type AiRoutingTask = 'categorize' | 'merchant_clean' | 'budget_plan' | 'chat' | 'csv_map';

export interface AiRouteEntry {
  task: string;
  providerId: string | null;
  model: string | null;
  source: 'override' | 'default' | 'unrouted' | string;
}

export interface AiRoutingView {
  defaultProviderId: string | null;
  defaultModel: string | null;
  routes: AiRouteEntry[];
}

export interface PrivacyScopeView {
  providerId: string;
  excludedAccountIds: string[];
  includeRealMerchants: boolean;
  includeMemosCategorize: boolean;
  includeMemosChat: boolean;
  roundAmounts: boolean;
}

export interface PreviewEgressInput {
  providerId: string;
  model?: string | null;
  budgetId?: string | null;
  transactionIds?: string[] | null;
  limit?: number | null;
}

export interface EgressPreviewResult {
  endpoint: string;
  method: string;
  model: string;
  bodyJson: string;
  estimatedPromptTokens: number;
  estimatedCompletionTokens: number;
  estimatedCostMicros: number;
  includedTransactionCount: number;
  isLocal: boolean;
}

export interface CategorizeRunOptions {
  transactionIds?: string[] | null;
  limit?: number | null;
  batchSize?: number | null;
  lane?: 'interactive' | 'background' | null;
}

export interface AiJobRow {
  id: string;
  budgetId: string | null;
  kind: string;
  lane: 'interactive' | 'background' | string;
  status: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled' | string;
  payloadJson: string;
  resultJson: string | null;
  progressDone: number;
  progressTotal: number;
  attempts: number;
  maxAttempts: number;
  runAfter: string;
  lastError: string | null;
  cancelRequested: number;
  createdAt: string;
  updatedAt: string;
}

export interface AiSuggestionItem {
  id: string;
  budgetId: string;
  accountId: string;
  accountName: string;
  accountType: string;
  postedDate: string;
  amountMinor: number;
  rawPayee: string;
  payeeDisplay: string | null;
  memo: string;
  categoryId: string | null;
  currentCategoryName: string | null;
  suggestedCategoryId: string | null;
  suggestedCategoryName: string | null;
  suggestedPayee: string | null;
  aiConfidence: number | null;
  aiSuggestedAt: string | null;
  reviewStatus: string;
}

export interface AiReviewCounts {
  eligibleCount: number;
  suggestionCount: number;
  dismissedCount: number;
}

export interface AcceptSuggestionsInput {
  budgetId: string;
  transactionIds: string[];
  applyCleanedPayee?: boolean | null;
  categoryOverrides?: Record<string, string> | null;
}

export interface AcceptSuggestionsResult {
  acceptedCount: number;
  skippedCount: number;
  changeBatchId: string | null;
}

export interface UsageEventRow {
  id: string;
  providerId: string | null;
  model: string;
  task: string;
  promptTokens: number;
  completionTokens: number;
  estimatedCostMicros: number;
  itemCount: number;
  durationMs: number;
  status: string;
  isLocal: number;
  createdAt: string;
}

export interface AiUsageSummary {
  monthSpendMicros: number;
  monthlyCostCapMicros: number | null;
  recent: UsageEventRow[];
}

export interface ModelPrice {
  providerId: string;
  model: string;
  inputPerMillionMicros: number;
  outputPerMillionMicros: number;
  updatedAt: string;
}

// ---------------------------------------------------------------------------
// M4: AI budget planner, proposals, and conversational assistant
// ---------------------------------------------------------------------------

export type AiProposalKind = 'budget_plan' | 'recategorize' | 'allocation' | 'rule';
export type AiProposalStatus = 'pending' | 'applied' | 'rejected' | 'expired';

export interface AiProposalView {
  id: string;
  budgetId: string;
  kind: string;
  status: string;
  title: string;
  rationale: string;
  payload: Record<string, unknown>;
  previewDiff: Record<string, unknown>;
  baseRevision: number;
  appliedBatchId: string | null;
  source: string;
  expiresAt: string;
  createdAt: string;
  resolvedAt: string | null;
  isStale: boolean;
  batchUndone: boolean;
}

export interface AllocationItemInput {
  categoryId: string;
  budgetedMinor: number;
}

export interface BudgetPlanPreviewItem {
  categoryId: string;
  categoryName: string;
  groupName: string;
  currentBudgetedMinor: number;
  proposedBudgetedMinor: number;
  deltaMinor: number;
  trailingAverageMinor: number;
  reason: string;
}

export interface BudgetPlanPreview {
  proposalId: string;
  month: string;
  summary: string;
  rationale: string;
  model: string;
  poolMinor: number;
  reserveMinor: number;
  effectiveReserveMinor: number;
  currentBudgetedTotal: number;
  proposedTotal: number;
  resultingRtaMinor: number;
  monthsOfData: number;
  sanitizedCount: number;
  items: BudgetPlanPreviewItem[];
}

export interface GenerateBudgetPlanInput {
  budgetId: string;
  month: string;
  userNotes?: string | null;
  reserveMinor?: number | null;
}

export interface FitBudgetPlanInput {
  proposalId: string;
  items: AllocationItemInput[];
  reserveMinor?: number | null;
}

export interface CreateProposalInput {
  budgetId: string;
  kind: string;
  title: string;
  rationale: string;
  payload: Record<string, unknown>;
  previewDiff: Record<string, unknown>;
}

export interface BudgetCardCategory {
  categoryId: string;
  name: string;
  groupName: string;
  budgetedMinor: number;
  activityMinor: number;
  availableMinor: number;
}

export interface BudgetSummaryCardData {
  month: string;
  currencyCode: string;
  rtaMinor: number;
  heldMinor: number;
  incomeMinor: number;
  budgetedTotalMinor: number;
  activityTotalMinor: number;
  availableTotalMinor: number;
  cashTotalMinor: number;
  masterIdentityOk: boolean;
  overspent: BudgetCardCategory[];
  largestBudgeted: BudgetCardCategory[];
}

export interface MonthSpendPoint {
  month: string;
  spendMinor: number;
  budgetedMinor: number;
}

export interface CategorySpendSeriesItem {
  categoryId: string;
  categoryName: string;
  groupName: string;
  months: MonthSpendPoint[];
  totalSpendMinor: number;
  averageMonthlySpendMinor: number;
}

export interface CategorySpendingCardData {
  monthFrom: string;
  monthTo: string;
  categories: CategorySpendSeriesItem[];
}

export interface TxCardItem {
  id: string;
  date: string;
  payee: string;
  memo: string;
  amountMinor: number;
  accountName: string;
  categoryName: string;
}

export interface TransactionsCardData {
  query: string;
  totalCount: number;
  truncated: boolean;
  items: TxCardItem[];
}

export interface BillCardItem {
  payee: string;
  typicalAmountMinor: number;
  cadence: string;
  lastSeenDate: string;
  expectedNextDate: string;
  occurrences: number;
}

export interface UpcomingBillsCardData {
  daysAhead: number;
  bills: BillCardItem[];
}

export interface SimDeltaItem {
  categoryId: string;
  categoryName: string;
  currentBudgetedMinor: number;
  proposedBudgetedMinor: number;
  deltaMinor: number;
}

export interface SimulationCardData {
  month: string;
  currentRtaMinor: number;
  resultingRtaMinor: number;
  currentBudgetedTotalMinor: number;
  resultingBudgetedTotalMinor: number;
  deltas: SimDeltaItem[];
}

export type UiCard =
  | { kind: 'budget_summary'; data: BudgetSummaryCardData }
  | { kind: 'category_spending'; data: CategorySpendingCardData }
  | { kind: 'transactions'; data: TransactionsCardData }
  | { kind: 'upcoming_bills'; data: UpcomingBillsCardData }
  | { kind: 'simulation'; data: SimulationCardData }
  | { kind: 'proposal'; proposal: AiProposalView };

export interface ToolTraceEntry {
  name: string;
  summary: string;
  status: string;
}

export interface ChatMessageView {
  id: string;
  conversationId: string;
  role: string;
  content: string;
  cards: UiCard[];
  toolTrace: ToolTraceEntry[];
  promptTokens: number | null;
  completionTokens: number | null;
  createdAt: string;
}

export interface ChatConversationView {
  id: string;
  budgetId: string;
  title: string;
  createdAt: string;
  updatedAt: string;
}

export type ChatEvent =
  | { type: 'token'; requestId: string; delta: string }
  | { type: 'toolStart'; requestId: string; toolCallId: string; name: string; label: string }
  | { type: 'toolResult'; requestId: string; toolCallId: string; name: string; summary: string; card: UiCard | null }
  | { type: 'proposal'; requestId: string; proposal: AiProposalView }
  | { type: 'done'; requestId: string; messageId: string; promptTokens: number; completionTokens: number; estimatedCostMicros: number }
  | { type: 'error'; requestId: string; message: string };

export interface SendChatInput {
  budgetId: string;
  conversationId?: string | null;
  message: string;
  requestId: string;
}

// ---------------------------------------------------------------------------
// M5: Plaid bank sync, recurring bills, and savings goals
// ---------------------------------------------------------------------------

export type PlaidEnvironment = 'sandbox' | 'production';
export type PlaidTrackingMode = 'budget' | 'off_budget' | 'ignored';

export interface PlaidConfigView {
  environment: PlaidEnvironment | string;
  clientId: string | null;
  hasSecret: boolean;
  secretLast4: string | null;
  clientName: string;
  countryCodes: string[];
  daysRequested: number;
  autoSyncEnabled: boolean;
  syncIntervalMinutes: number;
  learnPfcMappings: boolean;
  autoAiOnSync: boolean;
  usePlaidRecurring: boolean;
  configured: boolean;
}

export interface PlaidConfigPatch {
  environment?: PlaidEnvironment | string | null;
  clientId?: string | null;
  clientName?: string | null;
  countryCodes?: string[] | null;
  daysRequested?: number | null;
  autoSyncEnabled?: boolean | null;
  syncIntervalMinutes?: number | null;
  learnPfcMappings?: boolean | null;
  autoAiOnSync?: boolean | null;
  usePlaidRecurring?: boolean | null;
}

export interface PlaidSecretStatus {
  hasSecret: boolean;
  last4: string | null;
}

export interface PlaidTestCredentialsResult {
  ok: boolean;
  institutionSampleCount: number;
  environment: string;
  requestId: string | null;
}

export interface PlaidStartLinkResult {
  sessionId: string;
  expiresAt: string;
  hostedLinkUrl: string;
}

export interface PlaidLinkSessionStatus {
  sessionId: string;
  kind: 'new' | 'update' | string;
  status: 'waiting' | 'completed' | 'cancelled' | 'exited' | 'expired' | string;
  statusMessage: string | null;
  expiresAt: string;
  items: PlaidLinkedItemDiscovery[];
}

export interface PlaidLinkedItemDiscovery {
  itemId: string;
  institutionName: string | null;
  accounts: PlaidAccountMappingRow[];
}

export interface PlaidAccountMappingRow {
  plaidAccountId: string;
  name: string | null;
  officialName: string | null;
  mask: string | null;
  plaidType: string;
  subtype: string | null;
  currentBalanceMinor: number | null;
  availableBalanceMinor: number | null;
  isoCurrencyCode: string | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
  localBalanceMinor: number | null;
  suggestedAction: 'link_existing' | 'create_new' | 'ignore' | string;
  suggestedLocalAccountId: string | null;
  suggestedAccountType: AccountType | string;
  suggestedTrackingMode: PlaidTrackingMode | string;
  duplicateWarning: boolean;
}

export interface PlaidMappingDecision {
  plaidAccountId: string;
  action: 'link_existing' | 'create_new' | 'ignore' | string;
  localAccountId?: string | null;
  accountType?: AccountType | string | null;
  trackingMode?: PlaidTrackingMode | string | null;
}

export interface PlaidAccountView {
  plaidAccountId: string;
  name: string | null;
  mask: string | null;
  plaidType: string;
  subtype: string | null;
  currentBalanceMinor: number | null;
  isoCurrencyCode: string | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
  localBalanceMinor: number | null;
}

export interface PlaidSyncSummary {
  itemId: string;
  addedCount: number;
  modifiedCount: number;
  removedCount: number;
  mergedPendingCount: number;
  tombstonedCount: number;
  skippedAccountCount: number;
  skippedCurrencyCount: number;
  possibleManualDuplicates: number;
  transactionsUpdateStatus: string;
  durationMs: number;
  alreadyInProgress: boolean;
  errorCode?: string | null;
  errorMessage?: string | null;
}

export interface PlaidItemView {
  itemId: string;
  environment: string;
  institutionId: string | null;
  institutionName: string | null;
  status: 'active' | 'needs_reauth' | 'removed' | string;
  consentExpirationTime: string | null;
  consentExpiresInDays: number | null;
  consentWarning: boolean;
  lastSyncAt: string | null;
  lastSuccessfulUpdate: string | null;
  transactionsUpdateStatus: string | null;
  transactionsCursorSet: boolean;
  consecutiveErrors: number;
  lastErrorCode: string | null;
  lastErrorMessage: string | null;
  linkedAccountCount: number;
  accounts: PlaidAccountView[];
  lastSyncSummary: PlaidSyncSummary | null;
}

export interface PlaidDisconnectResult {
  itemId: string;
  mode: 'keep_history' | 'delete_imported_history' | string;
  deletedTransactionCount: number;
  undoBatchId: string | null;
  warningIfPlaidRemoveFailed: string | null;
}

export interface RemovedTransactionView {
  id: string;
  budgetId: string;
  accountId: string;
  accountName: string;
  postedDate: string;
  amountMinor: number;
  payeeName: string;
  categoryName: string | null;
  source: string;
  pending: number;
  sourceDeletedAt: string | null;
}

export interface ConfirmRemoveResult {
  deletedTransactionCount: number;
  undoBatchId: string | null;
}

export interface PlaidSandboxItemResult {
  itemId: string;
  accounts: PlaidAccountMappingRow[];
}

export interface PfcMappingView {
  pfcPrimary: string;
  pfcDetailed: string;
  categoryId: string;
  categoryName: string | null;
  source: string;
  updatedAt: string;
}

export interface PfcSeenPairView {
  pfcPrimary: string;
  pfcDetailed: string;
  transactionCount: number;
  mappedCategoryId: string | null;
}

export interface PlaidPfcMappingsOverview {
  mappings: PfcMappingView[];
  seenPairs: PfcSeenPairView[];
}

export interface PlaidRecurringStreamView {
  name: string;
  kind: 'outflow' | 'inflow' | string;
  frequency: string | null;
  averageAmountMinor: number | null;
  lastDate: string | null;
  nextDate: string | null;
  isActive: boolean | null;
}

export interface PlaidRecurringPreview {
  itemId: string;
  note: string;
  streams: PlaidRecurringStreamView[];
}

export interface RecurringBill {
  payee: string;
  typicalAmountMinor: number;
  medianAmountMinor: number;
  cadence: string;
  lastSeenDate: string;
  expectedNextDate: string;
  occurrences: number;
}

export interface SavingsGoalView {
  id: string;
  budgetId: string;
  categoryId: string;
  categoryName: string;
  name: string;
  targetMinor: number;
  targetDate: string | null;
  isArchived: boolean;
  month: string;
  fundedMinor: number;
  remainingMinor: number;
  percentComplete: number;
  monthlyNeededMinor: number | null;
  monthsRemaining: number | null;
  overdue: boolean;
  avgMonthlySpendMinor: number;
  createdAt: string;
  updatedAt: string;
}

export interface CreateSavingsGoalInput {
  budgetId: string;
  name: string;
  categoryId: string;
  targetMinor: number;
  targetDate?: string | null;
}

export interface UpdateSavingsGoalInput {
  name?: string | null;
  categoryId?: string | null;
  targetMinor?: number | null;
  targetDate?: string | null;
  clearTargetDate?: boolean | null;
  isArchived?: boolean | null;
}

export const APP_FLAG_KEYS = [
  'onboarding_completed',
  'minimize_to_tray_on_close',
  'notifications_enabled',
  'auto_check_updates',
] as const;

export type AppFlagKey = (typeof APP_FLAG_KEYS)[number];
export type AppFlags = Record<AppFlagKey, string>;

export interface UpdateCheckInfo {
  currentVersion: string;
  available: boolean;
  version: string | null;
  body: string | null;
  date: string | null;
}

export interface UpdateProgress {
  downloaded: number;
  contentLength: number | null;
}

export interface SimplefinConfigView {
  historyDays: number;
  includePending: boolean;
  autoSyncEnabled: boolean;
  syncIntervalMinutes: number;
}

export interface SimplefinConfigPatch {
  historyDays?: number | null;
  includePending?: boolean | null;
  autoSyncEnabled?: boolean | null;
  syncIntervalMinutes?: number | null;
}

export interface SimplefinConnectResult {
  connectionId: string;
  institutionName: string;
  accountCount: number;
}

export interface SimplefinAccountView {
  simplefinAccountId: string;
  name: string | null;
  institutionName: string | null;
  currency: string | null;
  balanceMinor: number | null;
  availableBalanceMinor: number | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
  localBalanceMinor: number | null;
}

export interface SimplefinConnectionView {
  connectionId: string;
  label: string;
  status: 'active' | 'needs_reauth' | 'error' | string;
  lastSyncAt: string | null;
  lastErrorCode: string | null;
  lastErrorMessage: string | null;
  consecutiveErrors: number;
  linkedAccountCount: number;
  accounts: SimplefinAccountView[];
  lastSyncSummary: SimplefinSyncSummary | null;
}

export interface SimplefinAccountMappingRow {
  simplefinAccountId: string;
  name: string | null;
  institutionName: string | null;
  currency: string | null;
  balanceMinor: number | null;
  availableBalanceMinor: number | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
  localBalanceMinor: number | null;
  suggestedAction: 'link_existing' | 'create_new' | 'ignore' | string;
  suggestedLocalAccountId: string | null;
  suggestedAccountType: AccountType | string;
  suggestedTrackingMode: string;
  duplicateWarning: boolean;
}

export interface SimplefinMappingDecision {
  simplefinAccountId: string;
  action: 'link_existing' | 'create_new' | 'ignore' | string;
  localAccountId?: string | null;
  accountType?: AccountType | string | null;
  trackingMode?: string | null;
}

export interface SimplefinSyncSummary {
  connectionId: string;
  addedCount: number;
  modifiedCount: number;
  mergedPendingCount: number;
  skippedAccountCount: number;
  skippedCurrencyCount: number;
  possibleManualDuplicates: number;
  status: string;
  durationMs: number;
  alreadyInProgress: boolean;
}

export interface SimplefinDisconnectResult {
  connectionId: string;
  mode: string;
  deletedTransactionCount: number;
  undoBatchId: string | null;
  note: string | null;
}
