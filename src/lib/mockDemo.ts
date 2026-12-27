import type { Account, Budget, Category, CategoryGroup, Payee, TransactionRow } from '../types';
import { isDemoBudget } from '../types';
import { emptyBudgetState, type MockBudgetState } from './mockEngine';
import { currentYm, shiftMonth } from './money';

export const DEMO_BUDGET_NAME = 'Demo Budget (Synthetic)';

function lcg(seed: number): () => number {
  let s = seed >>> 0;
  return () => {
    s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
    return s / 0xffffffff;
  };
}

function iso(y: number, m: number, day: number): string {
  const lastDay = new Date(Date.UTC(y, m, 0)).getUTCDate();
  const d = Math.max(1, Math.min(day, lastDay));
  return `${String(y).padStart(4, '0')}-${String(m).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
}

export function buildDemoBudgetState(budgetId: string): { budget: Budget; state: MockBudgetState } {
  const endYm = currentYm();
  const months: string[] = [];
  for (let i = 5; i >= 0; i--) months.push(shiftMonth(endYm, -i));
  const [startY, startM] = months[0].split('-').map(Number);
  const startDate = iso(startY, startM, 1);
  const now = new Date().toISOString();

  const state = emptyBudgetState();
  const mkGroup = (name: string, sortOrder: number): CategoryGroup => ({
    id: `${budgetId}-grp-${sortOrder}`,
    budgetId,
    name,
    sortOrder,
    isArchived: 0,
  });
  const gBills = mkGroup('Bills', 10);
  const gNeeds = mkGroup('Everyday Spending', 20);
  const gWants = mkGroup('Lifestyle', 30);
  const gGoals = mkGroup('Goals & Savings', 40);
  const gSys = mkGroup('System', 90);
  state.groups.push(gBills, gNeeds, gWants, gGoals, gSys);

  const mkCat = (
    name: string,
    groupId: string,
    sortOrder: number,
    opts: Partial<Pick<Category, 'isIncome' | 'isCreditCardPayment' | 'accountId'>> = {},
  ): Category => ({
    id: `${budgetId}-cat-${sortOrder}`,
    budgetId,
    groupId,
    name,
    isIncome: opts.isIncome ?? 0,
    isCreditCardPayment: opts.isCreditCardPayment ?? 0,
    accountId: opts.accountId ?? null,
    sortOrder,
    isArchived: 0,
  });

  const cIncome = mkCat('Ready to Assign', gSys.id, 0, { isIncome: 1 });
  const cUncat = mkCat('Uncategorized', gSys.id, 999);
  const cHousing = mkCat('Rent & Housing', gBills.id, 1);
  const cUtilities = mkCat('Electricity & Utilities', gBills.id, 2);
  const cInternet = mkCat('Internet & Phone', gBills.id, 3);
  const cGroceries = mkCat('Groceries', gNeeds.id, 10);
  const cDining = mkCat('Dining Out', gNeeds.id, 11);
  const cTransport = mkCat('Transportation', gNeeds.id, 12);
  const cFuel = mkCat('Gas & Fuel', gNeeds.id, 13);
  const cHealth = mkCat('Healthcare', gNeeds.id, 14);
  const cHousehold = mkCat('Household Goods', gNeeds.id, 15);
  const cFun = mkCat('Entertainment', gWants.id, 20);
  const cTravel = mkCat('Travel', gWants.id, 21);
  const cShopping = mkCat('Shopping', gWants.id, 22);
  const cSubs = mkCat('Subscriptions', gWants.id, 23);
  const cCoffee = mkCat('Coffee Shops', gWants.id, 24);
  const cClothing = mkCat('Clothing', gWants.id, 25);
  const cEmergency = mkCat('Emergency Fund', gGoals.id, 30);
  const cVacation = mkCat('Next Vacation', gGoals.id, 31);
  const cHomeMaint = mkCat('Home Maintenance', gGoals.id, 32);
  // 22 non-income non-CC non-system + emergency/goal categories -> well over 17; plus system + CC group.
  state.categories.push(
    cIncome, cHousing, cUtilities, cInternet, cGroceries, cDining, cTransport, cFuel, cHealth,
    cHousehold, cFun, cTravel, cShopping, cSubs, cCoffee, cClothing, cEmergency, cVacation, cHomeMaint,
  );

  const mkAccount = (
    name: string,
    type: Account['type'],
    startingBalanceMinor: number,
    sortOrder: number,
  ): Account => ({
    id: `${budgetId}-acct-${sortOrder}`,
    budgetId,
    type,
    name,
    mask: String(1000 + sortOrder),
    currencyCode: 'USD',
    startingBalanceMinor,
    startingBalanceDate: startDate,
    includeInBudget: 1,
    isClosed: 0,
    plaidAccountId: null,
    plaidItemId: null,
    plaidBalanceCurrentMinor: null,
    plaidBalanceUpdatedAt: null,
    sortOrder,
    createdAt: now,
    updatedAt: now,
  });
  const aChecking = mkAccount('Everyday Checking', 'checking', 250000, 0);
  const aSavings = mkAccount('High-Yield Savings', 'savings', 1200000, 1);
  const aCC = mkAccount('Rewards Credit Card', 'credit_card', -45000, 2);
  state.accounts.push(aChecking, aSavings, aCC);

  const cCreditCardsGroup = mkGroup('Credit Cards', 95);
  const cCCPay = mkCat('Rewards Credit Card', cCreditCardsGroup.id, 96, {
    isCreditCardPayment: 1,
    accountId: aCC.id,
  });
  state.groups.push(cCreditCardsGroup);
  state.categories.push(cUncat, cCCPay);

  const mkPayee = (name: string, defaultCategoryId: string | null): Payee => ({
    id: `${budgetId}-pay-${name.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`,
    budgetId,
    displayName: name,
    normalizedName: name.toLowerCase(),
    defaultCategoryId,
  });
  const payers: [string, string | null][] = [
    ['Acme Corp Payroll', cIncome.id],
    ['Sunrise Apartments', cHousing.id],
    ['City Power & Water', cUtilities.id],
    ['FiberNet Internet', cInternet.id],
    ['FreshMart Supermarket', cGroceries.id],
    ['Costco Wholesale', cGroceries.id],
    ['Bistro Basil', cDining.id],
    ['Noodle Box Express', cDining.id],
    ['Metro Transit', cTransport.id],
    ['Shell Gas Station', cFuel.id],
    ['StreamFlix', cSubs.id],
    ['Bean There Coffee', cCoffee.id],
    ['Cinema Palace', cFun.id],
    ['Transfer', null],
    ['Opening Balance', null],
  ];
  const payMap = new Map<string, Payee>();
  for (const [name, def] of payers) {
    const p = mkPayee(name, def);
    state.payees.push(p);
    payMap.set(name, p);
  }

  let txnSeq = 0;
  const addTxn = (
    accountId: string,
    postedDate: string,
    payeeName: string,
    amountMinor: number,
    categoryId: string | null,
    opts: Partial<TransactionRow> = {},
  ): TransactionRow => {
    txnSeq += 1;
    const p = payMap.get(payeeName);
    const t: TransactionRow = {
      id: `${budgetId}-txn-${txnSeq}`,
      budgetId,
      accountId,
      postedDate,
      amountMinor,
      payeeId: p?.id ?? null,
      rawPayee: payeeName,
      normalizedPayee: p?.normalizedName ?? payeeName.toLowerCase(),
      memo: '',
      isCleared: 1,
      isReconciled: 0,
      pending: 0,
        isOpeningBalance: 0,
      externalId: null,
      pendingTransactionId: null,
      importHash: null,
      importBatchId: null,
      transferPairId: null,
      categoryId,
      plaidPfcPrimary: null,
      plaidPfcDetailed: null,
      userEditedFieldsJson: '{}',
      sourceDeletedAt: null,
      reviewStatus: 'ok',
      createdAt: now,
      updatedAt: now,
      ...opts,
      source: opts.source ?? 'manual',
    };
    state.txns.push(t);
    return t;
  };
  const addTransfer = (fromAcct: string, toAcct: string, date: string, amount: number, memo = 'Transfer') => {
    txnSeq += 1;
    const pairId = `${budgetId}-xfer-${txnSeq}`;
    addTxn(fromAcct, date, 'Transfer', -amount, null, { transferPairId: pairId, memo });
    addTxn(toAcct, date, 'Transfer', amount, null, { transferPairId: pairId, memo });
  };

  // Opening balance rows.
  addTxn(aChecking.id, startDate, 'Opening Balance', 250000, cIncome.id, {
    isOpeningBalance: 1,
    memo: 'Opening Balance',
  });
  addTxn(aSavings.id, startDate, 'Opening Balance', 1200000, cIncome.id, {
    isOpeningBalance: 1,
    memo: 'Opening Balance',
  });
  addTxn(aCC.id, startDate, 'Opening Balance', -45000, cUncat.id, {
    isOpeningBalance: 1,
    memo: 'Opening Balance',
  });

  const rand = lcg(20261227);
  for (let m = 0; m < months.length; m++) {
    const ym = months[m];
    const [y, mo] = ym.split('-').map(Number);
    // Salary on 1st and 15th (each 180,000 minor -> 3,600/month total).
    addTxn(aChecking.id, iso(y, mo, 1), 'Acme Corp Payroll', 180000, cIncome.id, { source: 'demo' });
    addTxn(aChecking.id, iso(y, mo, 15), 'Acme Corp Payroll', 180000, cIncome.id, { source: 'demo' });
    addTxn(aChecking.id, iso(y, mo, 2), 'Sunrise Apartments', -145000, cHousing.id, { source: 'demo' });
    addTxn(aChecking.id, iso(y, mo, 8), 'City Power & Water', -(8500 + Math.floor(rand() * 3000)), cUtilities.id, { source: 'demo' });
    addTxn(aChecking.id, iso(y, mo, 10), 'FiberNet Internet', -6900, cInternet.id, { source: 'demo' });

    for (let w = 0; w < 4; w++) {
      const day = 3 + w * 7;
      addTxn(aChecking.id, iso(y, mo, day), 'FreshMart Supermarket', -(11000 + Math.floor(rand() * 4500)), cGroceries.id, { source: 'demo' });
      addTxn(aChecking.id, iso(y, mo, day + 1), 'Metro Transit', -2500, cTransport.id, { source: 'demo' });
      addTxn(aChecking.id, iso(y, mo, day + 2), 'Shell Gas Station', -4800, cFuel.id, { source: 'demo' });
      addTxn(aChecking.id, iso(y, mo, day + 4), 'Bean There Coffee', -850, cCoffee.id, { source: 'demo' });
    }
    // Costco split on month 0 (Groceries + Household Goods) and CC refund on month 1.
    if (m === 0) {
      const parent = addTxn(aCC.id, iso(y, mo, 12), 'Costco Wholesale', -18640, cGroceries.id, { source: 'demo' });
      const sp1 = {
        id: `${parent.id}-sp1`,
        transactionId: parent.id,
        categoryId: cGroceries.id,
        amountMinor: -12040,
        memo: 'Groceries',
        sortOrder: 0,
      };
      const sp2 = {
        id: `${parent.id}-sp2`,
        transactionId: parent.id,
        categoryId: cHousehold.id,
        amountMinor: -6600,
        memo: 'Household',
        sortOrder: 1,
      };
      // Ensure splits sum to parent amountMinor (negative outflow).
      sp1.amountMinor = -12040;
      state.splits.push(sp1, sp2);
    }
    if (m === 1) {
      addTxn(aCC.id, iso(y, mo, 14), 'Bistro Basil', 2150, cDining.id, { source: 'demo', memo: 'Refund for cancelled reservation' });
    }

    // Credit card spending: overspent dining in month index 2.
    const diningCount = m === 2 ? 12 : 3;
    for (let d = 0; d < diningCount; d++) {
      addTxn(aCC.id, iso(y, mo, (d * 2) % 27 + 1), d % 2 === 0 ? 'Bistro Basil' : 'Noodle Box Express', m === 2 ? -8900 : -(2200 + Math.floor(rand() * 1800)), cDining.id, { source: 'demo' });
    }
    addTxn(aCC.id, iso(y, mo, 6), 'StreamFlix', -1599, cSubs.id, { source: 'demo' });
    addTxn(aCC.id, iso(y, mo, 16), 'Cinema Palace', -3200, cFun.id, { source: 'demo' });

    // Savings contribution & CC payment transfers.
    addTransfer(aChecking.id, aSavings.id, iso(y, mo, 3), 40000, 'Monthly savings');
    addTransfer(aChecking.id, aCC.id, iso(y, mo, 20), m === 2 ? 120000 : 45000, 'Credit card payment');
  }

  // Seed allocations for all 6 months and mirror month summaries.
  for (const ym of months) {
    state.months.push({
      id: `${budgetId}-bm-${ym}`,
      month: ym,
      incomeHeldMinor: null,
      notes: '',
    });
    const allocTargets: [Category, number][] = [
      [cHousing, 145000],
      [cUtilities, 12000],
      [cInternet, 6900],
      [cGroceries, 60000],
      [cDining, m2Dining(ym, months) ? 10000 : 30000],
      [cTransport, 12000],
      [cFuel, 20000],
      [cHealth, 8000],
      [cHousehold, 10000],
      [cFun, 15000],
      [cTravel, 20000],
      [cShopping, 10000],
      [cSubs, 4000],
      [cCoffee, 4000],
      [cClothing, 6000],
      [cEmergency, 40000],
      [cVacation, 25000],
      [cHomeMaint, 15000],
    ];
    for (const [cat, amount] of allocTargets) {
      state.allocs.push({
        budgetMonthId: `${budgetId}-bm-${ym}`,
        month: ym,
        categoryId: cat.id,
        budgetedMinor: amount,
      });
    }
  }

  const budget: Budget = {
    id: budgetId,
    name: DEMO_BUDGET_NAME,
    currencyCode: 'USD',
    createdAt: now,
    settingsJson: JSON.stringify({
      overspendingPolicy: 'subtract-from-next-month-to-budget',
      isDemo: true,
    }),
    revision: 0,
    epochMonth: startDate.slice(0, 7),
  };
  return { budget, state };
}

function m2Dining(ym: string, months: string[]): boolean {
  return months[2] === ym;
}

export function filterOutDemoBudgets(budgets: Budget[]): { kept: Budget[]; removed: Budget[] } {
  const removed = budgets.filter((b) => isDemoBudget(b));
  const kept = budgets.filter((b) => !isDemoBudget(b));
  return { kept, removed };
}
