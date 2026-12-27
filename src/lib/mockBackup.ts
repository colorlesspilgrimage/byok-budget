import type {
  Account,
  BackupInspection,
  Budget,
  Category,
  CategoryGroup,
  ExportResult,
  ImportFullJsonPreview,
  ImportFullJsonResult,
  Payee,
  Rule,
  TransactionRow,
  TransactionSplit,
} from '../types';
import type { MockBudgetState, MockAllocationRow, MockMonthRow } from './mockEngine';
import { emptyBudgetState } from './mockEngine';
import { MockIpcError, minorToDecimalString, monthsBetweenInclusive, toMonthYm } from './money';
import { mockDigestHex } from './mockRules';

function csvCell(v: string | number | null | undefined): string {
  const s = v === null || v === undefined ? '' : String(v);
  return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
}

function csvRows(rows: (string | number | null | undefined)[][]): string {
  return `${rows.map((r) => r.map(csvCell).join(',')).join('\r\n')}\r\n`;
}

export function exportTransactionsCsvText(
  s: MockBudgetState,
  budgetId: string,
): { content: string; rowCount: number } {
  const acctName = (id: string) => s.accounts.find((a) => a.id === id)?.name ?? '';
  const catName = (id: string | null) =>
    id ? (s.categories.find((c) => c.id === id)?.name ?? '') : '';
  const rows: (string | number | null)[][] = [
    ['account', 'date', 'payee', 'category', 'memo', 'cleared', 'amount', 'splits', 'transfer_id'],
  ];
  const txns = s.txns
    .filter((t) => t.budgetId === budgetId && t.sourceDeletedAt === null)
    .sort((a, b) => a.postedDate.localeCompare(b.postedDate) || a.id.localeCompare(b.id));
  for (const t of txns) {
    const splits = s.splits
      .filter((sp) => sp.transactionId === t.id)
      .sort((a, b) => a.sortOrder - b.sortOrder);
    const splitText = splits.map((sp) => `${catName(sp.categoryId)}: ${minorToDecimalString(sp.amountMinor)}`).join('; ');
    rows.push([
      acctName(t.accountId),
      t.postedDate,
      t.rawPayee,
      splits.length > 0 ? 'Split' : catName(t.categoryId),
      t.memo,
      t.isCleared === 1 ? 'true' : 'false',
      minorToDecimalString(t.amountMinor),
      splitText,
      t.transferPairId ?? '',
    ]);
  }
  return { content: csvRows(rows), rowCount: txns.length };
}

export function exportAllocationsCsvText(
  s: MockBudgetState,
  month?: string | null,
  endMonth?: string | null,
): { content: string; rowCount: number } {
  const rows: (string | number | null)[][] = [
    ['month', 'category_group', 'category', 'assigned', 'activity', 'available'],
  ];
  const months = month
    ? monthsBetweenInclusive(toMonthYm(month), toMonthYm(endMonth ?? month))
    : Array.from(new Set(s.months.map((m) => toMonthYm(m.month)))).sort();
  let rowCount = 0;
  for (const ym of months) {
    const catMonthIds = new Set<string>();
    for (const al of s.allocs) {
      if (toMonthYm(al.month) === ym) catMonthIds.add(al.categoryId);
    }
    for (const t of s.txns) {
      if (t.postedDate.startsWith(ym) && t.categoryId && t.sourceDeletedAt === null) {
        catMonthIds.add(t.categoryId);
      }
    }
    for (const cid of Array.from(catMonthIds).sort()) {
      const cat = s.categories.find((c) => c.id === cid);
      if (!cat || cat.isIncome === 1 || cat.isCreditCardPayment === 1) continue;
      const grp = s.groups.find((g) => g.id === cat.groupId);
      const assigned = s.allocs
        .filter((a) => a.categoryId === cid && toMonthYm(a.month) === ym)
        .reduce((sum, a) => sum + a.budgetedMinor, 0);
      const activity = -s.txns
        .filter((t) => t.categoryId === cid && t.postedDate.startsWith(ym) && t.sourceDeletedAt === null)
        .reduce((sum, t) => sum + t.amountMinor, 0);
      rows.push([ym, grp?.name ?? '', cat.name, minorToDecimalString(assigned), minorToDecimalString(activity), minorToDecimalString(assigned - activity)]);
      rowCount += 1;
    }
  }
  return { content: csvRows(rows), rowCount };
}

export function exportCategoriesCsvText(s: MockBudgetState): { content: string; rowCount: number } {
  const rows: (string | number | null)[][] = [
    ['group', 'name', 'is_income', 'is_credit_card_payment', 'is_archived', 'sort_order'],
  ];
  for (const c of s.categories.slice().sort((a, b) => a.sortOrder - b.sortOrder)) {
    rows.push([
      s.groups.find((g) => g.id === c.groupId)?.name ?? '',
      c.name,
      c.isIncome,
      c.isCreditCardPayment,
      c.isArchived,
      c.sortOrder,
    ]);
  }
  return { content: csvRows(rows), rowCount: s.categories.length };
}

interface FullJsonPayload {
  format_version: number;
  budget: { name: string; currency_code: string; settings_json: string; epoch_month: string | null };
  accounts: Account[];
  category_groups: CategoryGroup[];
  categories: Category[];
  payees: Payee[];
  transactions: TransactionRow[];
  splits: TransactionSplit[];
  months: MockMonthRow[];
  allocations: MockAllocationRow[];
  rules: Rule[];
}

export function exportFullJsonText(budget: Budget, s: MockBudgetState): { content: string; rowCount: number } {
  const payload: FullJsonPayload = {
    format_version: 1,
    budget: {
      name: budget.name,
      currency_code: budget.currencyCode,
      settings_json: budget.settingsJson,
      epoch_month: budget.epochMonth,
    },
    accounts: s.accounts,
    category_groups: s.groups,
    categories: s.categories,
    payees: s.payees,
    transactions: s.txns.filter((t) => t.sourceDeletedAt === null),
    splits: s.splits,
    months: s.months,
    allocations: s.allocs,
    rules: s.rules,
  };
  return { content: JSON.stringify(payload, null, 2), rowCount: payload.transactions.length };
}

function parseFullJson(content: string): FullJsonPayload {
  let obj: unknown;
  try {
    obj = JSON.parse(content);
  } catch {
    throw new MockIpcError('validation_error', 'file is not valid JSON');
  }
  const rec = obj as Partial<FullJsonPayload> | null;
  if (!rec || typeof rec !== 'object' || rec.format_version !== 1) {
    throw new MockIpcError('validation_error', 'unsupported JSON export format_version (expected 1)');
  }
  if (!rec.budget || typeof rec.budget.name !== 'string') {
    throw new MockIpcError('validation_error', 'JSON export is missing budget metadata');
  }
  return {
    ...(rec as FullJsonPayload),
    accounts: rec.accounts ?? [],
    category_groups: rec.category_groups ?? [],
    categories: rec.categories ?? [],
    payees: rec.payees ?? [],
    transactions: rec.transactions ?? [],
    splits: rec.splits ?? [],
    months: rec.months ?? [],
    allocations: rec.allocations ?? [],
    rules: rec.rules ?? [],
  };
}

export function previewFullJsonContent(content: string): ImportFullJsonPreview {
  const p = parseFullJson(content);
  return {
    formatVersion: 1,
    sourceBudgetName: p.budget.name,
    currencyCode: p.budget.currency_code,
    accountCount: p.accounts.length,
    categoryCount: p.categories.length,
    transactionCount: p.transactions.length,
    splitCount: p.splits.length,
    ruleCount: p.rules.length,
  };
}

export function buildImportedFullJsonState(
  content: string,
  newBudgetId: string,
  newName?: string,
): { budget: Budget; state: MockBudgetState } {
  const p = parseFullJson(content);
  const idMap = new Map<string, string>();
  let seq = 0;
  const remap = (old: string | null | undefined): string | null => {
    if (!old) return null;
    let next = idMap.get(old);
    if (!next) {
      seq += 1;
      next = `${newBudgetId}-imp-${seq}`;
      idMap.set(old, next);
    }
    return next;
  };
  const req = (old: string) => remap(old) as string;

  const state = emptyBudgetState();
  state.accounts = p.accounts.map((a) => ({ ...a, id: req(a.id), budgetId: newBudgetId }));
  state.groups = p.category_groups.map((g) => ({ ...g, id: req(g.id), budgetId: newBudgetId }));
  state.categories = p.categories.map((c) => ({
    ...c,
    id: req(c.id),
    budgetId: newBudgetId,
    groupId: req(c.groupId),
    accountId: remap(c.accountId),
  }));
  state.payees = p.payees.map((pay) => ({
    ...pay,
    id: req(pay.id),
    budgetId: newBudgetId,
    defaultCategoryId: remap(pay.defaultCategoryId),
  }));
  state.txns = p.transactions.map((t) => ({
    ...t,
    id: req(t.id),
    budgetId: newBudgetId,
    accountId: req(t.accountId),
    categoryId: remap(t.categoryId),
    payeeId: remap(t.payeeId),
    importBatchId: null,
  }));
  state.splits = p.splits.map((sp) => ({
    ...sp,
    id: req(sp.id),
    transactionId: req(sp.transactionId),
    categoryId: remap(sp.categoryId),
  }));
  state.months = p.months.map((m) => ({ ...m, id: `${newBudgetId}-${m.month}` }));
  state.allocs = p.allocations.map((al) => ({ ...al, categoryId: req(al.categoryId) }));
  const now = new Date().toISOString();
  state.rules = p.rules.map((r) => ({ ...r, id: req(r.id), budgetId: newBudgetId, createdAt: r.createdAt || now, updatedAt: now }));

  const budget: Budget = {
    id: newBudgetId,
    name: newName?.trim() || `${p.budget.name} (Imported)`,
    currencyCode: p.budget.currency_code,
    createdAt: now,
    settingsJson: p.budget.settings_json || '{"overspendingPolicy":"subtract-from-next-month-to-budget"}',
    revision: 0,
    epochMonth: p.budget.epoch_month,
  };
  return { budget, state };
}

export interface MockBackupFileEnvelope {
  kind: 'byok-mock-bbkp';
  magic: string;
  passphraseDigest: string;
  manifest: {
    app_version: string;
    created_at: string;
    schema_version: number;
    kdf: { algo: string; m_cost: number; t_cost: number; p_cost: number };
  };
  snapshots: {
    name: string;
    currencyCode: string;
    settingsJson: string;
    state: MockBudgetState;
  }[];
}

export const MIN_BACKUP_PASSPHRASE_CHARS = 12;

export function buildMockBackupEnvelope(
  budgets: Budget[],
  states: Map<string, MockBudgetState>,
  passphrase: string,
): { envelope: MockBackupFileEnvelope; sizeBytes: number } {
  if (passphrase.length < MIN_BACKUP_PASSPHRASE_CHARS) {
    throw new MockIpcError(
      'validation_error',
      `passphrase must be at least ${MIN_BACKUP_PASSPHRASE_CHARS} characters`,
    );
  }
  const snapshots = budgets.map((b) => {
    const s = states.get(b.id) ?? emptyBudgetState();
    return {
      name: b.name,
      currencyCode: b.currencyCode,
      settingsJson: b.settingsJson,
      state: structuredClone(s),
    };
  });
  const createdAt = new Date().toISOString();
  const envelope: MockBackupFileEnvelope = {
    kind: 'byok-mock-bbkp',
    magic: 'BBKP0001',
    passphraseDigest: mockDigestHex(passphrase),
    manifest: {
      app_version: '0.1.0 (browser mock)',
      created_at: createdAt,
      schema_version: 3,
      kdf: { algo: 'argon2id', m_cost: 19456, t_cost: 2, p_cost: 1 },
    },
    snapshots,
  };
  const text = JSON.stringify(envelope);
  return { envelope, sizeBytes: new TextEncoder().encode(text).length };
}

export function decryptMockBackupEnvelope(
  raw: string | undefined,
  passphrase: string,
): MockBackupFileEnvelope {
  if (!raw) throw new MockIpcError('not_found', 'encrypted backup file not found at the given path');
  let env: MockBackupFileEnvelope;
  try {
    env = JSON.parse(raw) as MockBackupFileEnvelope;
  } catch {
    throw new MockIpcError('validation_error', 'invalid backup header (not a BBKP0001 backup file)');
  }
  if (env.magic !== 'BBKP0001' || env.kind !== 'byok-mock-bbkp') {
    throw new MockIpcError('validation_error', 'invalid backup header (expected BBKP0001 magic)');
  }
  if (env.passphraseDigest !== mockDigestHex(passphrase)) {
    throw new MockIpcError(
      'validation_error',
      'decryption failed: wrong passphrase or tampered/corrupted backup data',
    );
  }
  return env;
}

export function inspectMockBackupEnvelope(env: MockBackupFileEnvelope, rawLen: number): BackupInspection {
  const dates = env.snapshots.flatMap((sn) =>
    sn.state.txns.filter((t) => t.sourceDeletedAt === null).map((t) => t.postedDate),
  ).sort();
  return {
    appVersion: env.manifest.app_version,
    createdAt: env.manifest.created_at,
    schemaVersion: env.manifest.schema_version,
    budgetNames: env.snapshots.map((s) => s.name),
    budgetCount: env.snapshots.length,
    accountCount: env.snapshots.reduce((n, s) => n + s.state.accounts.length, 0),
    transactionCount: env.snapshots.reduce(
      (n, s) => n + s.state.txns.filter((t) => t.sourceDeletedAt === null).length,
      0,
    ),
    categoryCount: env.snapshots.reduce((n, s) => n + s.state.categories.length, 0),
    earliestTxnDate: dates[0] ?? null,
    latestTxnDate: dates[dates.length - 1] ?? null,
    fileSizeBytes: rawLen,
  };
}

export function makeExportResult(path: string, rowCount: number): ExportResult {
  return { path, rowCount };
}

export function makeImportFullJsonResult(budget: Budget, state: MockBudgetState): ImportFullJsonResult {
  return {
    budgetId: budget.id,
    budgetName: budget.name,
    accountCount: state.accounts.length,
    transactionCount: state.txns.length,
  };
}


