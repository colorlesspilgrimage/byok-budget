import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { MockIpc } from '../lib/mockIpc';
import { currentYm, formatMoneyMinor, monthLabel, shiftMonth } from '../lib/money';
import { ReportsView } from '../components/reports';

const BUDGET_ID = 'mock-budget-personal';

async function seedCashFlowAndGroceries(ipc: MockIpc) {
  const month = currentYm();
  const account = await ipc.createAccount({
    budgetId: BUDGET_ID,
    type: 'checking',
    name: 'Checking',
    startingBalanceMinor: 0,
    startingBalanceDate: `${month}-01`,
  });
  const tree = await ipc.listCategoryTree(BUDGET_ID);
  const incomeCat = tree.categories.find((c) => c.isIncome === 1)!;
  const groceries = tree.categories.find((c) => c.name === 'Groceries')!;

  await ipc.createTransaction({
    budgetId: BUDGET_ID,
    accountId: account.id,
    postedDate: `${month}-05`,
    amountMinor: 500000,
    payeeName: 'Employer',
    categoryId: incomeCat.id,
  });
  await ipc.createTransaction({
    budgetId: BUDGET_ID,
    accountId: account.id,
    postedDate: `${month}-10`,
    amountMinor: -120000,
    payeeName: 'Market',
    categoryId: groceries.id,
  });
  await ipc.setAllocation(BUDGET_ID, month, groceries.id, 150000);
  return { month, accountId: account.id, incomeCatId: incomeCat.id, groceriesId: groceries.id };
}

function getSummaryValues() {
  return {
    income: screen.getByTestId('summary-income').textContent,
    spending: screen.getByTestId('summary-spending').textContent,
    net: screen.getByTestId('summary-net').textContent,
  };
}

describe('ReportsView', () => {
  it('renders cash flow summaries, chart, table, and category spending figures', async () => {
    const ipc = new MockIpc();
    const { month } = await seedCashFlowAndGroceries(ipc);

    render(<ReportsView ipc={ipc} budgetId={BUDGET_ID} currencyCode="USD" />);

    await waitFor(() => {
      expect(getSummaryValues()).toEqual({
        income: formatMoneyMinor(500000, 'USD'),
        spending: formatMoneyMinor(120000, 'USD'),
        net: formatMoneyMinor(380000, 'USD'),
      });
    });

    expect(screen.getByRole('img', { name: 'Cash flow bar chart' })).toBeInTheDocument();

    const cashTable = screen.getByRole('table', { name: 'Monthly cash flow' });
    const monthRow = within(cashTable).getByText(monthLabel(month)).closest('tr')!;
    expect(within(monthRow).getByText('$5,000.00')).toBeInTheDocument();
    expect(within(monthRow).getByText('$1,200.00')).toBeInTheDocument();
    expect(within(monthRow).getByText('$3,800.00')).toBeInTheDocument();

    const spendingTable = screen.getByRole('table', { name: /^Spending by category for/ });
    const groceryRow = (await within(spendingTable).findByText('Groceries')).closest('tr')!;
    expect(within(groceryRow).getByText('$1,500.00')).toBeInTheDocument();
    expect(within(groceryRow).getByText('$1,200.00')).toBeInTheDocument();
    expect(within(groceryRow).getByText('$300.00')).toBeInTheDocument();

    // Totals footer: budgeted 1500, spent 1200, remaining 300.
    const footerRow = spendingTable.querySelector('tfoot tr') as HTMLElement;
    expect(within(footerRow).getByText('$1,500.00')).toBeInTheDocument();
    expect(within(footerRow).getByText('$1,200.00')).toBeInTheDocument();
    expect(within(footerRow).getByText('$300.00')).toBeInTheDocument();
  });

  it('updates cash flow window and spending month navigation', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const { month, accountId, incomeCatId } = await seedCashFlowAndGroceries(ipc);

    // Extra income 4 months ago: included in 6-month window, excluded from 3-month window.
    await ipc.createTransaction({
      budgetId: BUDGET_ID,
      accountId,
      postedDate: `${shiftMonth(month, -4)}-15`,
      amountMinor: 200000,
      payeeName: 'Bonus',
      categoryId: incomeCatId,
    });

    render(<ReportsView ipc={ipc} budgetId={BUDGET_ID} currencyCode="USD" />);

    await waitFor(() => {
      expect(getSummaryValues().income).toBe('$7,000.00');
    });

    await user.selectOptions(screen.getByLabelText('Cash flow months'), '3');
    await waitFor(() => {
      expect(getSummaryValues().income).toBe('$5,000.00');
    });
    const cashTable = screen.getByRole('table', { name: 'Monthly cash flow' });
    expect(within(cashTable).getAllByRole('row')).toHaveLength(4); // header + 3 months

    // Navigate spending month to a month with no budget/spend, then back.
    await user.click(screen.getByRole('button', { name: 'Previous month' }));
    expect(await screen.findByText('No spending in this month')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Next month' }));
    const spendingTable = screen.getByRole('table', { name: /^Spending by category for/ });
    await waitFor(() => {
      const row = within(spendingTable).getByText('Groceries').closest('tr')!;
      expect(within(row).getByText('$1,200.00')).toBeInTheDocument();
    });

    // Direct month input change also refetches category spending.
    fireEvent.change(screen.getByLabelText('Spending month'), {
      target: { value: shiftMonth(month, -1) },
    });
    expect(await screen.findByText('No spending in this month')).toBeInTheDocument();
  });

  it('renders empty/zero state cleanly when there are no transactions', async () => {
    const ipc = new MockIpc();
    render(<ReportsView ipc={ipc} budgetId={BUDGET_ID} currencyCode="USD" />);

    expect(await screen.findByText('No spending in this month')).toBeInTheDocument();
    expect(getSummaryValues()).toEqual({ income: '$0.00', spending: '$0.00', net: '$0.00' });
    expect(screen.getByRole('img', { name: 'Cash flow bar chart' })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('shows an alert on IPC errors and handles missing budgetId gracefully', async () => {
    const ipc = new MockIpc();
    ipc.getCashFlowReport = () => Promise.reject(new Error('boom'));
    render(<ReportsView ipc={ipc} budgetId={BUDGET_ID} currencyCode="USD" />);
    expect(await screen.findByRole('alert')).toHaveTextContent('boom');

    render(<ReportsView ipc={new MockIpc()} budgetId="" currencyCode="USD" />);
    expect(screen.getByText('Select a budget to view reports.')).toBeInTheDocument();
  });
});
