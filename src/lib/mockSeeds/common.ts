import type { Account, AccountType, Budget, TransactionRow } from '../../types';
import type { MockBudgetState } from '../mockEngine';
import { MockIpcError } from '../money';

/** Host surface shared by connector mock services (Plaid/SimpleFIN). */
export interface MockConnectorHostBase {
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

export function nowIso(): string {
  return new Date().toISOString();
}

export function isoDaysFromNow(days: number, baseMs: number = Date.now()): string {
  return new Date(baseMs + days * 86_400_000).toISOString();
}

export function findBudgetForMapping(
  host: Pick<MockConnectorHostBase, 'getBudget' | 'listBudgetsRaw'>,
  budgetId?: string | null,
): Budget {
  const b = budgetId ? host.getBudget(budgetId) : host.listBudgetsRaw()[0];
  if (!b) throw new MockIpcError('validation_error', 'create a budget before linking bank accounts');
  return b;
}

/** Sum of posted, non-deleted transactions for a local account. */
export function localBalanceMinor(state: MockBudgetState, accountId: string): number {
  return state.txns
    .filter((t) => t.accountId === accountId && t.sourceDeletedAt === null && t.pending === 0)
    .reduce((sum, t) => sum + t.amountMinor, 0);
}

export type TransactionRowSeed = Pick<
  TransactionRow,
  'id' | 'budgetId' | 'accountId' | 'postedDate' | 'amountMinor' | 'rawPayee' | 'source'
> &
  Partial<TransactionRow>;

const DEFAULT_TXN_ROW = {
  payeeId: null, memo: '', isCleared: 0, isReconciled: 0, pending: 0, isOpeningBalance: 0,
  externalId: null, pendingTransactionId: null, importHash: null, importBatchId: null, transferPairId: null,
  categoryId: null, plaidPfcPrimary: null, plaidPfcDetailed: null, userEditedFieldsJson: '{}',
  sourceDeletedAt: null, reviewStatus: 'ok', createdAt: '', updatedAt: '',
};

/** Declarative transaction row factory with the import/sync defaults. */
export function transactionRowSeed(seed: TransactionRowSeed): TransactionRow {
  const now = nowIso();
  return {
    ...DEFAULT_TXN_ROW,
    createdAt: now,
    updatedAt: now,
    normalizedPayee: seed.rawPayee.toLowerCase(),
    ...seed,
  };
}
