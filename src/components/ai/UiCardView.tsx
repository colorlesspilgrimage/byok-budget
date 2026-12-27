import type { JSX } from 'react';
import type { IpcBridge } from '../../lib/ipc';
import { formatMoneyMinor } from '../../lib/money';
import type { AiProposalView, UiCard } from '../../types';
import { Badge } from '../ui/badge';
import { Card, CardContent, CardHeader } from '../ui/card';
import { ProposalCard } from './ProposalCard';

export function UiCardView({
  card,
  currencyCode = 'USD',
  ipc,
  onProposalChanged,
}: {
  card: UiCard;
  currencyCode?: string;
  ipc?: IpcBridge;
  onProposalChanged?: (proposal: AiProposalView) => void;
}): JSX.Element {
  if (card.kind === 'proposal') {
    if (ipc) {
      return (
        <ProposalCard
          ipc={ipc}
          proposal={card.proposal}
          currencyCode={currencyCode}
          onChanged={onProposalChanged}
        />
      );
    }
    return (
      <Card data-testid="ui-card-proposal" className="text-sm">
        <CardContent className="space-y-1 p-4">
          <div className="flex items-center justify-between gap-2">
            <span className="font-semibold text-slate-900 dark:text-slate-100">
              {card.proposal.title}
            </span>
            <Badge variant="accent">{card.proposal.status}</Badge>
          </div>
          <p className="whitespace-pre-wrap text-xs text-slate-500 dark:text-slate-400">
            {card.proposal.rationale}
          </p>
        </CardContent>
      </Card>
    );
  }

  if (card.kind === 'budget_summary') {
    const d = card.data;
    const cur = d.currencyCode || currencyCode;
    return (
      <Card data-testid="ui-card-budget_summary" className="text-xs">
        <CardHeader
          title={`Budget summary · ${d.month}`}
          action={
            <Badge variant={d.masterIdentityOk ? 'success' : 'warning'}>
              {d.masterIdentityOk ? 'Balanced' : 'Out of balance'}
            </Badge>
          }
        />
        <CardContent className="space-y-3 p-4">
          <dl className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Ready to Assign</dt>
              <dd className="text-sm font-semibold text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.rtaMinor, cur)}
              </dd>
            </div>
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Budgeted</dt>
              <dd className="font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.budgetedTotalMinor, cur)}
              </dd>
            </div>
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Available</dt>
              <dd className="font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.availableTotalMinor, cur)}
              </dd>
            </div>
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Income</dt>
              <dd className="font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.incomeMinor, cur)}
              </dd>
            </div>
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Activity</dt>
              <dd className="font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.activityTotalMinor, cur)}
              </dd>
            </div>
            <div>
              <dt className="text-slate-500 dark:text-slate-400">Held / Cash</dt>
              <dd className="font-medium text-slate-900 dark:text-slate-100">
                {formatMoneyMinor(d.heldMinor, cur)} / {formatMoneyMinor(d.cashTotalMinor, cur)}
              </dd>
            </div>
          </dl>
          {d.overspent.length > 0 && (
            <div className="rounded-lg bg-amber-50 p-2 text-amber-800 dark:bg-amber-950 dark:text-amber-200">
              <p className="font-semibold">Overspent categories</p>
              <ul className="mt-1 space-y-0.5">
                {d.overspent.map((c) => (
                  <li key={c.categoryId}>
                    {c.name}: {formatMoneyMinor(c.availableMinor, cur)}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {d.largestBudgeted.length > 0 && (
            <div>
              <p className="mb-1 font-semibold text-slate-700 dark:text-slate-200">Largest envelopes</p>
              <ul className="space-y-0.5">
                {d.largestBudgeted.slice(0, 5).map((c) => (
                  <li key={c.categoryId} className="flex justify-between gap-2">
                    <span className="text-slate-700 dark:text-slate-300">{c.name}</span>
                    <span className="text-slate-600 dark:text-slate-400">
                      {formatMoneyMinor(c.budgetedMinor, cur)} budgeted ·{' '}
                      {formatMoneyMinor(c.availableMinor, cur)} available
                    </span>
                  </li>
                ))}
              </ul>
            </div>
          )}
        </CardContent>
      </Card>
    );
  }

  if (card.kind === 'category_spending') {
    const d = card.data;
    return (
      <Card data-testid="ui-card-category_spending" className="text-xs">
        <CardHeader
          title="Category spending"
          description={`${d.monthFrom} to ${d.monthTo}`}
        />
        <CardContent className="p-4">
          {d.categories.length === 0 ? (
            <p className="text-slate-500 dark:text-slate-400">No category spending in this range.</p>
          ) : (
            <table className="w-full text-left">
              <thead className="text-slate-500 dark:text-slate-400">
                <tr>
                  <th className="py-1 pr-3">Category</th>
                  <th className="py-1 pr-3">Total spend</th>
                  <th className="py-1">Monthly avg</th>
                </tr>
              </thead>
              <tbody>
                {d.categories.map((c) => (
                  <tr key={c.categoryId} className="border-t border-slate-100 dark:border-slate-800">
                    <td className="py-1.5 pr-3">
                      <span className="font-medium text-slate-800 dark:text-slate-200">
                        {c.categoryName}
                      </span>{' '}
                      <span className="text-slate-400">({c.groupName})</span>
                    </td>
                    <td className="py-1.5 pr-3">{formatMoneyMinor(c.totalSpendMinor, currencyCode)}</td>
                    <td className="py-1.5">
                      {formatMoneyMinor(c.averageMonthlySpendMinor, currencyCode)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </CardContent>
      </Card>
    );
  }

  if (card.kind === 'transactions') {
    const d = card.data;
    return (
      <Card data-testid="ui-card-transactions" className="text-xs">
        <CardHeader
          title={`Transactions (${d.totalCount})`}
          description={d.truncated ? 'Results truncated to the first items.' : undefined}
        />
        <CardContent className="p-4">
          {d.items.length === 0 ? (
            <p className="text-slate-500 dark:text-slate-400">No matching transactions.</p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-left">
                <thead className="text-slate-500 dark:text-slate-400">
                  <tr>
                    <th className="py-1 pr-3">Date</th>
                    <th className="py-1 pr-3">Payee</th>
                    <th className="py-1 pr-3">Category</th>
                    <th className="py-1 pr-3">Account</th>
                    <th className="py-1 text-right">Amount</th>
                  </tr>
                </thead>
                <tbody>
                  {d.items.map((t) => (
                    <tr key={t.id} className="border-t border-slate-100 dark:border-slate-800">
                      <td className="py-1.5 pr-3 whitespace-nowrap">{t.date}</td>
                      <td className="py-1.5 pr-3 font-medium text-slate-800 dark:text-slate-200">
                        {t.payee}
                        {t.memo ? <span className="block text-[11px] font-normal text-slate-400">{t.memo}</span> : null}
                      </td>
                      <td className="py-1.5 pr-3">{t.categoryName || 'Uncategorized'}</td>
                      <td className="py-1.5 pr-3">{t.accountName}</td>
                      <td className="py-1.5 text-right whitespace-nowrap">
                        {formatMoneyMinor(t.amountMinor, currencyCode)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </CardContent>
      </Card>
    );
  }

  if (card.kind === 'upcoming_bills') {
    const d = card.data;
    return (
      <Card data-testid="ui-card-upcoming_bills" className="text-xs">
        <CardHeader title="Upcoming bills" description={`Next ${d.daysAhead} days`} />
        <CardContent className="p-4">
          {d.bills.length === 0 ? (
            <p className="text-slate-500 dark:text-slate-400">No recurring bills detected.</p>
          ) : (
            <ul className="space-y-2">
              {d.bills.map((b) => (
                <li
                  key={`${b.payee}-${b.expectedNextDate}`}
                  className="flex flex-wrap items-center justify-between gap-2"
                >
                  <div>
                    <span className="font-medium text-slate-800 dark:text-slate-200">{b.payee}</span>{' '}
                    <span className="text-slate-400">({b.cadence})</span>
                    <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                      Expected {b.expectedNextDate} · {b.occurrences} occurrences
                    </span>
                  </div>
                  <span className="font-semibold text-slate-900 dark:text-slate-100">
                    {formatMoneyMinor(b.typicalAmountMinor, currencyCode)}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </CardContent>
      </Card>
    );
  }

  const d = card.data;
  return (
    <Card data-testid="ui-card-simulation" className="text-xs">
      <CardHeader title={`Budget simulation · ${d.month}`} description="Simulation only — nothing saved" />
      <CardContent className="space-y-2 p-4">
        <div className="flex flex-wrap gap-4">
          <span>
            Ready to Assign: {formatMoneyMinor(d.currentRtaMinor, currencyCode)} →{' '}
            <strong>{formatMoneyMinor(d.resultingRtaMinor, currencyCode)}</strong>
          </span>
          <span>
            Budgeted: {formatMoneyMinor(d.currentBudgetedTotalMinor, currencyCode)} →{' '}
            <strong>{formatMoneyMinor(d.resultingBudgetedTotalMinor, currencyCode)}</strong>
          </span>
        </div>
        <ul className="space-y-0.5">
          {d.deltas.map((item) => (
            <li key={item.categoryId} className="flex flex-wrap justify-between gap-2">
              <span className="font-medium text-slate-800 dark:text-slate-200">{item.categoryName}</span>
              <span>
                {formatMoneyMinor(item.currentBudgetedMinor, currencyCode)} →{' '}
                {formatMoneyMinor(item.proposedBudgetedMinor, currencyCode)} (
                {formatMoneyMinor(item.deltaMinor, currencyCode, true)})
              </span>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
