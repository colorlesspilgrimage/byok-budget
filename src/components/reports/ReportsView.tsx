import { useEffect, useState } from 'react';
import type { CashFlowMonthPoint, CategorySpendingRow } from '../../types';
import { formatIpcError, type IpcBridge } from '../../lib/ipc';
import { currentYm, formatMoneyMinor, monthLabel, shiftMonth } from '../../lib/money';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';
import { Input, Select } from '../ui/input';
import { useOptionalWorkspace, useResolvedIpc } from '../../lib/workspace';

const WINDOW_OPTIONS = [3, 6, 12] as const;

export function ReportsView({
  ipc: ipcProp,
  budgetId: budgetIdProp,
  currencyCode: currencyCodeProp,
}: {
  ipc?: IpcBridge;
  budgetId?: string;
  currencyCode?: string;
}) {
  const ws = useOptionalWorkspace();
  const ipc = useResolvedIpc(ipcProp);
  const budgetId = budgetIdProp ?? ws?.budgetId ?? '';
  const currencyCode = currencyCodeProp ?? ws?.currencyCode ?? 'USD';
  const [endMonth, setEndMonth] = useState<string>(() => currentYm());
  const [months, setMonths] = useState<number>(6);
  const [spendingMonth, setSpendingMonth] = useState<string>(() => currentYm());

  const [points, setPoints] = useState<CashFlowMonthPoint[]>([]);
  const [cashFlowLoading, setCashFlowLoading] = useState(false);
  const [cashFlowError, setCashFlowError] = useState<string | null>(null);

  const [rows, setRows] = useState<CategorySpendingRow[]>([]);
  const [spendingLoading, setSpendingLoading] = useState(false);
  const [spendingError, setSpendingError] = useState<string | null>(null);

  useEffect(() => {
    if (!budgetId) return;
    let cancelled = false;
    setCashFlowLoading(true);
    setCashFlowError(null);
    ipc
      .getCashFlowReport(budgetId, endMonth, months)
      .then((data) => {
        if (!cancelled) setPoints(data);
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setPoints([]);
          setCashFlowError(formatIpcError(err));
        }
      })
      .finally(() => {
        if (!cancelled) setCashFlowLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [ipc, budgetId, endMonth, months]);

  useEffect(() => {
    if (!budgetId) return;
    let cancelled = false;
    setSpendingLoading(true);
    setSpendingError(null);
    ipc
      .getSpendingByCategory(budgetId, spendingMonth)
      .then((data) => {
        if (!cancelled) setRows(data);
      })
      .catch((err: unknown) => {
        if (!cancelled) {
          setRows([]);
          setSpendingError(formatIpcError(err));
        }
      })
      .finally(() => {
        if (!cancelled) setSpendingLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [ipc, budgetId, spendingMonth]);

  const cashFlowPoints = budgetId ? points : [];
  const spendingRows = budgetId ? rows : [];
  const totalIncome = cashFlowPoints.reduce((acc, p) => acc + p.incomeMinor, 0);
  const totalSpending = cashFlowPoints.reduce((acc, p) => acc + p.spendingMinor, 0);
  const netCashFlow = totalIncome - totalSpending;

  const visibleSpendingRows = spendingRows.filter(
    (r) => r.spentMinor !== 0 || r.budgetedMinor !== 0,
  );
  const totalBudgeted = spendingRows.reduce((acc, r) => acc + r.budgetedMinor, 0);
  const totalSpent = spendingRows.reduce((acc, r) => acc + r.spentMinor, 0);
  const totalRemaining = totalBudgeted - totalSpent;

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-xl font-semibold text-slate-900 dark:text-slate-100">Reports</h1>
        <p className="text-sm text-slate-500 dark:text-slate-400">
          Cash flow trends and envelope spending by category.
        </p>
      </div>

      {!budgetId && (
        <p className="rounded-lg border border-slate-200 bg-white p-4 text-sm text-slate-600 dark:border-slate-800 dark:bg-slate-900 dark:text-slate-300">
          Select a budget to view reports.
        </p>
      )}

      <Card>
        <CardHeader
          title="Cash flow"
          description="Income and spending on cash accounts for the selected window."
          action={
            <div className="flex flex-wrap items-center gap-3">
              <div className="flex items-center gap-2">
                <label
                  htmlFor="cash-flow-months"
                  className="text-xs font-medium text-slate-600 dark:text-slate-300"
                >
                  Window
                </label>
                <Select
                  id="cash-flow-months"
                  aria-label="Cash flow months"
                  value={String(months)}
                  onChange={(e) => setMonths(Number(e.target.value))}
                >
                  {WINDOW_OPTIONS.map((n) => (
                    <option key={n} value={String(n)}>
                      Last {n} months
                    </option>
                  ))}
                </Select>
              </div>
              <div className="flex items-center gap-2">
                <label
                  htmlFor="cash-flow-end-month"
                  className="text-xs font-medium text-slate-600 dark:text-slate-300"
                >
                  End month
                </label>
                <Input
                  id="cash-flow-end-month"
                  type="month"
                  aria-label="Cash flow end month"
                  className="w-auto"
                  value={endMonth}
                  onChange={(e) => {
                    if (e.target.value) setEndMonth(e.target.value);
                  }}
                />
              </div>
            </div>
          }
        />
        <CardContent className="space-y-6">
          {cashFlowError && (
            <div
              role="alert"
              className="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700 dark:border-red-900 dark:bg-red-950 dark:text-red-300"
            >
              {cashFlowError}
            </div>
          )}
          {cashFlowLoading && (
            <p role="status" className="text-xs text-slate-500 dark:text-slate-400">
              Loading cash flow…
            </p>
          )}

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <SummaryCard
              label="Total income"
              value={formatMoneyMinor(totalIncome, currencyCode)}
              testId="summary-income"
            />
            <SummaryCard
              label="Total spending"
              value={formatMoneyMinor(totalSpending, currencyCode)}
              testId="summary-spending"
            />
            <SummaryCard
              label="Net cash flow"
              value={formatMoneyMinor(netCashFlow, currencyCode)}
              testId="summary-net"
              valueClassName={
                netCashFlow > 0
                  ? 'text-emerald-600 dark:text-emerald-400'
                  : netCashFlow < 0
                    ? 'text-red-600 dark:text-red-400'
                    : 'text-slate-900 dark:text-slate-100'
              }
            />
          </div>

          <CashFlowChart points={cashFlowPoints} currencyCode={currencyCode} />

          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <caption className="sr-only">Monthly cash flow</caption>
              <thead>
                <tr className="border-b border-slate-200 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-800 dark:text-slate-400">
                  <th scope="col" className="py-2 pr-4 font-medium">
                    Month
                  </th>
                  <th scope="col" className="py-2 px-4 text-right font-medium">
                    Income
                  </th>
                  <th scope="col" className="py-2 px-4 text-right font-medium">
                    Spending
                  </th>
                  <th scope="col" className="py-2 pl-4 text-right font-medium">
                    Net
                  </th>
                </tr>
              </thead>
              <tbody>
                {cashFlowPoints.map((p) => (
                  <tr
                    key={p.month}
                    className="border-b border-slate-100 last:border-0 dark:border-slate-800/70"
                  >
                    <th
                      scope="row"
                      className="py-2 pr-4 font-medium text-slate-800 dark:text-slate-200"
                    >
                      {monthLabel(p.month)}
                    </th>
                    <td className="py-2 px-4 text-right tabular-nums text-slate-700 dark:text-slate-300">
                      {formatMoneyMinor(p.incomeMinor, currencyCode)}
                    </td>
                    <td className="py-2 px-4 text-right tabular-nums text-slate-700 dark:text-slate-300">
                      {formatMoneyMinor(p.spendingMinor, currencyCode)}
                    </td>
                    <td
                      className={`py-2 pl-4 text-right font-medium tabular-nums ${
                        p.netMinor < 0
                          ? 'text-red-600 dark:text-red-400'
                          : 'text-slate-900 dark:text-slate-100'
                      }`}
                    >
                      {formatMoneyMinor(p.netMinor, currencyCode)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </CardContent>
      </Card>

      <Card>
        <CardHeader
          title="Spending by category"
          description={`Budgeted vs. spent envelopes for ${monthLabel(spendingMonth)}.`}
          action={
            <div className="flex flex-wrap items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                aria-label="Previous month"
                onClick={() => setSpendingMonth((m) => shiftMonth(m, -1))}
              >
                Previous month
              </Button>
              <Input
                type="month"
                aria-label="Spending month"
                className="w-auto"
                value={spendingMonth}
                onChange={(e) => {
                  if (e.target.value) setSpendingMonth(e.target.value);
                }}
              />
              <Button
                size="sm"
                variant="secondary"
                aria-label="Next month"
                onClick={() => setSpendingMonth((m) => shiftMonth(m, 1))}
              >
                Next month
              </Button>
            </div>
          }
        />
        <CardContent className="space-y-4">
          {spendingError && (
            <div
              role="alert"
              className="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-sm text-red-700 dark:border-red-900 dark:bg-red-950 dark:text-red-300"
            >
              {spendingError}
            </div>
          )}
          {spendingLoading && (
            <p role="status" className="text-xs text-slate-500 dark:text-slate-400">
              Loading category spending…
            </p>
          )}

          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <caption className="sr-only">Spending by category for {monthLabel(spendingMonth)}</caption>
              <thead>
                <tr className="border-b border-slate-200 text-xs uppercase tracking-wide text-slate-500 dark:border-slate-800 dark:text-slate-400">
                  <th scope="col" className="py-2 pr-4 font-medium">
                    Category
                  </th>
                  <th scope="col" className="py-2 px-4 font-medium">
                    Group
                  </th>
                  <th scope="col" className="py-2 px-4 text-right font-medium">
                    Budgeted
                  </th>
                  <th scope="col" className="py-2 px-4 text-right font-medium">
                    Spent
                  </th>
                  <th scope="col" className="py-2 pl-4 text-right font-medium" title="Budgeted minus net spent (refunds reduce net spent)">
                    Remaining
                  </th>
                </tr>
              </thead>
              <tbody>
                {visibleSpendingRows.length === 0 ? (
                  <tr>
                    <td
                      colSpan={5}
                      className="py-8 text-center text-sm text-slate-500 dark:text-slate-400"
                    >
                      No spending in this month
                    </td>
                  </tr>
                ) : (
                  visibleSpendingRows.map((r) => {
                    const remaining = r.budgetedMinor - r.spentMinor;
                    const pct =
                      r.budgetedMinor > 0
                        ? Math.min(100, Math.max(0, (r.spentMinor / r.budgetedMinor) * 100))
                        : r.spentMinor > 0
                          ? 100
                          : 0;
                    const barColor =
                      r.spentMinor > r.budgetedMinor
                        ? 'bg-red-500'
                        : r.budgetedMinor > 0 && pct > 85
                          ? 'bg-amber-500'
                          : 'bg-teal-600';
                    return (
                      <tr
                        key={r.categoryId}
                        className="border-b border-slate-100 last:border-0 dark:border-slate-800/70"
                      >
                        <td className="py-2.5 pr-4">
                          <div className="font-medium text-slate-800 dark:text-slate-200">
                            {r.categoryName}
                          </div>
                          <div
                            aria-hidden="true"
                            className="mt-1.5 h-1.5 w-full max-w-[160px] overflow-hidden rounded-full bg-slate-100 dark:bg-slate-800"
                          >
                            <div
                              className={`h-full rounded-full ${barColor}`}
                              style={{ width: `${pct}%` }}
                            />
                          </div>
                        </td>
                        <td className="py-2.5 px-4 text-slate-500 dark:text-slate-400">
                          {r.groupName}
                        </td>
                        <td className="py-2.5 px-4 text-right tabular-nums text-slate-700 dark:text-slate-300">
                          {formatMoneyMinor(r.budgetedMinor, currencyCode)}
                        </td>
                        <td className="py-2.5 px-4 text-right tabular-nums text-slate-700 dark:text-slate-300">
                          {formatMoneyMinor(r.spentMinor, currencyCode)}
                        </td>
                        <td
                          className={`py-2.5 pl-4 text-right tabular-nums ${
                            remaining < 0
                              ? 'text-red-600 dark:text-red-400'
                              : 'text-slate-700 dark:text-slate-300'
                          }`}
                        >
                          {formatMoneyMinor(remaining, currencyCode)}
                        </td>
                      </tr>
                    );
                  })
                )}
              </tbody>
              <tfoot>
                <tr className="border-t border-slate-200 font-semibold text-slate-900 dark:border-slate-700 dark:text-slate-100">
                  <th scope="row" className="py-2.5 pr-4">
                    Total
                  </th>
                  <td className="py-2.5 px-4" />
                  <td className="py-2.5 px-4 text-right tabular-nums">
                    {formatMoneyMinor(totalBudgeted, currencyCode)}
                  </td>
                  <td className="py-2.5 px-4 text-right tabular-nums">
                    {formatMoneyMinor(totalSpent, currencyCode)}
                  </td>
                  <td
                    className={`py-2.5 pl-4 text-right tabular-nums ${
                      totalRemaining < 0 ? 'text-red-600 dark:text-red-400' : ''
                    }`}
                  >
                    {formatMoneyMinor(totalRemaining, currencyCode)}
                  </td>
                </tr>
              </tfoot>
            </table>
          </div>
        </CardContent>
      </Card>
    </div>
  );
}

function SummaryCard({
  label,
  value,
  valueClassName = 'text-slate-900 dark:text-slate-100',
  testId,
}: {
  label: string;
  value: string;
  valueClassName?: string;
  testId: string;
}) {
  return (
    <div className="rounded-lg border border-slate-200 bg-slate-50/60 p-4 dark:border-slate-800 dark:bg-slate-950/40">
      <p className="text-xs font-medium uppercase tracking-wide text-slate-500 dark:text-slate-400">
        {label}
      </p>
      <p className={`mt-1.5 text-2xl font-semibold tabular-nums ${valueClassName}`} data-testid={testId}>
        {value}
      </p>
    </div>
  );
}

function CashFlowChart({
  points,
  currencyCode,
}: {
  points: CashFlowMonthPoint[];
  currencyCode: string;
}) {
  const width = 720;
  const height = 220;
  const padLeft = 16;
  const padRight = 16;
  const padTop = 16;
  const baselineY = height - 36;
  const plotHeight = baselineY - padTop;
  const plotWidth = width - padLeft - padRight;
  const maxValue = Math.max(
    1,
    ...points.map((p) => Math.max(0, p.incomeMinor, p.spendingMinor)),
  );
  const groupWidth = points.length > 0 ? plotWidth / points.length : plotWidth;
  const barWidth = Math.min(26, Math.max(4, groupWidth / 3.2));

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-end gap-4 text-xs text-slate-600 dark:text-slate-300">
        <span className="inline-flex items-center gap-1.5">
          <span className="inline-block h-2.5 w-2.5 rounded-sm bg-teal-600 dark:bg-teal-500" />
          Income
        </span>
        <span className="inline-flex items-center gap-1.5">
          <span className="inline-block h-2.5 w-2.5 rounded-sm bg-slate-400 dark:bg-slate-500" />
          Spending
        </span>
      </div>
      <svg
        viewBox={`0 0 ${width} ${height}`}
        role="img"
        aria-label="Cash flow bar chart"
        className="h-56 w-full overflow-visible"
        preserveAspectRatio="none"
      >
        <line
          x1={padLeft}
          x2={width - padRight}
          y1={baselineY}
          y2={baselineY}
          className="stroke-slate-300 dark:stroke-slate-700"
          strokeWidth={1}
        />
        {points.map((p, i) => {
          const groupCenter = padLeft + groupWidth * i + groupWidth / 2;
          const incomeH = (Math.max(0, p.incomeMinor) / maxValue) * plotHeight;
          const spendH = (Math.max(0, p.spendingMinor) / maxValue) * plotHeight;
          const incomeX = groupCenter - barWidth - 2;
          const spendX = groupCenter + 2;
          const label = monthLabel(p.month).split(' ')[0].slice(0, 3);
          return (
            <g key={p.month}>
              <title>{`${monthLabel(p.month)}: income ${formatMoneyMinor(p.incomeMinor, currencyCode)}, spending ${formatMoneyMinor(p.spendingMinor, currencyCode)}`}</title>
              <rect
                x={incomeX}
                y={baselineY - incomeH}
                width={barWidth}
                height={incomeH}
                rx={2}
                className="fill-teal-600 dark:fill-teal-500"
              />
              <rect
                x={spendX}
                y={baselineY - spendH}
                width={barWidth}
                height={spendH}
                rx={2}
                className="fill-slate-400 dark:fill-slate-500"
              />
              <text
                x={groupCenter}
                y={height - 12}
                textAnchor="middle"
                className="fill-slate-500 text-[11px] dark:fill-slate-400"
              >
                {label}
              </text>
            </g>
          );
        })}
      </svg>
    </div>
  );
}
