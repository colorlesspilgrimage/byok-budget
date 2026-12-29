import type { IpcBridge } from './ipc';
import type {
  AccountType,
  PlaidAccountMappingRow,
  PlaidMappingDecision,
  SimplefinAccountMappingRow,
  SimplefinMappingDecision,
} from '../types';

export type BankMappingAction = 'link_existing' | 'create_new' | 'ignore';

export interface BankMappingRow {
  externalId: string;
  name: string | null;
  typeLabel: string | null;
  institutionName?: string | null;
  mask?: string | null;
  balanceMinor: number | null;
  currency?: string | null;
  trackingMode: string;
  linkedLocalAccountId: string | null;
  suggestedAction: BankMappingAction;
  suggestedLocalAccountId: string | null;
  suggestedAccountType: AccountType;
  suggestedTrackingMode: string;
  duplicateWarning: boolean;
}

export interface BankMappingDecision {
  externalId: string;
  action: BankMappingAction;
  localAccountId?: string | null;
  accountType?: AccountType | null;
  trackingMode?: string | null;
}

export interface BankMappingConfirmResult {
  /** Present when accounts were mapped but the initial sync needs attention. */
  errorMessage?: string;
  errorCode?: string | null;
}

export interface BankProviderAdapter {
  id: 'plaid' | 'simplefin';
  /** Human provider label used in modal copy. */
  label: string;
  /** Accessible dialog name / modal title prefix expected by existing UI tests. */
  dialogLabel: string;
  mappingDescription: string;
  mappingFootnote: string;
  listMapping(ipc: IpcBridge, connectionId: string, budgetId: string): Promise<BankMappingRow[]>;
  confirmMapping(
    ipc: IpcBridge,
    connectionId: string,
    decisions: BankMappingDecision[],
    budgetId: string,
  ): Promise<BankMappingConfirmResult>;
}

function mapPlaidRow(m: PlaidAccountMappingRow): BankMappingRow {
  return {
    externalId: m.plaidAccountId,
    name: m.name,
    typeLabel: m.subtype ?? m.plaidType,
    institutionName: null,
    mask: m.mask,
    balanceMinor: m.currentBalanceMinor,
    currency: m.isoCurrencyCode,
    trackingMode: m.trackingMode,
    linkedLocalAccountId: m.linkedLocalAccountId,
    suggestedAction: m.suggestedAction,
    suggestedLocalAccountId: m.suggestedLocalAccountId,
    suggestedAccountType: m.suggestedAccountType,
    suggestedTrackingMode: m.suggestedTrackingMode,
    duplicateWarning: m.duplicateWarning,
  };
}

function mapSimplefinRow(m: SimplefinAccountMappingRow): BankMappingRow {
  return {
    externalId: m.simplefinAccountId,
    name: m.name,
    typeLabel: m.institutionName,
    institutionName: m.institutionName,
    mask: null,
    balanceMinor: m.balanceMinor,
    currency: m.currency,
    trackingMode: m.trackingMode,
    linkedLocalAccountId: m.linkedLocalAccountId,
    suggestedAction: m.suggestedAction,
    suggestedLocalAccountId: m.suggestedLocalAccountId,
    suggestedAccountType: m.suggestedAccountType,
    suggestedTrackingMode: m.suggestedTrackingMode,
    duplicateWarning: m.duplicateWarning,
  };
}

export const plaidAdapter: BankProviderAdapter = {
  id: 'plaid',
  label: 'Plaid',
  dialogLabel: 'Map bank accounts',
  mappingDescription:
    'Choose which local accounts correspond to each bank account. Balances are asset-positive (credit card debt negative).',
  mappingFootnote:
    "New accounts start with a 0 opening balance and sync starting from Plaid's initial history window (set by Days requested). Partial-window differences are normal and can be reconciled later.",
  async listMapping(ipc, connectionId, budgetId) {
    const rows = await ipc.plaidListAccountMapping(connectionId, budgetId);
    return rows.map(mapPlaidRow);
  },
  async confirmMapping(ipc, connectionId, decisions, budgetId) {
    const payload: PlaidMappingDecision[] = decisions.map((d) => ({
      plaidAccountId: d.externalId,
      action: d.action,
      localAccountId: d.localAccountId ?? null,
      accountType: d.accountType ?? null,
      trackingMode: (d.trackingMode ?? null) as PlaidMappingDecision['trackingMode'],
    }));
    const summary = await ipc.plaidConfirmAccountMapping(connectionId, payload, budgetId);
    if (summary.errorMessage || summary.errorCode) {
      return {
        errorMessage: summary.errorMessage ?? 'Unknown sync error',
        errorCode: summary.errorCode ?? null,
      };
    }
    return {};
  },
};

export const simplefinAdapter: BankProviderAdapter = {
  id: 'simplefin',
  label: 'SimpleFIN',
  dialogLabel: 'Map SimpleFIN bank accounts',
  mappingDescription:
    'Choose which local accounts correspond to each SimpleFIN account. SimpleFIN is read-only; balances are asset-positive (credit card debt negative).',
  mappingFootnote:
    'New accounts start with a 0 opening balance and sync transactions from the SimpleFIN history window. SimpleFIN connections are read-only; you can disconnect at any time.',
  async listMapping(ipc, connectionId, budgetId) {
    const rows = await ipc.simplefinListAccountMapping(connectionId, budgetId);
    return rows.map(mapSimplefinRow);
  },
  async confirmMapping(ipc, connectionId, decisions, budgetId) {
    const payload: SimplefinMappingDecision[] = decisions.map((d) => ({
      simplefinAccountId: d.externalId,
      action: d.action,
      localAccountId: d.localAccountId ?? null,
      accountType: d.accountType ?? null,
      trackingMode: d.trackingMode ?? null,
    }));
    const summary = await ipc.simplefinConfirmAccountMapping(connectionId, payload, budgetId);
    if (summary.status !== 'ok') {
      let lastErrorMessage: string | null = null;
      try {
        const connections = await ipc.simplefinListConnections();
        const conn = connections.find((c) => c.connectionId === connectionId);
        lastErrorMessage = conn?.lastErrorMessage ?? null;
      } catch {
        lastErrorMessage = null;
      }
      return {
        errorMessage: lastErrorMessage ?? 'SimpleFIN sync needs attention',
        errorCode: summary.status,
      };
    }
    return {};
  },
};
