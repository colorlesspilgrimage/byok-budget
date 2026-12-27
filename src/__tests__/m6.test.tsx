import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { MockIpc } from '../lib/ipc';
import { OnboardingWizard } from '../components/onboarding/OnboardingWizard';

async function seedCheckingAccount(ipc: MockIpc) {
  await ipc.createAccount({
    budgetId: 'mock-budget-personal',
    type: 'checking',
    name: 'Everyday Checking',
    startingBalanceMinor: 100_000,
    startingBalanceDate: '2026-12-01',
  });
}

describe('M6 Onboarding Wizard', () => {
  it('auto-opens on fresh DB (flag false), creates budget, saves Plaid secret, keeps AI off by default, and finishes on budget', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await ipc.setAppFlag('onboarding_completed', 'false');

    render(<App ipc={ipc} />);
    const dialog = await screen.findByRole('dialog', { name: 'Onboarding guide' });
    expect(dialog).toBeInTheDocument();

    // Step 1: Create a new budget in EUR.
    await user.click(screen.getByLabelText('Create a new budget'));
    const nameInput = screen.getByLabelText('Budget name');
    await user.clear(nameInput);
    await user.type(nameInput, 'Household EUR');
    await user.selectOptions(screen.getByLabelText('Home currency'), 'EUR');
    await user.click(screen.getByRole('button', { name: 'Next' }));

    // Step 2: Start clean card.
    await user.click(screen.getByRole('button', { name: /Start clean/ }));

    // Step 3: Plaid credentials save via embedded card.
    await screen.findByLabelText(/Plaid client_id/);
    await user.type(screen.getByLabelText(/Plaid client_id/), 'test_client_123');
    const secretInput = screen.getByLabelText(/Plaid secret/) as HTMLInputElement;
    await user.type(secretInput, 'sandbox-secret-xyz-999');
    await user.click(screen.getByRole('button', { name: 'Save credentials' }));
    expect(await screen.findByText(/Plaid credentials saved/)).toBeInTheDocument();
    await waitFor(() => expect(secretInput.value).toBe(''));
    expect((await ipc.plaidGetConfig()).hasSecret).toBe(true);

    await user.click(screen.getByRole('button', { name: 'Next' }));

    // Step 4: Ollama default, no API key, AI master switch stays OFF unless checkbox checked.
    expect((await ipc.aiGetSettings()).enabled).toBe(false);
    await user.click(screen.getByRole('button', { name: 'Create provider' }));
    expect(await screen.findByText(/Provider created: Ollama/)).toBeInTheDocument();
    expect((await ipc.aiGetSettings()).enabled).toBe(false);

    await user.click(screen.getByRole('button', { name: 'Test connection (Probe)' }));
    expect(await screen.findByText('reachable')).toBeInTheDocument();
    expect(screen.getByText('structured output')).toBeInTheDocument();
    expect(screen.getByText(/latency \d+ ms/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Next' }));

    // Step 5: Summary + Finish.
    expect(await screen.findByText('Off by default')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Finish' }));

    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: 'Onboarding guide' })).not.toBeInTheDocument(),
    );
    expect((await ipc.getAppFlags()).onboarding_completed).toBe('true');
    const budgets = await ipc.listBudgets();
    const created = budgets.find((b) => b.name === 'Household EUR');
    expect(created?.currencyCode).toBe('EUR');
    expect(screen.getByRole('button', { name: 'Budget' }).getAttribute('aria-current')).toBe('page');
  });

  it('enables AI master switch only when Enable AI features is checked, and Skip AI for now leaves it off', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgets = await ipc.listBudgets();
    const onCompleted = vi.fn();
    const { unmount } = render(
      <OnboardingWizard ipc={ipc} budgets={budgets} onCompleted={onCompleted} />,
    );

    await user.click(screen.getByRole('button', { name: 'Next' }));
    await user.click(screen.getByRole('button', { name: /Connect banks with Plaid/ }));
    await user.click(await screen.findByRole('button', { name: 'Continue without Plaid' }));

    // First pass: Enable AI checked -> master switch turns true.
    await user.click(screen.getByLabelText('Enable AI features'));
    await user.click(screen.getByRole('button', { name: 'Create provider' }));
    await waitFor(async () => {
      expect((await ipc.aiGetSettings()).enabled).toBe(true);
    });

    // Skip AI for now -> master switch returns to false and advances to step 5.
    await user.click(screen.getByRole('button', { name: 'Skip AI for now' }));
    expect(await screen.findByText(/Off by default/)).toBeInTheDocument();
    expect((await ipc.aiGetSettings()).enabled).toBe(false);

    // Navigate back and skip without saving secret -> landing tab for Plaid is banks.
    await user.click(screen.getByRole('button', { name: 'Back' }));
    await user.click(screen.getByRole('button', { name: 'Back' }));
    await user.click(screen.getByRole('button', { name: 'Back' }));
    // Step 2 now: choose Plaid card again and finish via Continue without Plaid.
    await user.click(screen.getByRole('button', { name: /Connect banks with Plaid/ }));
    await screen.findByRole('button', { name: 'Continue without Plaid' });
    await user.click(screen.getByRole('button', { name: 'Continue without Plaid' }));
    await screen.findByRole('button', { name: 'Skip AI for now' });
    await user.click(screen.getByRole('button', { name: 'Skip AI for now' }));
    await user.click(screen.getByRole('button', { name: 'Finish' }));
    expect(onCompleted).toHaveBeenCalledWith(
      expect.objectContaining({ landingTab: 'banks' }),
    );
    unmount();
  });

  it('Skip button sets onboarding_completed true immediately; CSV landing tab is import', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await ipc.setAppFlag('onboarding_completed', 'false');
    const { unmount } = render(<App ipc={ipc} />);

    await screen.findByRole('dialog', { name: 'Onboarding guide' });
    await user.click(screen.getByRole('button', { name: 'Skip' }));
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: 'Onboarding guide' })).not.toBeInTheDocument(),
    );
    expect((await ipc.getAppFlags()).onboarding_completed).toBe('true');
    unmount();

    // Second pass: CSV card landing tab.
    await ipc.setAppFlag('onboarding_completed', 'false');
    render(<App ipc={ipc} />);
    await screen.findByRole('dialog', { name: 'Onboarding guide' });
    await user.click(screen.getByRole('button', { name: 'Next' }));
    await user.click(screen.getByRole('button', { name: /Import bank CSV/ }));
    await user.click(await screen.findByRole('button', { name: 'Continue without Plaid' }));
    await user.click(screen.getByRole('button', { name: 'Skip AI for now' }));
    await user.click(screen.getByRole('button', { name: 'Finish' }));
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Import' }).getAttribute('aria-current')).toBe('page'),
    );
  });
});

describe('M6 Command Palette, global shortcuts, menus', () => {
  it('opens via Ctrl+K and header Search / Cmd K, filters, wraps ArrowUp/ArrowDown, Enter runs, Esc closes', async () => {
    const user = userEvent.setup();
    render(<App ipc={new MockIpc()} />);
    await screen.findByLabelText('Active budget');

    // Header button opens palette.
    await user.click(screen.getByRole('button', { name: /Search \/ Cmd K/ }));
    const input = screen.getByPlaceholderText('Type a command or page...');
    expect(input).toBeInTheDocument();

    // Escape closes.
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByPlaceholderText('Type a command or page...')).not.toBeInTheDocument();

    // Ctrl+K opens.
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true });
    const input2 = screen.getByPlaceholderText('Type a command or page...');
    // Filter to navigation commands (12 items) and wrap ArrowUp -> last is Go to Settings.
    fireEvent.change(input2, { target: { value: 'Go to ' } });
    fireEvent.keyDown(input2, { key: 'ArrowUp' });
    fireEvent.keyDown(input2, { key: 'Enter' });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Settings' }).getAttribute('aria-current')).toBe('page'),
    );

    // Ctrl+K again, ArrowDown moves to second match -> Go to Transactions.
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    const input3 = screen.getByPlaceholderText('Type a command or page...');
    fireEvent.change(input3, { target: { value: 'Go to ' } });
    fireEvent.keyDown(input3, { key: 'ArrowDown' });
    fireEvent.keyDown(input3, { key: 'Enter' });
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Transactions' }).getAttribute('aria-current')).toBe('page'),
    );
  });

  it('Ctrl+N opens global New Transaction modal with preventDefault, and prompts for account when none exist', async () => {
    const ipc = new MockIpc();
    render(<App ipc={ipc} />);
    await screen.findByLabelText('Active budget');

    // No accounts yet -> helpful prompt.
    const evNoAcct = new KeyboardEvent('keydown', {
      key: 'n',
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    window.dispatchEvent(evNoAcct);
    expect(evNoAcct.defaultPrevented).toBe(true);
    const promptDialog = await screen.findByRole('dialog', { name: 'New transaction' });
    expect(within(promptDialog).getByText(/Create an account first/)).toBeInTheDocument();
    const user = userEvent.setup();
    await user.click(screen.getByRole('button', { name: 'Go to Accounts' }));
    expect(screen.getByRole('button', { name: 'Accounts' }).getAttribute('aria-current')).toBe('page');
  });

  it('Ctrl+N with an account opens TransactionModal from another page', async () => {
    const ipc = new MockIpc();
    await seedCheckingAccount(ipc);
    render(<App ipc={ipc} />);
    const user = userEvent.setup();
    await user.click(await screen.findByRole('button', { name: 'Reports' }));

    const ev = new KeyboardEvent('keydown', { key: 'n', metaKey: true, bubbles: true, cancelable: true });
    window.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    const dialog = await screen.findByRole('dialog', { name: 'New transaction' });
    await waitFor(() => expect(within(dialog).queryByText('Loading categories…')).not.toBeInTheDocument());
  });

  it('Ctrl+Shift+Z runs budget undo, while Ctrl+Z in an input is never hijacked; F1 opens help', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const undoSpy = vi.spyOn(ipc, 'undoChangeBatch');
    render(<App ipc={ipc} />);
    await screen.findByLabelText('Active budget');

    // Budget undo via Ctrl+Shift+Z.
    fireEvent.keyDown(window, { key: 'Z', code: 'KeyZ', ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(undoSpy).toHaveBeenCalledTimes(1));

    // Open New budget modal to get a focused input and press Ctrl+Z inside it.
    await user.click(screen.getByRole('button', { name: /New budget/i }));
    const input = await screen.findByLabelText('Budget name');
    fireEvent.keyDown(input, { key: 'z', ctrlKey: true });
    expect(undoSpy).toHaveBeenCalledTimes(1);

    // Plain Ctrl+Z outside inputs also undoes budget (past the 300ms dedupe window), then F1 opens help.
    await new Promise((r) => setTimeout(r, 320));
    fireEvent.keyDown(document.body, { key: 'z', ctrlKey: true });
    await waitFor(() => expect(undoSpy).toHaveBeenCalledTimes(2));

    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    fireEvent.keyDown(window, { key: 'F1' });
    expect(await screen.findByRole('dialog', { name: 'Keyboard shortcuts and help' })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: '/', ctrlKey: true });
    // Help was already open (deduped or re-opened — remains open and accessible).
    expect(screen.getByRole('dialog', { name: 'Keyboard shortcuts and help' })).toBeInTheDocument();
  });
});

describe('M6 Settings desktop, notifications, updater, and reopen onboarding', () => {
  it('toggles tray / notification / auto-update flags, shows permission text, and reopens onboarding', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const permSpy = vi.spyOn(ipc, 'requestNotificationPermission');
    render(<App ipc={ipc} />);

    await user.click(await screen.findByRole('button', { name: 'Settings' }));
    await screen.findByText('Desktop, background & onboarding');

    const trayCheckbox = screen.getByLabelText('Minimize to system tray on close');
    expect((trayCheckbox as HTMLInputElement).checked).toBe(false);
    await user.click(trayCheckbox);
    await waitFor(async () => {
      expect((await ipc.getAppFlags()).minimize_to_tray_on_close).toBe('true');
    });

    expect(screen.getByText('Notification permission: granted')).toBeInTheDocument();
    ipc.mockNotificationPermission = 'denied';
    await user.click(screen.getByLabelText('Enable desktop notifications'));
    expect(permSpy).toHaveBeenCalledTimes(1);
    expect(await screen.findByText('Notification permission: denied')).toBeInTheDocument();
    expect((await ipc.getAppFlags()).notifications_enabled).toBe('true');
    expect(screen.getByText(/OS notifications may be blocked/)).toBeInTheDocument();

    await user.click(screen.getByLabelText('Automatically check for updates on startup'));
    await waitFor(async () => {
      expect((await ipc.getAppFlags()).auto_check_updates).toBe('true');
    });

    // Reopen onboarding guide.
    await user.click(screen.getByRole('button', { name: 'Reopen onboarding guide' }));
    expect(await screen.findByRole('dialog', { name: 'Onboarding guide' })).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Skip' }));
    await waitFor(() =>
      expect(screen.queryByRole('dialog', { name: 'Onboarding guide' })).not.toBeInTheDocument(),
    );
  });

  it('renders version, up-to-date, available notes + progress bar, and error states', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    render(<App ipc={ipc} />);

    await user.click(await screen.findByRole('button', { name: 'Settings' }));
    expect(await screen.findByText(/Version 1\.0\.0 \(browser mock\)/)).toBeInTheDocument();

    const checkBtn = screen.getByRole('button', { name: /Check for updates/ });
    await user.click(checkBtn);
    expect(await screen.findByText(/You're up to date/)).toBeInTheDocument();

    ipc.mockUpdateScenario = 'available';
    await user.click(checkBtn);
    expect(await screen.findByText('Update available: 1.1.0')).toBeInTheDocument();
    expect(screen.getByText(/Simulated v1.1.0 release notes/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /Download and restart/ }));
    expect(await screen.findByRole('progressbar', { name: 'Update download progress' })).toBeInTheDocument();
    expect(await screen.findByText(/signature verified/)).toBeInTheDocument();
    expect(ipc.mockUpdateInstallCount).toBe(1);

    ipc.mockUpdateScenario = 'error';
    await user.click(checkBtn);
    expect(await screen.findByText(/Simulated update check failure/)).toBeInTheDocument();
  });
});
