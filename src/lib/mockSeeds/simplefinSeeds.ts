import type { SimplefinConnectionView, SimplefinSyncSummary } from '../../types';
import { MockIpcError } from '../money';

export interface MockSimplefinAccountInternal {
  simplefinAccountId: string;
  name: string;
  institutionName: string;
  currency: string;
  balanceMinor: number;
  availableBalanceMinor: number | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
}

export interface MockSimplefinConnectionInternal {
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

export const MOCK_SIMPLEFIN_INSTITUTION = 'Mock SimpleFIN Credit Union';
export const MOCK_SIMPLEFIN_LABEL = 'SimpleFIN Bridge (Mock)';

export function simplefinAccountSeed(
  seed: Pick<MockSimplefinAccountInternal, 'simplefinAccountId' | 'name'> & Partial<MockSimplefinAccountInternal>,
): MockSimplefinAccountInternal {
  return {
    institutionName: MOCK_SIMPLEFIN_INSTITUTION,
    currency: 'USD',
    balanceMinor: 0,
    availableBalanceMinor: null,
    trackingMode: 'budget',
    linkedLocalAccountId: null,
    ...seed,
  };
}

export function mockSimplefinAccounts(): MockSimplefinAccountInternal[] {
  return [
    simplefinAccountSeed({ simplefinAccountId: 'sfin-acc-check', name: 'Checking', balanceMinor: 250_000, availableBalanceMinor: 250_000 }),
    simplefinAccountSeed({ simplefinAccountId: 'sfin-acc-sav', name: 'Savings', balanceMinor: 150_000, availableBalanceMinor: 150_000 }),
  ];
}

export function simplefinConnectionSeed(
  seed: Pick<MockSimplefinConnectionInternal, 'connectionId' | 'tokenLast4'> & {
    needsReauth?: boolean;
    accounts?: MockSimplefinAccountInternal[];
  } & Partial<MockSimplefinConnectionInternal>,
): MockSimplefinConnectionInternal {
  const { needsReauth = false, accounts, ...rest } = seed;
  return {
    label: MOCK_SIMPLEFIN_LABEL,
    status: needsReauth ? 'needs_reauth' : 'active',
    lastSyncAt: null,
    lastErrorCode: needsReauth ? 'con.auth' : null,
    lastErrorMessage: needsReauth ? 'Authentication required' : null,
    consecutiveErrors: needsReauth ? 1 : 0,
    accounts: accounts ?? mockSimplefinAccounts(),
    lastSyncSummary: null,
    ...rest,
  };
}

/** Validate a setup token and return the trimmed value; decoded contents are discarded. */
export function parseSimplefinSetupToken(token: string): string {
  const trimmed = token.trim();
  if (!trimmed) throw new MockIpcError('validation_error', 'SimpleFIN setup token must not be empty');
  if (trimmed.length < 4) throw new MockIpcError('validation_error', 'SimpleFIN setup token is too short');
  if (trimmed.includes('reauth-fail')) {
    throw new MockIpcError('validation_error', 'SimpleFIN Bridge rejected the setup token');
  }
  // Tokens are base64 claim URLs in the real protocol; accept any plausible string.
  try {
    atob(trimmed);
  } catch {
    // Not base64 — fine, mock accepts arbitrary plausible tokens.
  }
  return trimmed;
}

export interface SimplefinSyncSample {
  key: string;
  payee: string;
  amountMinor: number;
  categoryName: string | null;
}

export function simplefinSyncSamples(includePending: boolean): SimplefinSyncSample[] {
  const samples: SimplefinSyncSample[] = [
    { key: '1', payee: 'Grocery Market', amountMinor: -4250, categoryName: 'Groceries' },
    { key: '2', payee: 'Coffee Shop', amountMinor: -575, categoryName: 'Dining Out' },
    { key: '3', payee: 'Hardware Store', amountMinor: -1899, categoryName: null },
  ];
  if (includePending) {
    samples.push({ key: 'p1', payee: 'Pending Card Authorization', amountMinor: -1200, categoryName: null });
  }
  return samples;
}
