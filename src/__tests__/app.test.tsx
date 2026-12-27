import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { MockIpc } from '../lib/ipc';

describe('App budget selector and shell', () => {
  it('renders active budget and currency badge, switches budgets, and toggles theme', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    render(<App ipc={ipc} />);

    const selector = await screen.findByLabelText('Active budget');
    expect(await screen.findByRole('option', { name: 'Personal' })).toBeInTheDocument();
    expect(screen.getByText('USD', { selector: 'span' })).toBeInTheDocument();

    await user.type(screen.getByLabelText('Budget name'), 'Household');
    await user.selectOptions(screen.getByLabelText('Currency'), 'EUR');
    await user.click(screen.getByRole('button', { name: /Create/i }));

    await waitFor(() => {
      expect((screen.getByLabelText('Active budget') as HTMLSelectElement).value).not.toBe(
        'mock-budget-personal',
      );
    });
    expect(screen.getByRole('option', { name: 'Household' })).toBeInTheDocument();
    expect(screen.getAllByText('EUR').length).toBeGreaterThan(0);

    // Switch back to Personal via selector.
    await user.selectOptions(screen.getByLabelText('Active budget'), 'mock-budget-personal');
    expect((selector as HTMLSelectElement).value).toBe('mock-budget-personal');

    // Dark/light toggle
    await user.click(screen.getByRole('button', { name: 'Switch to dark theme' }));
    expect(document.documentElement.classList.contains('dark')).toBe(true);
    await user.click(screen.getByRole('button', { name: 'Switch to light theme' }));
    expect(document.documentElement.classList.contains('dark')).toBe(false);
  });

  it('shows honest milestone placeholders instead of fake charts for non-M0 tabs', async () => {
    const user = userEvent.setup();
    render(<App ipc={new MockIpc()} />);
    await screen.findByLabelText('Active budget');

    await user.click(screen.getByRole('button', { name: 'Transactions' }));
    expect(screen.getByText('Arrives in Milestone M1 & M2')).toBeInTheDocument();
    expect(screen.queryByRole('img')).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Accounts' }));
    expect(screen.getByText('Arrives in Milestone M1')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Reports' }));
    expect(screen.getByText('Arrives in Milestone M4')).toBeInTheDocument();
  });

  it('vault card saves secret, shows last4 badge only, checks existence and deletes', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const putSpy = vi.spyOn(ipc, 'secretPutStatus');
    render(<App ipc={ipc} />);

    await user.click(screen.getByRole('button', { name: 'Settings' }));
    expect(await screen.findByText('Secret Vault test')).toBeInTheDocument();
    expect(await screen.findByText('OS keychain')).toBeInTheDocument();

    const secretValue = 'sk-live-TEST-987654321';
    await user.clear(screen.getByLabelText('Entry label'));
    await user.type(screen.getByLabelText('Entry label'), 'my-test-key');
    await user.type(screen.getByLabelText('Secret value'), secretValue);
    await user.click(screen.getByRole('button', { name: 'Save secret' }));

    expect(putSpy).toHaveBeenCalledWith('my-test-key', secretValue);
    expect(await screen.findByText(/Stored · last4: 4321/)).toBeInTheDocument();

    // Full secret never appears anywhere in rendered DOM or input values.
    expect(document.body.textContent).not.toContain(secretValue);
    expect((screen.getByLabelText('Secret value') as HTMLInputElement).value).toBe('');

    await user.click(screen.getByRole('button', { name: 'Check exists' }));
    expect(await screen.findByText('Present in vault')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /Delete/ }));
    await waitFor(() => {
      expect(screen.queryByText(/Stored · last4:/)).not.toBeInTheDocument();
    });
    expect(screen.getByText('Not found in vault')).toBeInTheDocument();
  });
});
