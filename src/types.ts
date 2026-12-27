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
  transferPairId: string | null;
  categoryId: string | null;
  plaidPfcPrimary: string | null;
  plaidPfcDetailed: string | null;
  userEditedFieldsJson: string;
  sourceDeletedAt: string | null;
  reviewStatus: string;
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
  spentMinor: number;
  activityMinor: number;
  budgetedMinor: number;
}

export interface ChangeBatch {
  id: string;
  budgetId: string;
  description: string;
  source: string;
  inverseJson: string;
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
