import type {
  Account,
  CreateRuleInput,
  MerchantMemoryRow,
  Rule,
  RuleActions,
  RuleChangePreview,
  RuleCondition,
  RuleConditions,
  RuleDryRunResult,
  RuleScopeInput,
  UpdateRuleInput,
} from '../types';
import { isCashAccountType } from '../types';
import type { MockBudgetState } from './mockEngine';
import { MockIpcError, normalizePayeeName, parseMoneyToMinor } from './money';

const CONDITION_FIELDS = ['payee', 'raw_payee', 'memo', 'amount', 'account_id'] as const;
export const MAX_REGEX_CHARS = 200;

function uid(prefix: string): string {
  const c = globalThis.crypto;
  if (c && 'randomUUID' in c) return `${prefix}-${c.randomUUID()}`;
  return `${prefix}-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`;
}

function nowIso(): string {
  return new Date().toISOString();
}

export function strVal(v: unknown): string {
  if (v === null || v === undefined) return '';
  if (typeof v === 'string') return v;
  if (typeof v === 'number' || typeof v === 'boolean') return String(v);
  return JSON.stringify(v);
}

/** Deterministic non-cryptographic 64-hex digest for mock hashes (browser mock only). */
export function mockDigestHex(input: string): string {
  let h1 = 0x811c9dc5n;
  let h2 = 0x01000193n;
  for (let i = 0; i < input.length; i++) {
    const code = BigInt(input.charCodeAt(i));
    h1 = ((h1 ^ code) * 0x01000193n) & 0xffffffffffffffffn;
    h2 = ((h2 ^ (code + BigInt(i))) * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  const hex = (h1.toString(16) + h2.toString(16)).padStart(32, '0');
  return (hex + hex).slice(0, 64);
}

export function parseRuleConditions(raw: unknown): RuleConditions {
  let obj: unknown = raw;
  if (typeof raw === 'string') {
    try {
      obj = JSON.parse(raw);
    } catch {
      throw new MockIpcError('validation_error', 'invalid rule conditions JSON');
    }
  }
  if (!obj || typeof obj !== 'object' || Array.isArray(obj)) {
    throw new MockIpcError('validation_error', 'rule conditions must be an object');
  }
  const rec = obj as Record<string, unknown>;
  for (const key of Object.keys(rec)) {
    if (key !== 'match' && key !== 'conditions') {
      throw new MockIpcError('validation_error', `unknown field '${key}' in rule conditions`);
    }
  }
  const cond: RuleConditions = {
    match: String(rec.match ?? 'all'),
    conditions: Array.isArray(rec.conditions) ? (rec.conditions as RuleCondition[]) : [],
  };
  if (cond.match !== 'all' && cond.match !== 'any') {
    throw new MockIpcError('validation_error', "conditions.match must be 'all' or 'any'");
  }
  if (!Array.isArray(cond.conditions) || cond.conditions.length < 1 || cond.conditions.length > 20) {
    throw new MockIpcError('validation_error', 'conditions must contain between 1 and 20 items');
  }
  for (const c of cond.conditions) {
    if (!c || typeof c !== 'object') {
      throw new MockIpcError('validation_error', 'invalid condition entry');
    }
    for (const key of Object.keys(c)) {
      if (key !== 'field' && key !== 'op' && key !== 'value' && key !== 'value2') {
        throw new MockIpcError('validation_error', `unknown field '${key}' in condition`);
      }
    }
    if (!CONDITION_FIELDS.includes(c.field as (typeof CONDITION_FIELDS)[number])) {
      throw new MockIpcError('validation_error', `unknown rule field '${String(c.field)}'`);
    }
    if (c.field === 'amount') {
      if (!['gt', 'lt', 'between', 'equals'].includes(c.op)) {
        throw new MockIpcError('validation_error', `unsupported op '${c.op}' for amount`);
      }
      if (c.op === 'between' && (c.value2 === undefined || c.value2 === null)) {
        throw new MockIpcError('validation_error', 'between op requires value2');
      }
    } else if (c.field === 'account_id') {
      if (!['equals', 'in'].includes(c.op)) {
        throw new MockIpcError('validation_error', "account_id conditions support 'equals' or 'in'");
      }
    } else if (!['contains', 'equals', 'starts_with', 'regex', 'in'].includes(c.op)) {
      throw new MockIpcError('validation_error', `unsupported op '${c.op}' for text field '${c.field}'`);
    } else if (c.op === 'regex') {
      const pat = strVal(c.value);
      if (pat.length > MAX_REGEX_CHARS) {
        throw new MockIpcError('validation_error', `regex pattern must be <= ${MAX_REGEX_CHARS} characters`);
      }
      try {
        // Linear-ish bounded regex patterns; ReDoS-prone nested quantifiers rejected lightly.
        if (/(\.\*|\.\+|\w\+|\([^)]*\+[^)]*\)).*[+*]/.test(pat) && /(\+|\*)\)\+/.test(pat)) {
          throw new Error('nested quantifiers not allowed');
        }
        void new RegExp(pat, 'i');
      } catch {
        throw new MockIpcError('validation_error', 'invalid or unsafe regular expression');
      }
    } else if (c.op !== 'in' && !strVal(c.value).trim()) {
      throw new MockIpcError('validation_error', 'condition value must not be empty');
    }
  }
  return cond;
}

export function listRulesInState(s: MockBudgetState): Rule[] {
  return s.rules
    .slice()
    .sort((a, b) => a.priority - b.priority || a.createdAt.localeCompare(b.createdAt) || a.id.localeCompare(b.id))
    .map((r) => structuredClone(r));
}

export function parseRuleActions(raw: unknown): RuleActions {
  let obj: unknown = raw;
  if (typeof raw === 'string') {
    try {
      obj = JSON.parse(raw);
    } catch {
      throw new MockIpcError('validation_error', 'invalid rule actions JSON');
    }
  }
  if (!obj || typeof obj !== 'object' || Array.isArray(obj)) {
    throw new MockIpcError('validation_error', 'rule actions must be an object');
  }
  const rec = obj as Record<string, unknown>;
  const allowed = ['category_id', 'payee_name', 'memo', 'add_tag', 'mark_cleared'];
  for (const key of Object.keys(rec)) {
    if (!allowed.includes(key)) {
      throw new MockIpcError('validation_error', `unknown field '${key}' in rule actions`);
    }
  }
  const act = rec as RuleActions;
  const hasCat = typeof act.category_id === 'string' && act.category_id.trim().length > 0;
  const hasPayee = typeof act.payee_name === 'string' && act.payee_name.trim().length > 0;
  const hasMemo = act.memo !== undefined && act.memo !== null;
  const hasCleared = typeof act.mark_cleared === 'boolean';
  if (!hasCat && !hasPayee && !hasMemo && !hasCleared) {
    throw new MockIpcError(
      'validation_error',
      'rule must specify at least one action (category_id, payee_name, memo, mark_cleared)',
    );
  }
  return act;
}

function validateCategoryAction(s: MockBudgetState, categoryId: string | null | undefined): void {
  if (!categoryId) return;
  const cat = s.categories.find((c) => c.id === categoryId);
  if (!cat) throw new MockIpcError('validation_error', `rule category ${categoryId} not found in budget`);
  if (cat.isCreditCardPayment === 1) {
    throw new MockIpcError('validation_error', 'credit-card payment categories cannot be assigned by rules');
  }
  if (cat.isArchived === 1) {
    throw new MockIpcError('validation_error', 'archived categories cannot be assigned by rules');
  }
}

export function describeRuleSummary(cond: RuleConditions, act: RuleActions, catName: (id?: string | null) => string): string {
  const condText = cond.conditions
    .map((c) => `${c.field} ${c.op} ${c.field === 'amount' ? String(Number(c.value) / 100) : strVal(c.value)}`)
    .join(cond.match === 'all' ? ' AND ' : ' OR ');
  const actions: string[] = [];
  if (act.category_id) actions.push(`set category ${catName(act.category_id)}`);
  if (act.payee_name) actions.push(`rename payee to "${act.payee_name}"`);
  if (act.memo !== undefined && act.memo !== null) actions.push(`set memo`);
  if (typeof act.mark_cleared === 'boolean') actions.push(act.mark_cleared ? 'mark cleared' : 'mark uncleared');
  return `When ${condText} -> ${actions.join(', ')}`;
}

interface RuleSubject {
  payeeDisplay: string;
  rawPayee: string;
  memo: string;
  amountMinor: number;
  accountId: string;
  accountType: string;
}

function matchCondition(c: RuleCondition, subj: RuleSubject): boolean {
  if (c.field === 'amount') {
    const toMinor = (v: unknown): number => {
      const parsed = parseMoneyToMinor(strVal(v));
      if (parsed !== null) return parsed;
      const n = Number(v);
      return Number.isFinite(n) ? Math.round(Math.abs(n) * 100) : 0;
    };
    const absMinor = Math.abs(subj.amountMinor);
    switch (c.op) {
      case 'gt':
        return absMinor > toMinor(c.value);
      case 'lt':
        return absMinor < toMinor(c.value);
      case 'equals':
        return absMinor === toMinor(c.value);
      case 'between': {
        const a = toMinor(c.value);
        const b = toMinor(c.value2);
        return absMinor >= Math.min(a, b) && absMinor <= Math.max(a, b);
      }
      default:
        return false;
    }
  }
  if (c.field === 'account_id') {
    if (c.op === 'equals') return subj.accountId === strVal(c.value);
    if (c.op === 'in') {
      const list = Array.isArray(c.value)
        ? c.value.map((x) => strVal(x))
        : strVal(c.value).split(',').map((x) => x.trim());
      return list.includes(subj.accountId);
    }
    return false;
  }
  const hay =
    c.field === 'payee'
      ? subj.payeeDisplay.toLowerCase()
      : c.field === 'raw_payee'
        ? subj.rawPayee.toLowerCase()
        : subj.memo.toLowerCase();
  const val = strVal(c.value).toLowerCase();
  switch (c.op) {
    case 'contains':
      return hay.includes(val);
    case 'equals':
      return hay === val;
    case 'starts_with':
      return hay.startsWith(val);
    case 'regex':
      try {
        return new RegExp(strVal(c.value), 'i').test(hay);
      } catch {
        return false;
      }
    case 'in': {
      const list = Array.isArray(c.value) ? c.value.map((x) => strVal(x).toLowerCase()) : val.split(',').map((s) => s.trim());
      return list.includes(hay);
    }
    default:
      return false;
  }
}

function ruleMatches(cond: RuleConditions, subj: RuleSubject): boolean {
  return cond.match === 'all'
    ? cond.conditions.every((c) => matchCondition(c, subj))
    : cond.conditions.some((c) => matchCondition(c, subj));
}

function isCategoryCompatible(act: RuleActions, accountType: string, cat: { isIncome: number; isCreditCardPayment: number } | undefined): boolean {
  if (!act.category_id) return true;
  if (!cat || cat.isCreditCardPayment === 1) return false;
  if (cat.isIncome === 1 && !isCashAccountType(accountType)) return false;
  return true;
}

function sortedEnabledRules(s: MockBudgetState): Rule[] {
  return s.rules
    .filter((r) => r.enabled === 1)
    .sort((a, b) => a.priority - b.priority || a.createdAt.localeCompare(b.createdAt) || a.id.localeCompare(b.id));
}

export interface PlannedRuleUpdate {
  transactionId: string;
  categoryId?: string | null;
  payeeName?: string | null;
  memo?: string | null;
  isCleared?: boolean | null;
  ruleId: string;
}

export function planRules(
  s: MockBudgetState,
  scope: RuleScopeInput,
): { result: RuleDryRunResult; updates: PlannedRuleUpdate[] } {
  const enabled = sortedEnabledRules(s);
  const catsById = new Map(s.categories.map((c) => [c.id, c]));
  const acctsById = new Map(s.accounts.map((a) => [a.id, a]));
  const payeeName = (pid: string | null) => s.payees.find((p) => p.id === pid)?.displayName ?? null;

  const candidates = s.txns.filter((t) => {
    if (t.sourceDeletedAt !== null || t.transferPairId !== null || t.isOpeningBalance === 1) return false;
    if (scope.scope === 'selected_ids') {
      return (scope.transactionIds ?? []).includes(t.id);
    }
    if (scope.scope === 'all') return true;
    // all_uncategorized: no splits and category is Uncategorized or null on budget accounts.
    const uncatIds = new Set(s.categories.filter((c) => c.name === 'Uncategorized').map((c) => c.id));
    const hasSplits = s.splits.some((sp) => sp.transactionId === t.id);
    return !hasSplits && (t.categoryId === null || uncatIds.has(t.categoryId));
  });

  const previews: RuleChangePreview[] = [];
  const updates: PlannedRuleUpdate[] = [];

  for (const t of candidates) {
    const acct = acctsById.get(t.accountId);
    if (!acct) continue;
    const subj: RuleSubject = {
      payeeDisplay: payeeName(t.payeeId) ?? t.rawPayee,
      rawPayee: t.rawPayee,
      memo: t.memo,
      amountMinor: t.amountMinor,
      accountId: t.accountId,
      accountType: acct.type,
    };
    for (const rule of enabled) {
      const cond = parseRuleConditions(rule.conditionsJson);
      const act = parseRuleActions(rule.actionsJson);
      if (!ruleMatches(cond, subj)) continue;
      const cat = act.category_id ? catsById.get(act.category_id) : undefined;
      if (!isCategoryCompatible(act, acct.type, cat)) continue;

      const nextCat = act.category_id ? act.category_id : t.categoryId;
      const nextPayee = act.payee_name ? act.payee_name.trim() : null;
      const nextMemo = act.memo !== undefined && act.memo !== null ? act.memo : null;
      const nextCleared = typeof act.mark_cleared === 'boolean' ? act.mark_cleared : null;

      previews.push({
        transactionId: t.id,
        postedDate: t.postedDate,
        rawPayee: t.rawPayee,
        amountMinor: t.amountMinor,
        accountId: t.accountId,
        accountName: acct.name,
        beforeCategoryId: t.categoryId,
        beforeCategoryName: t.categoryId ? (catsById.get(t.categoryId)?.name ?? null) : null,
        afterCategoryId: nextCat,
        afterCategoryName: nextCat ? (catsById.get(nextCat)?.name ?? null) : null,
        afterPayeeName: nextPayee,
        afterMemo: nextMemo,
        afterIsCleared: nextCleared,
        ruleId: rule.id,
        ruleName: rule.name,
      });
      updates.push({
        transactionId: t.id,
        categoryId: act.category_id ? act.category_id : undefined,
        payeeName: nextPayee,
        memo: nextMemo,
        isCleared: nextCleared,
        ruleId: rule.id,
      });
      break; // first-match-wins
    }
  }

  const dryRunHash = mockDigestHex(JSON.stringify(previews));
  return {
    result: {
      matchedCount: previews.length,
      proposedChanges: previews.slice(0, 200),
      dryRunHash,
    },
    updates,
  };
}

function upsertPayeeInState(
  s: MockBudgetState,
  budgetId: string,
  rawName: string,
): { id: string; normalized: string; display: string } {
  const display = rawName.trim();
  const normalized = normalizePayeeName(display);
  const existing = s.payees.find((p) => p.normalizedName === normalized);
  if (existing) return { id: existing.id, normalized: existing.normalizedName, display: existing.displayName };
  const p = {
    id: uid('payee'),
    budgetId,
    displayName: display,
    normalizedName: normalized,
    defaultCategoryId: null,
  };
  s.payees.push(p);
  return { id: p.id, normalized, display };
}

export function applyPlannedUpdates(s: MockBudgetState, updates: PlannedRuleUpdate[]): Record<string, number> {
  const hits: Record<string, number> = {};
  const now = nowIso();
  for (const u of updates) {
    const t = s.txns.find((x) => x.id === u.transactionId);
    if (!t || t.transferPairId !== null || t.isReconciled === 1) continue;
    if (u.categoryId !== undefined) t.categoryId = u.categoryId;
    if (u.memo !== null && u.memo !== undefined) t.memo = u.memo;
    if (u.payeeName) {
      const p = upsertPayeeInState(s, s.txns[0]?.budgetId ?? '', u.payeeName);
      t.payeeId = p.id;
      t.rawPayee = p.display;
      t.normalizedPayee = p.normalized;
    }
    if (u.isCleared !== null) t.isCleared = u.isCleared ? 1 : 0;
    t.updatedAt = now;
    hits[u.ruleId] = (hits[u.ruleId] ?? 0) + 1;
  }
  for (const [rid, count] of Object.entries(hits)) {
    const r = s.rules.find((x) => x.id === rid);
    if (r) {
      r.hitCount += count;
      r.updatedAt = now;
    }
  }
  return hits;
}

export function createRuleInState(s: MockBudgetState, input: CreateRuleInput): Rule {
  const cond = parseRuleConditions(input.conditions);
  const act = parseRuleActions(input.actions);
  validateCategoryAction(s, act.category_id);
  const now = nowIso();
  const maxP = s.rules.reduce((m, r) => Math.max(m, r.priority), 0);
  const priority = input.priority ?? maxP + 10;
  const name = input.name?.trim() || defaultRuleName(cond);
  if (name.length > 120) throw new MockIpcError('validation_error', 'rule name must be <= 120 characters');
  const rule: Rule = {
    id: uid('rule'),
    budgetId: input.budgetId,
    priority,
    name,
    conditionsJson: JSON.stringify(cond),
    actionsJson: JSON.stringify(act),
    enabled: input.enabled === false ? 0 : 1,
    source: input.source ?? 'user',
    hitCount: 0,
    createdAt: now,
    updatedAt: now,
  };
  s.rules.push(rule);
  return structuredClone(rule);
}

function defaultRuleName(cond: RuleConditions): string {
  const c = cond.conditions[0];
  return c ? `${c.field} ${c.op} "${strVal(c.value).slice(0, 24)}"` : 'Rule';
}

export function reorderRulesInState(s: MockBudgetState, orderedIds: string[]): void {
  const existingIds = s.rules.map((r) => r.id);
  const ordered = [...orderedIds.filter((id) => existingIds.includes(id)), ...existingIds.filter((id) => !orderedIds.includes(id))];
  ordered.forEach((id, idx) => {
    const r = s.rules.find((x) => x.id === id);
    if (r) {
      r.priority = (idx + 1) * 10;
      r.updatedAt = nowIso();
    }
  });
}

export function updateRuleInState(s: MockBudgetState, ruleId: string, patch: UpdateRuleInput): Rule {
  const rule = s.rules.find((r) => r.id === ruleId);
  if (!rule) throw new MockIpcError('not_found', `rule ${ruleId} not found`);
  if (patch.name !== undefined && patch.name !== null) {
    if (!patch.name.trim()) throw new MockIpcError('validation_error', 'rule name must not be empty');
    rule.name = patch.name.trim();
  }
  if (patch.priority !== undefined && patch.priority !== null) rule.priority = patch.priority;
  if (patch.conditions !== undefined && patch.conditions !== null) {
    rule.conditionsJson = JSON.stringify(parseRuleConditions(patch.conditions));
  }
  if (patch.actions !== undefined && patch.actions !== null) {
    const act = parseRuleActions(patch.actions);
    validateCategoryAction(s, act.category_id);
    rule.actionsJson = JSON.stringify(act);
  }
  if (patch.enabled !== undefined && patch.enabled !== null) rule.enabled = patch.enabled ? 1 : 0;
  rule.updatedAt = nowIso();
  return structuredClone(rule);
}

export function rememberMerchantInState(
  s: MockBudgetState,
  budgetId: string,
  rawPayee: string,
  categoryId: string,
): MerchantMemoryRow {
  const clean = rawPayee.trim();
  if (!clean) throw new MockIpcError('validation_error', 'payee must not be empty');
  const cat = s.categories.find((c) => c.id === categoryId);
  if (!cat) throw new MockIpcError('validation_error', 'category not found in budget');
  if (cat.isCreditCardPayment === 1 || cat.isIncome === 1) {
    throw new MockIpcError('validation_error', 'cannot remember a credit-card payment or income category for a merchant');
  }
  const norm = normalizePayeeName(clean);
  const now = nowIso();
  const existing = s.merchantMemory.find((m) => m.normalizedPayee === norm);
  let row: MerchantMemoryRow;
  if (existing) {
    existing.categoryId = categoryId;
    existing.confirmedCount += 1;
    existing.lastUsedAt = now;
    row = existing;
  } else {
    row = {
      id: uid('mem'),
      budgetId,
      normalizedPayee: norm,
      categoryId,
      confirmedCount: 1,
      lastUsedAt: now,
      createdAt: now,
    };
    s.merchantMemory.push(row);
  }
  // Also update matching payee's default category (mirrors Rust remember_merchant_tx).
  const payee = s.payees.find((p) => p.normalizedName === norm);
  if (payee) payee.defaultCategoryId = categoryId;
  return structuredClone(row);
}

/** Resolve import category: explicit (not handled here) > rules > merchant memory > payee default. */
export function resolveImportCategory(
  s: MockBudgetState,
  payee: string,
  memo: string,
  amountMinor: number,
  account: Account,
): { categoryId: string | null; matched: boolean } {
  const subj: RuleSubject = {
    payeeDisplay: payee,
    rawPayee: payee,
    memo,
    amountMinor,
    accountId: account.id,
    accountType: account.type,
  };
  for (const rule of sortedEnabledRules(s)) {
    const cond = parseRuleConditions(rule.conditionsJson);
    const act = parseRuleActions(rule.actionsJson);
    if (!ruleMatches(cond, subj)) continue;
    const cat = act.category_id ? s.categories.find((c) => c.id === act.category_id) : undefined;
    if (act.category_id && isCategoryCompatible(act, account.type, cat)) {
      return { categoryId: act.category_id, matched: true };
    }
  }
  const norm = normalizePayeeName(payee);
  const mem = s.merchantMemory.find((m) => m.normalizedPayee === norm);
  if (mem) {
    const cat = s.categories.find((c) => c.id === mem.categoryId);
    if (cat && cat.isCreditCardPayment === 0 && (cat.isIncome === 0 || isCashAccountType(account.type))) {
      return { categoryId: cat.id, matched: true };
    }
  }
  const payeeRow = s.payees.find((p) => p.normalizedName === norm);
  if (payeeRow?.defaultCategoryId) {
    const cat = s.categories.find((c) => c.id === payeeRow.defaultCategoryId);
    if (cat && cat.isCreditCardPayment === 0 && (cat.isIncome === 0 || isCashAccountType(account.type))) {
      return { categoryId: cat.id, matched: true };
    }
  }
  return { categoryId: null, matched: false };
}
