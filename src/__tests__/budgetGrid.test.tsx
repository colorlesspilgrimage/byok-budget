import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BudgetGrid } from '../components/budget/BudgetGrid';
import { MockIpc } from '../lib/mockIpc';
import { formatMoneyMinor } from '../lib/money';

describe('BudgetGrid UI', () => {
  async function seeded() {
    const ipc = new MockIpc();
    const bid = (await ipc.listBudgets())[0].id;
    const chk = await ipc.createAccount({
      budgetId: bid,
      type: 'checking',
      name: 'Checking',
      startingBalanceMinor: 200000,
      startingBalanceDate: '2027-01-01',
    });
    void chk;
    return { ipc, bid };
  }

  it('edits Assigned inline with Enter, updates RTA/Available, and supports Undo', async () => {
    const user = userEvent.setup();
    const { ipc, bid } = await seeded();
    render(<BudgetGrid ipc={ipc} budgetId={bid} currencyCode="USD" initialMonth="2027-01" />);

    const editBtn = await screen.findByRole('button', { name: 'Edit budgeted for Groceries' });
    expect(screen.getByTestId('rta-value')).toHaveTextContent(formatMoneyMinor(200000, 'USD'));

    await user.click(editBtn);
    const input = screen.getByLabelText('Budgeted for Groceries');
    await user.clear(input);
    await user.type(input, '150.25');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(screen.getByTestId('rta-value')).toHaveTextContent(formatMoneyMinor(184975, 'USD'));
    });
    expect(
      (await ipc.getBudgetMonth(bid, '2027-01')).categories.find((c) => c.name === 'Groceries')!
        .budgetedMinor,
    ).toBe(15025);

    await user.click(screen.getByRole('button', { name: /Undo last change/i }));
    await waitFor(() => {
      expect(screen.getByTestId('rta-value')).toHaveTextContent(formatMoneyMinor(200000, 'USD'));
    });
  });

  it('sets hold reserve and navigates months', async () => {
    const user = userEvent.setup();
    const { ipc, bid } = await seeded();
    render(<BudgetGrid ipc={ipc} budgetId={bid} currencyCode="USD" initialMonth="2027-01" />);
    await screen.findByRole('button', { name: 'Edit budgeted for Groceries' });

    const holdInput = screen.getByLabelText('Hold reserve amount');
    await user.clear(holdInput);
    await user.type(holdInput, '250');
    await user.click(screen.getByRole('button', { name: 'Set hold' }));

    await waitFor(() => {
      expect(screen.getByTestId('held-value')).toHaveTextContent(formatMoneyMinor(25000, 'USD'));
    });
    // RTA drops by 25000: 200000 - 25000 = 175000.
    expect(screen.getByTestId('rta-value')).toHaveTextContent(formatMoneyMinor(175000, 'USD'));

    await user.click(screen.getByRole('button', { name: 'Next month' }));
    expect(await screen.findByText('February 2027')).toBeInTheDocument();
    // Feb inherits explicit hold 25000 from Jan dynamically.
    await waitFor(() => {
      expect(screen.getByTestId('held-value')).toHaveTextContent(formatMoneyMinor(25000, 'USD'));
    });
  });

  it('opens Move money dialog and moves budgeted funds into an envelope', async () => {
    const user = userEvent.setup();
    const { ipc, bid } = await seeded();
    render(<BudgetGrid ipc={ipc} budgetId={bid} currencyCode="USD" initialMonth="2027-01" />);
    await screen.findByRole('button', { name: 'Edit budgeted for Groceries' });

    await user.click(screen.getByRole('button', { name: 'Move money' }));
    const dialog = screen.getByRole('dialog', { name: 'Move money' });
    expect(dialog).toBeInTheDocument();

    await user.selectOptions(screen.getByLabelText('Move to'), [
      await (async () => {
        const tree = await ipc.listCategoryTree(bid);
        return tree.categories.find((c) => c.name === 'Groceries')!.id;
      })(),
    ]);
    await user.type(screen.getByLabelText('Move amount'), '40');
    await user.click(screen.getByRole('button', { name: 'Move funds' }));

    await waitFor(() => {
      expect(screen.getByTestId('rta-value')).toHaveTextContent(formatMoneyMinor(196000, 'USD'));
    });
  });

  it('shows floor validation error in role=alert when over-assigning RTA', async () => {
    const user = userEvent.setup();
    const { ipc, bid } = await seeded();
    render(<BudgetGrid ipc={ipc} budgetId={bid} currencyCode="USD" initialMonth="2027-01" />);

    await user.click(await screen.findByRole('button', { name: 'Edit budgeted for Groceries' }));
    const input = screen.getByLabelText('Budgeted for Groceries');
    await user.clear(input);
    await user.type(input, '9999');
    await user.keyboard('{Enter}');

    await waitFor(() => {
      expect(screen.getByRole('alert')).toHaveTextContent(/Ready to Assign/i);
    });
  });
});
