import type { PlaidItemView, PlaidLinkSessionStatus, PlaidSyncSummary } from '../../types';
import { isoDaysFromNow } from './common';

export interface MockPlaidAccountInternal {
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

export interface MockPlaidItemInternal {
  itemId: string;
  environment: string;
  institutionId: string;
  institutionName: string;
  status: PlaidItemView['status'];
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

export interface MockLinkSessionInternal {
  sessionId: string;
  kind: 'new' | 'update';
  status: PlaidLinkSessionStatus['status'];
  statusMessage: string | null;
  expiresAt: string;
  hostedLinkUrl: string;
  targetItemId: string | null;
  polls: number;
  createdItemId: string | null;
  accountsSnapshot: MockPlaidAccountInternal[];
}

export interface MockPfcMapping {
  pfcPrimary: string;
  pfcDetailed: string;
  categoryId: string;
  source: string;
  updatedAt: string;
}

export function plaidAccountSeed(
  seed: Pick<MockPlaidAccountInternal, 'plaidAccountId' | 'name'> & Partial<MockPlaidAccountInternal>,
): MockPlaidAccountInternal {
  return {
    officialName: seed.name,
    mask: '0000',
    plaidType: 'depository',
    subtype: 'checking',
    currentBalanceMinor: 0,
    availableBalanceMinor: 0,
    isoCurrencyCode: 'USD',
    trackingMode: 'budget',
    linkedLocalAccountId: null,
    ...seed,
  };
}

export function mockPlaidAccounts(): MockPlaidAccountInternal[] {
  return [
    plaidAccountSeed({
      plaidAccountId: 'pa_mock_check',
      name: 'Platypus Everyday Checking',
      officialName: 'First Platypus Bank Everyday Checking',
      mask: '0000',
      subtype: 'checking',
      currentBalanceMinor: 245_000,
      availableBalanceMinor: 245_000,
    }),
    plaidAccountSeed({
      plaidAccountId: 'pa_mock_cc',
      name: 'Platypus Rewards Credit Card',
      officialName: 'First Platypus Bank Rewards Visa',
      mask: '1111',
      plaidType: 'credit',
      subtype: 'credit card',
      currentBalanceMinor: -42_000,
      availableBalanceMinor: null,
    }),
  ];
}

export function plaidItemSeed(
  seed: Pick<MockPlaidItemInternal, 'itemId' | 'environment' | 'accounts'> & Partial<MockPlaidItemInternal>,
): MockPlaidItemInternal {
  return {
    institutionId: 'ins_109508',
    institutionName: 'First Platypus Bank (Mock)',
    status: 'active',
    consentExpirationTime: isoDaysFromNow(300),
    lastSyncAt: null,
    lastSuccessfulUpdate: null,
    transactionsUpdateStatus: 'NOT_READY',
    transactionsCursorSet: false,
    consecutiveErrors: 0,
    lastErrorCode: null,
    lastErrorMessage: null,
    lastSyncSummary: null,
    removed: false,
    pendingRemovals: [],
    syncCount: 0,
    ...seed,
  };
}

export function plaidLinkSessionSeed(
  seed: Pick<MockLinkSessionInternal, 'sessionId' | 'kind' | 'hostedLinkUrl' | 'accountsSnapshot'> &
    Partial<MockLinkSessionInternal>,
): MockLinkSessionInternal {
  return {
    status: 'waiting',
    statusMessage:
      seed.kind === 'new'
        ? 'Complete bank sign-in in the browser window that just opened.'
        : 'Re-authenticate your bank login in the browser.',
    expiresAt: new Date(Date.now() + 30 * 60_000).toISOString(),
    targetItemId: null,
    polls: 0,
    createdItemId: null,
    ...seed,
  };
}

export interface PlaidSyncSample {
  ext: string;
  payee: string;
  plaidAmount: number;
  primary: string;
  detailed: string;
}

/** Deterministic transaction samples emitted by a mock Plaid sync for one linked account. */
export function plaidSyncSamples(itemId: string, plaidAccountId: string, isCreditCard: boolean): PlaidSyncSample[] {
  const samples: PlaidSyncSample[] = [
    { ext: `${itemId}_coffee_${plaidAccountId}`, payee: 'Platypus Cafe', plaidAmount: 4.5, primary: 'FOOD_AND_DRINK', detailed: 'FOOD_AND_DRINK_COFFEE' },
    { ext: `${itemId}_groc_${plaidAccountId}`, payee: 'Green Valley Market', plaidAmount: 32.5, primary: 'FOOD_AND_DRINK', detailed: 'FOOD_AND_DRINK_GROCERIES' },
  ];
  if (!isCreditCard) {
    samples.push({ ext: `${itemId}_pay_${plaidAccountId}`, payee: 'Acme Payroll Deposit', plaidAmount: -1250, primary: 'INCOME', detailed: 'INCOME_WAGES' });
  }
  return samples;
}
