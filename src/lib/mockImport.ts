import type {
  Account,
  CommitCsvImportInput,
  CommitCsvImportResult,
  CsvMapping,
  CsvPreset,
  CsvPreview,
  CsvRowPreview,
  ImportBatch,
  ImportBatchRollbackReport,
  SkippedRollbackRow,
  TransactionRow,
} from '../types';
import type { MockBudgetState } from './mockEngine';
import { MockIpcError, normalizePayeeName, parseMoneyToMinor } from './money';
import { mockDigestHex, resolveImportCategory } from './mockRules';

export const MOCK_CSV_PRESETS: CsvPreset[] = [
  {
    id: 'chase_checking',
    name: 'Chase Checking',
    description: 'Date, Description, Amount (negative = withdrawal)',
    mapping: {
      presetId: 'chase_checking',
      date: 'Transaction Date',
      payee: 'Description',
      amount: 'Amount',
      memo: 'Memo',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_inflow',
    },
  },
  {
    id: 'chase_cc',
    name: 'Chase Credit Card',
    description: 'Transaction Date, Description, Amount (positive = purchase)',
    mapping: {
      presetId: 'chase_cc',
      date: 'Transaction Date',
      payee: 'Description',
      amount: 'Amount',
      memo: 'Memo',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_outflow',
    },
  },
  {
    id: 'amex',
    name: 'American Express',
    description: 'Date, Description, Amount (positive = charge)',
    mapping: {
      presetId: 'amex',
      date: 'Date',
      payee: 'Description',
      amount: 'Amount',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_outflow',
    },
  },
  {
    id: 'bofa',
    name: 'Bank of America',
    description: 'Date, Description, Amount (negative = debit)',
    mapping: {
      presetId: 'bofa',
      date: 'Date',
      payee: 'Description',
      amount: 'Amount',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_inflow',
    },
  },
  {
    id: 'capital_one',
    name: 'Capital One',
    description: 'Transaction Date, Description, Debit and Credit columns',
    mapping: {
      presetId: 'capital_one',
      date: 'Transaction Date',
      payee: 'Description',
      debit: 'Debit',
      credit: 'Credit',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_inflow',
    },
  },
  {
    id: 'wells_fargo',
    name: 'Wells Fargo',
    description: 'Date, Description, Amount (negative = withdrawal)',
    mapping: {
      presetId: 'wells_fargo',
      date: 'Date',
      payee: 'Description',
      amount: 'Amount',
      dateFormat: 'auto',
      signConvention: 'positive_is_inflow',
    },
  },
  {
    id: 'discover',
    name: 'Discover',
    description: 'Trans. Date, Description, Amount (positive = purchase)',
    mapping: {
      presetId: 'discover',
      date: 'Trans. Date',
      payee: 'Description',
      amount: 'Amount',
      dateFormat: 'MM/DD/YYYY',
      signConvention: 'positive_is_outflow',
    },
  },
  {
    id: 'ynab',
    name: 'YNAB / SimpleFIN',
    description: 'Date, Payee, Outflow, Inflow (also maps Debit/Credit)',
    mapping: {
      presetId: 'ynab',
      date: 'Date',
      payee: 'Payee',
      memo: 'Memo',
      debit: 'Outflow',
      credit: 'Inflow',
      dateFormat: 'auto',
      signConvention: 'positive_is_inflow',
    },
  },
  {
    id: 'generic',
    name: 'Generic CSV',
    description: 'Auto-detect headers, delimiter, date format, and signs',
    mapping: { presetId: 'generic', dateFormat: 'auto', signConvention: 'positive_is_inflow' },
  },
];

export function effectiveMapping(input: CsvMapping): CsvMapping {
  const preset = input.presetId
    ? MOCK_CSV_PRESETS.find((p) => p.id === input.presetId)
    : undefined;
  const base = preset?.mapping ?? {};
  const pick = <K extends keyof CsvMapping>(k: K): CsvMapping[K] =>
    input[k] !== undefined && input[k] !== null && input[k] !== '' ? input[k] : base[k];
  return {
    presetId: input.presetId ?? base.presetId ?? null,
    delimiter: pick('delimiter'),
    hasHeader: input.hasHeader ?? base.hasHeader ?? null,
    headerRow: input.headerRow ?? base.headerRow ?? null,
    date: pick('date'),
    payee: pick('payee'),
    memo: pick('memo'),
    amount: pick('amount'),
    debit: pick('debit'),
    credit: pick('credit'),
    account: input.account ?? base.account ?? null,
    dateFormat: pick('dateFormat') ?? 'auto',
    signConvention: pick('signConvention') ?? 'positive_is_inflow',
  };
}

export function sniffDelimiter(text: string): string {
  const candidates = [',', ';', '\t', '|'];
  const lines = text.split(/\r?\n/).filter((l) => l.trim().length > 0).slice(0, 10);
  let best = ',';
  let bestScore = -1;
  for (const c of candidates) {
    const counts = lines.map((l) => parseCsvLine(l, c).length).filter((n) => n > 1);
    if (counts.length === 0) continue;
    const consistent = counts.filter((n) => n === counts[0]).length;
    const score = consistent * 10 + (counts[0] ?? 0);
    if (score > bestScore) {
      bestScore = score;
      best = c;
    }
  }
  return best;
}

function parseCsvLine(line: string, delim: string): string[] {
  const out: string[] = [];
  let cur = '';
  let quoted = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (quoted) {
      if (ch === '"') {
        if (line[i + 1] === '"') {
          cur += '"';
          i++;
        } else {
          quoted = false;
        }
      } else {
        cur += ch;
      }
    } else if (ch === '"') {
      quoted = true;
    } else if (ch === delim) {
      out.push(cur);
      cur = '';
    } else {
      cur += ch;
    }
  }
  out.push(cur);
  return out;
}

function parseCsvRecords(text: string, delim: string): string[][] {
  // Handle multi-line quoted fields by accumulating lines until quotes balance.
  const rawLines = text.split(/\r?\n/);
  const records: string[][] = [];
  let buf = '';
  for (const line of rawLines) {
    buf = buf ? `${buf}\n${line}` : line;
    let q = 0;
    for (let i = 0; i < buf.length; i++) {
      if (buf[i] === '"') q++;
    }
    if (q % 2 === 0) {
      if (buf.trim().length > 0) records.push(parseCsvLine(buf, delim));
      buf = '';
    }
  }
  if (buf.trim().length > 0) records.push(parseCsvLine(buf, delim));
  return records;
}

function normHeader(h: string): string {
  return h.trim().toLowerCase().replace(/\s+/g, ' ');
}

function findHeader(headers: string[], names: string[]): string | null {
  for (const want of names) {
    const hit = headers.find((h) => normHeader(h) === want);
    if (hit) return hit;
  }
  return null;
}

function resolveColIndex(headers: string[], spec: string): number | null {
  if (/^\d+$/.test(spec.trim())) {
    const idx = Number(spec.trim());
    return idx >= 0 && idx < headers.length ? idx : null;
  }
  const exact = headers.findIndex((h) => normHeader(h) === normHeader(spec));
  return exact >= 0 ? exact : null;
}

export function parseCsvDate(raw: string, fmt: string): string | null {
  const s = raw.trim();
  if (!s) return null;
  const iso = /^(\d{4})-(\d{1,2})-(\d{1,2})$/.exec(s);
  const slash = /^(\d{1,2})[/-](\d{1,2})[/-](\d{4})$/.exec(s);
  const build = (y: number, m: number, d: number): string | null => {
    if (m < 1 || m > 12 || d < 1 || d > 31 || y < 1900 || y > 2200) return null;
    const dt = new Date(Date.UTC(y, m - 1, d));
    if (dt.getUTCFullYear() !== y || dt.getUTCMonth() !== m - 1 || dt.getUTCDate() !== d) return null;
    return `${String(y).padStart(4, '0')}-${String(m).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
  };
  const f = fmt.toUpperCase();
  if (iso && (f === 'AUTO' || f === 'YYYY-MM-DD')) {
    return build(Number(iso[1]), Number(iso[2]), Number(iso[3]));
  }
  if (slash) {
    const a = Number(slash[1]);
    const b = Number(slash[2]);
    const y = Number(slash[3]);
    if (f === 'MM/DD/YYYY') return build(y, a, b);
    if (f === 'DD/MM/YYYY') return build(y, b, a);
    if (f === 'AUTO') {
      if (a > 12 && b <= 12) return build(y, b, a);
      if (b > 12 && a <= 12) return build(y, a, b);
      // Ambiguous numeric date defaults to US MM/DD in auto mode only when no DD/MM evidence
      // (detectDateFormat disambiguates from the full column sample before this is called).
      return build(y, a, b);
    }
  }
  // Month name format e.g. "Jan 5, 2025" or "5 Jan 2025".
  if (f === 'AUTO' || f === 'MMM D, YYYY' || f === 'D MMM YYYY') {
    const months: Record<string, number> = {
      jan: 1, feb: 2, mar: 3, apr: 4, may: 5, jun: 6,
      jul: 7, aug: 8, sep: 9, oct: 10, nov: 11, dec: 12,
    };
    const m1 = /^([A-Za-z]{3,9})\s+(\d{1,2}),?\s+(\d{4})$/.exec(s);
    const m2 = /^(\d{1,2})\s+([A-Za-z]{3,9})\s+(\d{4})$/.exec(s);
    if (m1) return build(Number(m1[3]), months[m1[1].slice(0, 3).toLowerCase()] ?? 0, Number(m1[2]));
    if (m2) return build(Number(m2[3]), months[m2[2].slice(0, 3).toLowerCase()] ?? 0, Number(m1 ? 0 : m2[1]));
  }
  return null;
}

export function detectDateFormat(samples: string[]): string {
  const clean = samples.map((s) => s.trim()).filter(Boolean);
  if (clean.some((s) => /^\d{4}-\d{1,2}-\d{1,2}$/.test(s))) return 'YYYY-MM-DD';
  if (clean.some((s) => /[A-Za-z]/.test(s) && parseCsvDate(s, 'MMM D, YYYY'))) return 'MMM D, YYYY';
  let ddEvidence = false;
  for (const s of clean) {
    const m = /^(\d{1,2})[/-](\d{1,2})[/-]\d{4}$/.exec(s);
    if (m && Number(m[1]) > 12 && Number(m[2]) <= 12) ddEvidence = true;
  }
  return ddEvidence ? 'DD/MM/YYYY' : 'MM/DD/YYYY';
}

export function parseCsvAmount(raw: string): number | null {
  let s = raw.trim();
  if (!s) return null;
  s = s.replace(/\s+(CR|USD|EUR|GBP)$/i, '');
  let negExtra = false;
  if (s.endsWith('-')) {
    negExtra = true;
    s = s.slice(0, -1).trim();
  }
  const parsed = parseMoneyToMinor(s);
  if (parsed === null) return null;
  return negExtra ? (parsed > 0 ? -parsed : parsed) : parsed;
}

function levenshteinRatio(a: string, b: string): number {
  if (a === b) return 1;
  if (!a.length || !b.length) return 0;
  const dp: number[] = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    let prev = dp[0];
    dp[0] = i;
    for (let j = 1; j <= b.length; j++) {
      const tmp = dp[j];
      dp[j] = Math.min(dp[j] + 1, dp[j - 1] + 1, prev + (a[i - 1] === b[j - 1] ? 0 : 1));
      prev = tmp;
    }
  }
  const dist = dp[b.length];
  return 1 - dist / Math.max(a.length, b.length);
}

function payeeSimilar(a: string, b: string): boolean {
  return a.length > 0 && b.length > 0 && (a === b || levenshteinRatio(a, b) >= 0.85);
}

export function computeMockImportHash(accountId: string, date: string, amount: number, normPayee: string): string {
  return mockDigestHex(`${accountId}|${date}|${amount}|${normPayee}`);
}

export function previewCsvTextMock(
  text: string,
  accountId: string,
  mappingInput: CsvMapping,
  existing: TransactionRow[],
): CsvPreview {
  const cleanText = text.replace(/^\uFEFF/, '');
  if (!cleanText.trim()) {
    throw new MockIpcError('validation_error', 'CSV content is empty');
  }
  const mapping = effectiveMapping(mappingInput);
  const delimiter = mapping.delimiter && mapping.delimiter !== 'auto'
    ? mapping.delimiter === '\\t' ? '\t' : mapping.delimiter
    : sniffDelimiter(cleanText);

  const allRows = parseCsvRecords(cleanText, delimiter);
  if (allRows.length === 0) throw new MockIpcError('validation_error', 'CSV has no non-empty rows');

  let hasHeader = mapping.hasHeader ?? true;
  let headerRow = mapping.headerRow ?? 0;
  if (mapping.headerRow === undefined || mapping.headerRow === null) {
    if (hasHeader) {
      let bestRow = 0;
      let bestScore = -1;
      for (let i = 0; i < Math.min(10, allRows.length); i++) {
        const cells = allRows[i].map(normHeader);
        const score = cells.filter((c) =>
          ['date', 'transaction date', 'posted date', 'post date', 'booking date', 'trans. date',
            'description', 'payee', 'amount', 'debit', 'credit', 'outflow', 'inflow', 'memo'].includes(c),
        ).length;
        if (score > bestScore) {
          bestScore = score;
          bestRow = i;
        }
      }
      headerRow = bestRow;
      if (bestScore === 0) hasHeader = false;
    }
  }

  const headers = hasHeader
    ? allRows[headerRow].map((h, i) => (h.trim() ? h.trim() : `Column ${i + 1}`))
    : Array.from({ length: allRows[0].length }, (_, i) => `Column ${i + 1}`);
  const dataRows = allRows.slice(hasHeader ? headerRow + 1 : headerRow).filter((r) => r.some((c) => c.trim()));

  const dateCol = mapping.date
    ? headers[resolveColIndex(headers, mapping.date) ?? -1] ?? null
    : findHeader(headers, ['date', 'transaction date', 'posted date', 'post date', 'trans. date', 'trans date', 'booking date', 'value date']);
  if (!dateCol) {
    throw new MockIpcError('validation_error', 'could not find a date column; map a Date column in the mapping step');
  }
  const dateIdx = resolveColIndex(headers, dateCol) as number;

  const payeeCol = mapping.payee
    ? headers[resolveColIndex(headers, mapping.payee) ?? -1] ?? null
    : findHeader(headers, ['payee', 'description', 'merchant', 'payee/description', 'details', 'name', 'counterparty']);
  const memoCol = mapping.memo
    ? headers[resolveColIndex(headers, mapping.memo) ?? -1] ?? null
    : findHeader(headers, ['memo', 'notes', 'reference']);

  let amountCol = mapping.amount
    ? headers[resolveColIndex(headers, mapping.amount) ?? -1] ?? null
    : null;
  let debitCol = mapping.debit
    ? headers[resolveColIndex(headers, mapping.debit) ?? -1] ?? null
    : null;
  let creditCol = mapping.credit
    ? headers[resolveColIndex(headers, mapping.credit) ?? -1] ?? null
    : null;
  if (!amountCol && (!debitCol || !creditCol)) {
    debitCol = debitCol ?? findHeader(headers, ['debit', 'debit amount', 'outflow', 'withdrawal']);
    creditCol = creditCol ?? findHeader(headers, ['credit', 'credit amount', 'inflow', 'deposit']);
  }
  if (!amountCol && (!debitCol || !creditCol)) {
    amountCol = findHeader(headers, ['amount', 'transaction amount', 'amt', 'value']);
  }
  if (!amountCol && !(debitCol && creditCol)) {
    throw new MockIpcError('validation_error', 'could not find an Amount column or Debit + Credit columns');
  }

  const amountIdx = amountCol ? resolveColIndex(headers, amountCol) : null;
  const debitIdx = debitCol ? resolveColIndex(headers, debitCol) : null;
  const creditIdx = creditCol ? resolveColIndex(headers, creditCol) : null;
  const payeeIdx = payeeCol ? resolveColIndex(headers, payeeCol) : null;
  const memoIdx = memoCol ? resolveColIndex(headers, memoCol) : null;

  const dateSamples = dataRows.slice(0, 100).map((r) => r[dateIdx] ?? '');
  const fmtInput = (mapping.dateFormat ?? 'auto').toUpperCase();
  const dateFormat = fmtInput !== 'AUTO'
    ? (dataRows.length === 0 || dataRows.slice(0, 20).some((r) => parseCsvDate(r[dateIdx] ?? '', mapping.dateFormat ?? 'auto') !== null)
        ? (mapping.dateFormat as string)
        : detectDateFormat(dateSamples))
    : detectDateFormat(dateSamples);
  const signConvention = mapping.signConvention === 'positive_is_outflow' ? 'positive_is_outflow' : 'positive_is_inflow';

  const liveExisting = existing.filter((t) => t.accountId === accountId && t.sourceDeletedAt === null);
  const hashes = new Set(liveExisting.map((t) => t.importHash).filter((h): h is string => !!h));
  const seenInFile = new Set<string>();
  const earlierRows: { date: string; amount: number; normPayee: string; rowIndex: number }[] = [];

  const daysDiff = (a: string, b: string): number => {
    const ta = Date.parse(`${a}T00:00:00Z`);
    const tb = Date.parse(`${b}T00:00:00Z`);
    return Math.round(Math.abs(ta - tb) / 86_400_000);
  };

  const rows: CsvRowPreview[] = dataRows.map((row, rowIndex): CsvRowPreview => {
    const cell = (idx: number | null) => (idx !== null && idx !== undefined ? (row[idx] ?? '') : '');
    const dateIso = parseCsvDate(cell(dateIdx), dateFormat);
    const payeeRaw = cell(payeeIdx).trim();
    const memo = cell(memoIdx).trim();
    const effectivePayee = payeeRaw || memo;

    let amount: number | null = null;
    let amountErr: string | null = null;
    try {
      if (amountIdx !== null) {
        const v = parseCsvAmount(cell(amountIdx));
        if (v === null) amountErr = 'amount is empty or invalid';
        else amount = signConvention === 'positive_is_outflow' ? -v : v;
      } else {
        const dv = Math.abs(parseCsvAmount(cell(debitIdx)) ?? 0);
        const cv = Math.abs(parseCsvAmount(cell(creditIdx)) ?? 0);
        if (dv === 0 && cv === 0) amountErr = 'debit and credit amounts are both empty';
        else amount = cv - dv;
      }
    } catch {
      amountErr = 'amount is invalid';
    }

    const base = {
      rowIndex,
      date: dateIso,
      payee: effectivePayee,
      memo,
      balanceImpactMinor: amount,
      amountMinor: amount,
      matchedTransactionId: null as string | null,
    };
    if (!dateIso || amount === null) {
      return {
        ...base,
        kind: 'error' as const,
        message: !dateIso ? `invalid date '${cell(dateIdx)}'` : amountErr,
      };
    }
    const normPayee = normalizePayeeName(effectivePayee);
    const hash = computeMockImportHash(accountId, dateIso, amount, normPayee);
    if (hashes.has(hash)) {
      const match = liveExisting.find((t) => t.importHash === hash);
      return { ...base, kind: 'exact', message: 'Already imported (exact match)', matchedTransactionId: match?.id ?? null };
    }
    if (seenInFile.has(hash)) {
      return { ...base, kind: 'exact', message: 'Duplicate row within this CSV file', matchedTransactionId: null };
    }
    seenInFile.add(hash);

    const dbHit = liveExisting.find(
      (e) => Math.abs(e.amountMinor) === Math.abs(amount) && daysDiff(e.postedDate, dateIso) <= 3 && payeeSimilar(e.normalizedPayee ?? normalizePayeeName(e.rawPayee), normPayee),
    );
    const fileHit = !dbHit
      ? earlierRows.find(
          (e) => Math.abs(e.amount) === Math.abs(amount) && daysDiff(e.date, dateIso) <= 3 && payeeSimilar(e.normPayee, normPayee),
        )
      : undefined;
    if (dbHit || fileHit) {
      const out = {
        ...base,
        kind: 'possible' as const,
        message: dbHit ? 'Possible duplicate of existing transaction (±3 days)' : 'Possible duplicate of an earlier row in this file',
        matchedTransactionId: dbHit?.id ?? null,
      };
      earlierRows.push({ date: dateIso, amount, normPayee, rowIndex });
      return out;
    }
    earlierRows.push({ date: dateIso, amount, normPayee, rowIndex });
    return { ...base, kind: 'new' as const, message: null };
  });

  const count = (k: string) => rows.filter((r) => r.kind === k).length;
  return {
    headers,
    delimiter,
    headerRow,
    encoding: 'UTF-8',
    mapping: {
      ...mapping,
      delimiter,
      hasHeader,
      headerRow,
      date: dateCol,
      payee: payeeCol,
      memo: memoCol && memoCol !== payeeCol ? memoCol : null,
      amount: amountCol,
      debit: debitCol,
      credit: creditCol,
      dateFormat,
      signConvention,
    },
    dateFormat,
    signConvention,
    totalRows: rows.length,
    newCount: count('new'),
    exactCount: count('exact'),
    possibleCount: count('possible'),
    errorCount: count('error'),
    rows,
  };
}

function uid(prefix: string): string {
  const c = globalThis.crypto;
  if (c && 'randomUUID' in c) return `${prefix}-${c.randomUUID()}`;
  return `${prefix}-${Math.random().toString(36).slice(2)}`;
}

/** Commit already computed preview rows into state (caller wraps in runMutation for undo). */
export function commitCsvIntoState(
  s: MockBudgetState,
  account: Account,
  input: CommitCsvImportInput,
  preview: CsvPreview,
): { result: Omit<CommitCsvImportResult, 'changeBatchId'> } {
  const now = new Date().toISOString();
  const batchId = uid('impbatch');
  const label = input.label?.trim() || `CSV import (${preview.newCount} new)`;
  const selected = input.selectedRowIndices ? new Set(input.selectedRowIndices) : null;
  const applyRules = input.applyRules ?? true;

  let importedCount = 0;
  let skippedExact = 0;
  let skippedPossible = 0;
  let errorCount = 0;

  for (const row of preview.rows) {
    if (row.kind === 'error') {
      errorCount += 1;
      continue;
    }
    if (selected && !selected.has(row.rowIndex)) continue;
    if (row.kind === 'exact') {
      skippedExact += 1;
      continue;
    }
    if (row.kind === 'possible' && !(input.importPossibleDuplicates ?? false)) {
      skippedPossible += 1;
      continue;
    }
    if (row.date === null || row.amountMinor === null) continue;

    const normPayee = normalizePayeeName(row.payee);
    let payeeRow = row.payee ? s.payees.find((p) => p.normalizedName === normPayee) : undefined;
    if (row.payee && !payeeRow) {
      payeeRow = {
        id: uid('payee'),
        budgetId: account.budgetId,
        displayName: row.payee,
        normalizedName: normPayee,
        defaultCategoryId: null,
      };
      s.payees.push(payeeRow);
    }

    let categoryId: string | null = null;
    let categorizedByRuleOrMemory = false;
    if (applyRules) {
      const resolved = resolveImportCategory(s, row.payee, row.memo, row.amountMinor, account);
      categoryId = resolved.categoryId;
      categorizedByRuleOrMemory = resolved.matched;
    }
    if (!categoryId && account.includeInBudget === 1) {
      categoryId = s.categories.find((c) => c.name === 'Uncategorized' && c.isIncome === 0)?.id ?? null;
    }

    s.txns.push({
      id: uid('txn'),
      budgetId: account.budgetId,
      accountId: account.id,
      postedDate: row.date,
      amountMinor: row.amountMinor,
      payeeId: payeeRow?.id ?? null,
      rawPayee: payeeRow?.displayName ?? row.payee,
      normalizedPayee: payeeRow?.normalizedName ?? (normPayee || null),
      memo: row.memo,
      isCleared: 0,
      isReconciled: 0,
      pending: 0,
      source: 'csv',
      isOpeningBalance: 0,
      externalId: null,
      pendingTransactionId: null,
      importHash: computeMockImportHash(account.id, row.date, row.amountMinor, normPayee),
      importBatchId: batchId,
      transferPairId: null,
      categoryId,
      plaidPfcPrimary: null,
      plaidPfcDetailed: null,
      userEditedFieldsJson: '[]',
      sourceDeletedAt: null,
      reviewStatus: categorizedByRuleOrMemory || account.includeInBudget === 0 ? 'ok' : 'needs_review',
      createdAt: now,
      updatedAt: now,
    });
    importedCount += 1;
  }

  const batch: ImportBatch = {
    id: batchId,
    budgetId: account.budgetId,
    sourceType: 'csv',
    label,
    rowCount: preview.totalRows,
    importedCount,
    skippedDuplicateCount: skippedExact + skippedPossible,
    status: 'committed',
    rollbackJson: '[]',
    mappingJson: JSON.stringify(preview.mapping),
    changeBatchId: null,
    createdAt: now,
    rolledBackAt: null,
  };
  s.importBatches.push(batch);
  return {
    result: {
      batchId,
      budgetId: account.budgetId,
      importedCount,
      skippedDuplicateCount: skippedExact + skippedPossible,
      skippedExactCount: skippedExact,
      skippedPossibleCount: skippedPossible,
      errorRowCount: errorCount,
    },
  };
}

export function rollbackBatchInState(
  s: MockBudgetState,
  batchId: string,
): Omit<ImportBatchRollbackReport, 'changeBatchId'> {
  const batch = s.importBatches.find((b) => b.id === batchId);
  if (!batch) throw new MockIpcError('not_found', `import batch ${batchId} not found`);
  if (batch.status === 'rolled_back') {
    throw new MockIpcError('validation_error', 'import batch was already rolled back');
  }
  const rows = s.txns.filter((t) => t.importBatchId === batchId);
  const skipped: SkippedRollbackRow[] = [];
  let deletedCount = 0;
  const deleteIds = new Set<string>();
  for (const t of rows) {
    let edited = false;
    try {
      const parsed: unknown = JSON.parse(t.userEditedFieldsJson || '[]');
      edited = Array.isArray(parsed) ? parsed.length > 0 : parsed !== null && Object.keys(parsed as object).length > 0;
    } catch {
      edited = true;
    }
    const reason = t.isReconciled === 1
      ? 'reconciled transaction is protected from rollback'
      : edited
        ? 'edited by user after import'
        : t.sourceDeletedAt !== null
          ? 'already deleted'
          : null;
    if (reason) {
      skipped.push({ transactionId: t.id, postedDate: t.postedDate, rawPayee: t.rawPayee, reason });
    } else {
      deleteIds.add(t.id);
      deletedCount += 1;
    }
  }
  s.txns = s.txns.filter((t) => !deleteIds.has(t.id));
  s.splits = s.splits.filter((sp) => !deleteIds.has(sp.transactionId));
  const now = new Date().toISOString();
  batch.status = 'rolled_back';
  batch.rolledBackAt = now;
  const report = { batchId, status: 'rolled_back', deletedCount, skippedCount: skipped.length, skipped };
  batch.rollbackJson = JSON.stringify(report);
  return report;
}
