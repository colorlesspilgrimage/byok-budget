import type {
  Account,
  Budget,
  BudgetMonthSummary,
  CashFlowMonthPoint,
  Category,
  CategoryGroup,
  CategoryMonthSummary,
  CategorySpendingRow,
  GroupMonthSummary,
  OverspendingPolicy,
  PolicyChange,
  TransactionRow,
  TransactionSplit,
  TransactionView,
  Payee,
  Rule,
  MerchantMemoryRow,
  ImportBatch,
} from '../types';
import { isCashAccountType } from '../types';
import {
  MockIpcError,
  monthsBetweenInclusive,
  shiftMonth,
  toMonthYm,
  validateYm,
} from './money';

export interface MockAllocationRow {
  budgetMonthId: string;
  month: string; // YYYY-MM
  categoryId: string;
  budgetedMinor: number;
}

export interface MockMonthRow {
  id: string;
  month: string; // YYYY-MM
  incomeHeldMinor: number | null;
  notes: string;
}

/** Full mutable state for one budget, excluding change_batches (tracked separately for undo). */
export interface MockBudgetState {
  accounts: Account[];
  groups: CategoryGroup[];
  categories: Category[];
  payees: Payee[];
  txns: TransactionRow[];
  splits: TransactionSplit[];
  months: MockMonthRow[];
  allocs: MockAllocationRow[];
  rules: Rule[];
  merchantMemory: MerchantMemoryRow[];
  importBatches: ImportBatch[];
}

export function emptyBudgetState(): MockBudgetState {
  return {
    accounts: [],
    groups: [],
    categories: [],
    payees: [],
    txns: [],
    splits: [],
    months: [],
    allocs: [],
    rules: [],
    merchantMemory: [],
    importBatches: [],
  };
}

export function parsePolicyInfo(settingsJson: string) {
  let v: Record<string, unknown> = {};
  try {
    const parsed: unknown = JSON.parse(settingsJson);
    if (parsed && typeof parsed === 'object') v = parsed as Record<string, unknown>;
  } catch {
    // ignore invalid json
  }
  const base =
    typeof v.overspendingPolicy === 'string'
      ? v.overspendingPolicy
      : 'subtract-from-next-month-to-budget';
  const rawChanges = Array.isArray(v.policyChanges) ? v.policyChanges : [];
  const policyChanges: PolicyChange[] = rawChanges
    .filter(
      (c): c is PolicyChange =>
        !!c && typeof c === 'object' && 'month' in c && 'policy' in c,
    )
    .map((c) => ({ month: String(c.month).slice(0, 7), policy: String(c.policy) }))
    .sort((a, b) => a.month.localeCompare(b.month));
  return {
    overspendingPolicy: base,
    pendingOverspendingPolicy:
      typeof v.pendingOverspendingPolicy === 'string' ? v.pendingOverspendingPolicy : null,
    pendingOverspendingPolicyMonth:
      typeof v.pendingOverspendingPolicyEffectiveMonth === 'string'
        ? v.pendingOverspendingPolicyEffectiveMonth.slice(0, 7)
        : null,
    policyChanges,
  };
}

export function policyForMonth(settingsJson: string, ym: string): OverspendingPolicy {
  const info = parsePolicyInfo(settingsJson);
  let chosen: OverspendingPolicy =
    info.overspendingPolicy === 'rollover-negative'
      ? 'rollover-negative'
      : 'subtract-from-next-month-to-budget';
  for (const ch of info.policyChanges) {
    if (ch.month <= ym) {
      chosen =
        ch.policy === 'rollover-negative'
          ? 'rollover-negative'
          : 'subtract-from-next-month-to-budget';
    }
  }
  return chosen;
}

function activeTxns(state: MockBudgetState): TransactionRow[] {
  return state.txns.filter((t) => t.sourceDeletedAt === null && t.pending === 0);
}

/** Attributions: (categoryId, accountId, monthYm, amountMinor) from unsplit txns and splits. */
function collectAttributions(
  state: MockBudgetState,
): { ym: string; accountId: string; categoryId: string; amount: number }[] {
  const acctMap = new Map(state.accounts.map((a) => [a.id, a]));
  const out: { ym: string; accountId: string; categoryId: string; amount: number }[] = [];
  const splitTxnIds = new Set(state.splits.map((s) => s.transactionId));
  for (const t of activeTxns(state)) {
    const a = acctMap.get(t.accountId);
    if (!a || a.includeInBudget !== 1) continue;
    const ym = t.postedDate.slice(0, 7);
    if (!splitTxnIds.has(t.id)) {
      if (t.categoryId) {
        out.push({ ym, accountId: t.accountId, categoryId: t.categoryId, amount: t.amountMinor });
      }
    } else {
      for (const s of state.splits) {
        if (s.transactionId === t.id && s.categoryId) {
          out.push({ ym, accountId: t.accountId, categoryId: s.categoryId, amount: s.amountMinor });
        }
      }
    }
  }
  return out;
}

export function computeMonthSeries(
  state: MockBudgetState,
  budget: Budget,
  endMonthInput: string,
): Map<string, BudgetMonthSummary> {
  const endMonth = toMonthYm(endMonthInput);
  validateYm(endMonth);

  // Epoch = min(earliest on-budget account starting date, earliest txn date, earliest budget_month, budget.epochMonth).
  let epoch: string | null = budget.epochMonth ? toMonthYm(budget.epochMonth) : null;
  const consider = (ym: string | null) => {
    if (ym && (!epoch || ym < epoch)) epoch = ym;
  };
  for (const a of state.accounts) {
    if (a.includeInBudget === 1) consider(a.startingBalanceDate.slice(0, 7));
  }
  for (const t of activeTxns(state)) {
    consider(t.postedDate.slice(0, 7));
  }
  for (const m of state.months) {
    consider(m.month.slice(0, 7));
  }
  if (!epoch || endMonth < epoch) epoch = endMonth;

  const months = monthsBetweenInclusive(epoch, endMonth);
  const cats = [...state.categories].sort(
    (a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name) || a.id.localeCompare(b.id),
  );
  const groups = [...state.groups].sort(
    (a, b) => a.sortOrder - b.sortOrder || a.name.localeCompare(b.name),
  );
  const nonIncomeCats = cats.filter((c) => c.isIncome === 0);
  const incomeIds = new Set(cats.filter((c) => c.isIncome === 1).map((c) => c.id));
  const uncatIds = new Set(
    cats
      .filter((c) => c.name === 'Uncategorized' && c.isIncome === 0 && c.isCreditCardPayment === 0)
      .map((c) => c.id),
  );
  const acctMap = new Map(state.accounts.map((a) => [a.id, a]));
  const onBudgetCcIds = new Set(
    state.accounts
      .filter((a) => a.type === 'credit_card' && a.includeInBudget === 1)
      .map((a) => a.id),
  );
  const txns = activeTxns(state);
  const attributions = collectAttributions(state);

  const out = new Map<string, BudgetMonthSummary>();
  let prevRta = 0;
  let prevHeld = 0;
  let prevAvail = new Map<string, number>();

  for (const ym of months) {
    const policy = policyForMonth(budget.settingsJson, ym);
    // Cash(M): sum of amount_minor on on-budget cash accounts posted <= last day of ym.
    let cashCum = 0;
    for (const t of txns) {
      if (t.postedDate.slice(0, 7) > ym) continue;
      const a = acctMap.get(t.accountId);
      if (a && a.includeInBudget === 1 && isCashAccountType(a.type)) {
        cashCum += t.amountMinor;
      }
    }

    const priorDed =
      policy === 'subtract-from-next-month-to-budget'
        ? nonIncomeCats.reduce((s, c) => s + Math.max(0, -(prevAvail.get(c.id) ?? 0)), 0)
        : 0;

    let cashIn = 0;
    for (const at of attributions) {
      if (at.ym !== ym || !incomeIds.has(at.categoryId)) continue;
      const a = acctMap.get(at.accountId);
      if (a && isCashAccountType(a.type)) cashIn += at.amount;
    }

    // CCSpend per cc account (expense/non-income attributions only).
    const ccSpend = new Map<string, number>();
    for (const at of attributions) {
      if (at.ym !== ym || incomeIds.has(at.categoryId)) continue;
      if (onBudgetCcIds.has(at.accountId)) {
        ccSpend.set(at.accountId, (ccSpend.get(at.accountId) ?? 0) + at.amount);
      }
    }

    // CC payments out: on-budget CC leg +amount paired with on-budget cash leg -amount, NULL category, not opening.
    const ccPayOut = new Map<string, number>();
    for (const t of txns) {
      if (!t.transferPairId || t.categoryId !== null || t.isOpeningBalance !== 0) continue;
      if (t.amountMinor <= 0 || t.postedDate.slice(0, 7) !== ym) continue;
      const ca = acctMap.get(t.accountId);
      if (!ca || ca.type !== 'credit_card' || ca.includeInBudget !== 1) continue;
      const other = txns.find(
        (o) => o.transferPairId === t.transferPairId && o.id !== t.id && o.amountMinor === -t.amountMinor,
      );
      if (!other) continue;
      const oa = acctMap.get(other.accountId);
      if (oa && oa.includeInBudget === 1 && isCashAccountType(oa.type)) {
        ccPayOut.set(t.accountId, (ccPayOut.get(t.accountId) ?? 0) + t.amountMinor);
      }
    }

    const allocMap = new Map<string, number>();
    for (const al of state.allocs) {
      if (al.month === ym) allocMap.set(al.categoryId, (allocMap.get(al.categoryId) ?? 0) + al.budgetedMinor);
    }

    const currAvail = new Map<string, number>();
    const catSummaries: CategoryMonthSummary[] = [];
    let totalBudgeted = 0;
    let activityTotal = 0;
    let overspentTotal = 0;
    let availableTotal = 0;
    let uncatActivity = 0;

    for (const c of nonIncomeCats) {
      const prevA = prevAvail.get(c.id) ?? 0;
      const carry = policy === 'subtract-from-next-month-to-budget' ? Math.max(0, prevA) : prevA;
      const bud = allocMap.get(c.id) ?? 0;
      let act: number;
      if (c.isCreditCardPayment === 1) {
        const aid = c.accountId ?? '';
        act = -(ccSpend.get(aid) ?? 0) - (ccPayOut.get(aid) ?? 0);
      } else {
        act = attributions
          .filter((at) => at.ym === ym && at.categoryId === c.id)
          .reduce((s, at) => s + at.amount, 0);
      }
      const avail = carry + bud + act;
      currAvail.set(c.id, avail);
      totalBudgeted += bud;
      if (c.isCreditCardPayment === 0) activityTotal += act;
      if (avail < 0) overspentTotal += -avail;
      availableTotal += avail;
      if (uncatIds.has(c.id)) uncatActivity += act;

      catSummaries.push({
        categoryId: c.id,
        name: c.name,
        groupId: c.groupId,
        groupName: groups.find((g) => g.id === c.groupId)?.name ?? '',
        isCreditCardPayment: c.isCreditCardPayment === 1,
        accountId: c.accountId,
        isArchived: c.isArchived !== 0,
        carryInMinor: carry,
        budgetedMinor: bud,
        activityMinor: act,
        availableMinor: avail,
      });
    }

    const explicitHeld = state.months.find((m) => m.month === ym && m.incomeHeldMinor !== null);
    const held = explicitHeld?.incomeHeldMinor ?? prevHeld;
    const rta = prevRta + cashIn - totalBudgeted - priorDed + (prevHeld - held);
    const groupSummaries: GroupMonthSummary[] = [];
    for (const g of groups) {
      const children = catSummaries.filter((cs) => cs.groupId === g.id);
      if (children.length === 0) continue;
      groupSummaries.push({
        groupId: g.id,
        name: g.name,
        sortOrder: g.sortOrder,
        isArchived: g.isArchived !== 0,
        budgetedMinor: children.reduce((s, c) => s + c.budgetedMinor, 0),
        activityMinor: children.reduce((s, c) => s + c.activityMinor, 0),
        availableMinor: children.reduce((s, c) => s + c.availableMinor, 0),
        categories: children,
      });
    }

    out.set(ym, {
      month: ym,
      rtaMinor: rta,
      heldMinor: held,
      cashInMinor: cashIn,
      incomeMinor: cashIn,
      budgetedTotalMinor: totalBudgeted,
      activityTotalMinor: activityTotal,
      overspentTotalMinor: overspentTotal,
      availableTotalMinor: availableTotal,
      priorOverspendDeductionMinor: priorDed,
      cashTotalMinor: cashCum,
      overspendingPolicy: policy,
      masterIdentityOk: rta + availableTotal + held === cashCum,
      uncategorizedActivityMinor: uncatActivity,
      groups: groupSummaries,
      categories: catSummaries,
    });

    prevRta = rta;
    prevHeld = held;
    prevAvail = currAvail;
  }

  return out;
}

export function computeMonthSummary(
  state: MockBudgetState,
  budget: Budget,
  month: string,
): BudgetMonthSummary {
  validateYm(month);
  const s = computeMonthSeries(state, budget, month).get(month);
  if (!s) throw new MockIpcError('not_found', `budget month ${month} not found`);
  return structuredClone(s);
}

export function toTransactionView(
  state: MockBudgetState,
  t: TransactionRow,
): TransactionView {
  const acct = state.accounts.find((a) => a.id === t.accountId);
  const cat = t.categoryId ? state.categories.find((c) => c.id === t.categoryId) : undefined;
  const payee = t.payeeId ? state.payees.find((p) => p.id === t.payeeId) : undefined;
  const splits = state.splits
    .filter((s) => s.transactionId === t.id)
    .sort((a, b) => a.sortOrder - b.sortOrder);
  let transferAccountId: string | null = null;
  let transferAccountName: string | null = null;
  if (t.transferPairId) {
    const other = state.txns.find(
      (o) => o.transferPairId === t.transferPairId && o.id !== t.id,
    );
    if (other) {
      transferAccountId = other.accountId;
      transferAccountName = state.accounts.find((a) => a.id === other.accountId)?.name ?? null;
    }
  }
  return {
    ...t,
    payeeName: payee ? payee.displayName : t.rawPayee || null,
    accountName: acct?.name ?? '',
    accountType: acct?.type ?? '',
    categoryName: cat ? cat.name : null,
    transferAccountId,
    transferAccountName,
    splits: structuredClone(splits),
  };
}

export function computeCashFlowReport(
  state: MockBudgetState,
  endMonth: string,
  monthsCount: number,
): CashFlowMonthPoint[] {
  const endYm = toMonthYm(endMonth);
  validateYm(endYm);
  const count = Math.min(60, Math.max(1, Math.trunc(monthsCount)));
  const startYm = shiftMonth(endYm, -count + 1);
  const acctMap = new Map(state.accounts.map((a) => [a.id, a]));
  const catMap = new Map(state.categories.map((c) => [c.id, c]));
  const splitTxnIds = new Set(state.splits.map((s) => s.transactionId));

  const out: CashFlowMonthPoint[] = [];
  for (let i = 0; i < count; i++) {
    const ym = shiftMonth(startYm, i);
    let income = 0;
    let expenseAct = 0;
    for (const t of state.txns) {
      if (t.sourceDeletedAt !== null || t.pending !== 0 || t.isOpeningBalance !== 0) continue;
      if (t.postedDate.slice(0, 7) !== ym) continue;
      const a = acctMap.get(t.accountId);
      if (!a || a.includeInBudget !== 1 || !isCashAccountType(a.type)) continue;
      const legs: { categoryId: string | null; amount: number }[] = splitTxnIds.has(t.id)
        ? state.splits
            .filter((s) => s.transactionId === t.id)
            .map((s) => ({ categoryId: s.categoryId, amount: s.amountMinor }))
        : [{ categoryId: t.categoryId, amount: t.amountMinor }];
      for (const l of legs) {
        if (!l.categoryId) continue;
        const c = catMap.get(l.categoryId);
        if (!c || c.isCreditCardPayment === 1) continue;
        if (c.isIncome === 1) income += l.amount;
        else expenseAct += l.amount;
      }
    }
    const spending = -expenseAct;
    out.push({ month: ym, incomeMinor: income, spendingMinor: spending, netMinor: income - spending });
  }
  return out;
}

export function computeSpendingByCategory(
  state: MockBudgetState,
  month: string,
): CategorySpendingRow[] {
  validateYm(month);
  const first = `${month}-01`;
  // Compute last day via month length.
  const y = Number(month.slice(0, 4));
  const m = Number(month.slice(5, 7));
  const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
  const last = `${month}-${String(lastDay).padStart(2, '0')}`;
  const acctMap = new Map(state.accounts.map((a) => [a.id, a]));
  const groupMap = new Map(state.groups.map((g) => [g.id, g]));
  const splitTxnIds = new Set(state.splits.map((s) => s.transactionId));
  const actByCat = new Map<string, number>();
  for (const t of state.txns) {
    if (t.sourceDeletedAt !== null || t.pending !== 0 || t.isOpeningBalance !== 0) continue;
    if (t.postedDate < first || t.postedDate > last) continue;
    const a = acctMap.get(t.accountId);
    if (!a || a.includeInBudget !== 1) continue;
    const legs = splitTxnIds.has(t.id)
      ? state.splits.filter((s) => s.transactionId === t.id).map((s) => ({ cid: s.categoryId, amt: s.amountMinor }))
      : [{ cid: t.categoryId, amt: t.amountMinor }];
    for (const l of legs) {
      if (l.cid) actByCat.set(l.cid, (actByCat.get(l.cid) ?? 0) + l.amt);
    }
  }
  const budByCat = new Map<string, number>();
  for (const al of state.allocs) {
    if (al.month === month) budByCat.set(al.categoryId, (budByCat.get(al.categoryId) ?? 0) + al.budgetedMinor);
  }
  return state.categories
    .filter((c) => c.isIncome === 0 && c.isCreditCardPayment === 0)
    .sort((a, b) => {
      const ga = groupMap.get(a.groupId)?.sortOrder ?? 0;
      const gb = groupMap.get(b.groupId)?.sortOrder ?? 0;
      return ga - gb || a.sortOrder - b.sortOrder || a.name.localeCompare(b.name);
    })
    .map((c) => {
      const act = actByCat.get(c.id) ?? 0;
      return {
        categoryId: c.id,
        categoryName: c.name,
        groupName: groupMap.get(c.groupId)?.name ?? '',
        spentMinor: Math.max(0, -act),
        activityMinor: act,
        budgetedMinor: budByCat.get(c.id) ?? 0,
      };
    });
}
