import type {
  Budget,
  CreateSavingsGoalInput,
  RecurringBill,
  SavingsGoalView,
  UpdateSavingsGoalInput,
} from '../types';
import type { MockBudgetState } from './mockEngine';
import { computeMonthSummary } from './mockEngine';
import { MockIpcError, isValidIsoDate, todayIsoDate } from './money';

export interface MockSavingsGoalRow {
  id: string;
  budgetId: string;
  categoryId: string;
  name: string;
  targetMinor: number;
  targetDate: string | null;
  isArchived: boolean;
  createdAt: string;
  updatedAt: string;
}

export interface MockGoalsHost {
  getState(budgetId: string): MockBudgetState;
  getBudget(budgetId: string): Budget;
  nextUid(prefix: string): string;
}

export class MockGoalsService {
  private readonly goals: MockSavingsGoalRow[] = [];
  private readonly host: MockGoalsHost;

  constructor(host: MockGoalsHost) {
    this.host = host;
  }

  private validateCategory(budgetId: string, categoryId: string): void {
    const cat = this.host.getState(budgetId).categories.find((c) => c.id === categoryId);
    if (!cat) throw new MockIpcError('validation_error', 'category not found in this budget');
    if (cat.isIncome === 1 || cat.isCreditCardPayment === 1) {
      throw new MockIpcError(
        'validation_error',
        'savings goals must target a spending category (not income or credit-card payment)',
      );
    }
  }

  private validateInput(name: string, targetMinor: number, targetDate?: string | null): void {
    if (!name.trim()) throw new MockIpcError('validation_error', 'goal name must not be empty');
    if (!Number.isSafeInteger(targetMinor) || targetMinor <= 0) {
      throw new MockIpcError('validation_error', 'goal target must be a positive integer amount');
    }
    if (targetDate && !isValidIsoDate(targetDate)) {
      throw new MockIpcError('validation_error', `invalid target date '${targetDate}'`);
    }
  }

  private computeViews(budgetId: string, includeArchived: boolean, month?: string | null): SavingsGoalView[] {
    const s = this.host.getState(budgetId);
    const b = this.host.getBudget(budgetId);
    const today = todayIsoDate();
    const ym = month ?? today.slice(0, 7);
    const summary = computeMonthSummary(s, b, ym);
    const availMap = new Map(summary.categories.map((c) => [c.categoryId, c.availableMinor]));

    const rows = this.goals
      .filter((g) => g.budgetId === budgetId && (includeArchived || !g.isArchived))
      .sort((a, b2) =>
        Number(a.isArchived) - Number(b2.isArchived) ||
        a.createdAt.localeCompare(b2.createdAt) ||
        a.name.localeCompare(b2.name),
      );

    const curYm = today.slice(0, 7);
    return rows.map((g) => {
      const cat = s.categories.find((c) => c.id === g.categoryId);
      const funded = Math.max(0, availMap.get(g.categoryId) ?? 0);
      const remaining = Math.max(0, g.targetMinor - funded);
      const percent = g.targetMinor <= 0 ? 100 : Math.floor((Math.min(funded, g.targetMinor) * 100) / g.targetMinor);

      let monthlyNeeded: number | null = null;
      let monthsRemaining: number | null = null;
      let overdue = false;
      if (g.targetDate) {
        const targetYm = g.targetDate.slice(0, 7);
        if (targetYm < curYm || g.targetDate < today) {
          overdue = true;
          monthsRemaining = 0;
          if (remaining > 0) monthlyNeeded = remaining;
        } else {
          let months = 1;
          if (targetYm !== curYm) {
            const ty = Number(targetYm.slice(0, 4));
            const tm = Number(targetYm.slice(5, 7));
            const cy = Number(curYm.slice(0, 4));
            const cm = Number(curYm.slice(5, 7));
            months = Math.max(1, (ty - cy) * 12 + (tm - cm) + 1);
          }
          monthsRemaining = months;
          if (remaining > 0) monthlyNeeded = Math.ceil(remaining / months);
        }
      }

      const windowStartDate = new Date(`${today}T00:00:00Z`);
      windowStartDate.setUTCDate(windowStartDate.getUTCDate() - 90);
      const windowStart = windowStartDate.toISOString().slice(0, 10);
      const totalSpend = s.txns
        .filter(
          (t) =>
            t.categoryId === g.categoryId &&
            t.amountMinor < 0 &&
            t.sourceDeletedAt === null &&
            t.pending === 0 &&
            t.isOpeningBalance === 0 &&
            t.postedDate >= windowStart,
        )
        .reduce((acc, t) => acc + -t.amountMinor, 0);

      return {
        id: g.id,
        budgetId: g.budgetId,
        categoryId: g.categoryId,
        categoryName: cat?.name ?? 'Unknown category',
        name: g.name,
        targetMinor: g.targetMinor,
        targetDate: g.targetDate,
        isArchived: g.isArchived,
        month: ym,
        fundedMinor: funded,
        remainingMinor: remaining,
        percentComplete: percent,
        monthlyNeededMinor: monthlyNeeded,
        monthsRemaining,
        overdue,
        avgMonthlySpendMinor: Math.floor(Math.max(0, totalSpend) / 3),
        createdAt: g.createdAt,
        updatedAt: g.updatedAt,
      };
    });
  }

  async getSavingsGoals(
    budgetId: string,
    includeArchived = false,
    month?: string | null,
  ): Promise<SavingsGoalView[]> {
    this.host.getBudget(budgetId);
    return structuredClone(this.computeViews(budgetId, includeArchived, month));
  }

  async createSavingsGoal(input: CreateSavingsGoalInput): Promise<SavingsGoalView> {
    this.validateCategory(input.budgetId, input.categoryId);
    this.validateInput(input.name, input.targetMinor, input.targetDate);
    const now = new Date().toISOString();
    const row: MockSavingsGoalRow = {
      id: this.host.nextUid('goal'),
      budgetId: input.budgetId,
      categoryId: input.categoryId,
      name: input.name.trim(),
      targetMinor: input.targetMinor,
      targetDate: input.targetDate ?? null,
      isArchived: false,
      createdAt: now,
      updatedAt: now,
    };
    this.goals.push(row);
    return structuredClone(this.computeViews(input.budgetId, true).find((g) => g.id === row.id)!);
  }

  async updateSavingsGoal(goalId: string, input: UpdateSavingsGoalInput): Promise<SavingsGoalView> {
    const row = this.goals.find((g) => g.id === goalId);
    if (!row) throw new MockIpcError('not_found', `savings goal ${goalId} not found`);
    const nextName = input.name ?? row.name;
    const nextTarget = input.targetMinor ?? row.targetMinor;
    const nextDate = input.clearTargetDate ? null : (input.targetDate !== undefined ? input.targetDate : row.targetDate);
    const nextCat = input.categoryId ?? row.categoryId;
    this.validateCategory(row.budgetId, nextCat);
    this.validateInput(nextName, nextTarget, nextDate);
    row.name = nextName.trim();
    row.targetMinor = nextTarget;
    row.targetDate = nextDate ?? null;
    row.categoryId = nextCat;
    if (input.isArchived !== undefined && input.isArchived !== null) row.isArchived = input.isArchived;
    row.updatedAt = new Date().toISOString();
    return structuredClone(this.computeViews(row.budgetId, true).find((g) => g.id === row.id)!);
  }

  async archiveSavingsGoal(goalId: string, archived: boolean): Promise<SavingsGoalView> {
    return this.updateSavingsGoal(goalId, { isArchived: archived });
  }

  async deleteSavingsGoal(goalId: string): Promise<void> {
    const idx = this.goals.findIndex((g) => g.id === goalId);
    if (idx === -1) throw new MockIpcError('not_found', `savings goal ${goalId} not found`);
    this.goals.splice(idx, 1);
  }

  detectRecurringBills(budgetId: string, daysAhead = 30): RecurringBill[] {
    const s = this.host.getState(budgetId);
    const days = Math.min(365, Math.max(1, daysAhead));
    const today = todayIsoDate();
    const todayMs = Date.parse(`${today}T00:00:00Z`);
    const anchorMs = todayMs;
    const windowStartMs = anchorMs - 150 * 86_400_000;
    const windowStart = new Date(windowStartMs).toISOString().slice(0, 10);

    const incomeCats = new Set(s.categories.filter((c) => c.isIncome === 1).map((c) => c.id));
    const groups = new Map<string, { payee: string; byDate: Map<string, number> }>();

    for (const t of s.txns) {
      if (t.budgetId !== budgetId) continue;
      if (t.sourceDeletedAt || t.pending !== 0 || t.isOpeningBalance !== 0 || t.transferPairId) continue;
      if (t.amountMinor >= 0) continue;
      if (t.categoryId && incomeCats.has(t.categoryId)) continue;
      if (t.postedDate < windowStart || t.postedDate > today) continue;
      const key = (t.normalizedPayee || t.rawPayee).trim().toLowerCase().replace(/\s+/g, ' ');
      if (!key) continue;
      const g = groups.get(key) ?? { payee: t.rawPayee, byDate: new Map<string, number>() };
      g.payee = t.rawPayee;
      g.byDate.set(t.postedDate, (g.byDate.get(t.postedDate) ?? 0) + -t.amountMinor);
      groups.set(key, g);
    }

    const out: RecurringBill[] = [];
    for (const g of groups.values()) {
      if (g.byDate.size < 3) continue;
      const dates = [...g.byDate.keys()].sort();
      const amounts = dates.map((d) => g.byDate.get(d)!);
      const intervals: number[] = [];
      for (let i = 1; i < dates.length; i += 1) {
        intervals.push((Date.parse(dates[i]) - Date.parse(dates[i - 1])) / 86_400_000);
      }
      const sortedIntervals = [...intervals].sort((a, b) => a - b);
      const m = sortedIntervals.length;
      const medInterval = m % 2 === 1 ? sortedIntervals[(m - 1) / 2] : (sortedIntervals[m / 2 - 1] + sortedIntervals[m / 2]) / 2;
      const cadence = medInterval >= 6 && medInterval <= 10 ? 'weekly' : medInterval >= 26 && medInterval <= 35 ? 'monthly' : null;
      if (!cadence) continue;

      const mean = amounts.reduce((a, b) => a + b, 0) / amounts.length;
      if (mean <= 0) continue;
      const allEqual = amounts.every((a) => a === amounts[0]);
      const variance = amounts.reduce((acc, a) => acc + (a - mean) ** 2, 0) / amounts.length;
      if (!allEqual && Math.sqrt(variance) / mean >= 0.2) continue;

      const sortedAmts = [...amounts].sort((a, b) => a - b);
      const medianAmt = sortedAmts.length % 2 === 1
        ? sortedAmts[(sortedAmts.length - 1) / 2]
        : Math.floor((sortedAmts[sortedAmts.length / 2 - 1] + sortedAmts[sortedAmts.length / 2]) / 2);

      const lastDate = dates[dates.length - 1];
      const nextMs = Date.parse(`${lastDate}T00:00:00Z`) + Math.round(medInterval) * 86_400_000;
      const deltaDays = Math.round((nextMs - anchorMs) / 86_400_000);
      if (deltaDays < 0 || deltaDays > days) continue;

      out.push({
        payee: g.payee,
        typicalAmountMinor: medianAmt,
        medianAmountMinor: medianAmt,
        cadence,
        lastSeenDate: lastDate,
        expectedNextDate: new Date(nextMs).toISOString().slice(0, 10),
        occurrences: dates.length,
      });
    }
    return out.sort((a, b) => a.expectedNextDate.localeCompare(b.expectedNextDate));
  }
}
