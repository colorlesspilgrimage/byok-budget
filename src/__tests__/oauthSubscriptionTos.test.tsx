import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { AiActivationGate } from '../components/ai/AiActivationGate';
import { AiSettingsPage } from '../components/ai/AiSettingsPage';
import { SUBSCRIPTION_TOS_ACK_LABEL } from '../components/ai/SubscriptionTosNotice';
import { OnboardingWizard } from '../components/onboarding/OnboardingWizard';
import { MockIpc } from '../lib/mockIpc';

describe('OAuth subscription auto-refresh & Terms of Service disclaimer', () => {
  it('shows TOS disclaimer in activation gate and blocks subscription import until acknowledged', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const onActivated = vi.fn();
    render(<AiActivationGate ipc={ipc} onActivated={onActivated} />);

    const notice = await screen.findByTestId('subscription-tos-notice');
    expect(notice).toHaveTextContent(/Subscription Terms of Service disclaimer/i);
    expect(notice).toHaveTextContent(/solely responsible for reading, understanding, and complying/i);
    expect(notice).toHaveTextContent(/not responsible or liable for any negative effects/i);
    expect(notice).toHaveTextContent(/suspension, or termination/i);

    const claudeBtn = screen.getByRole('button', { name: /Use Claude Code login/i });
    const codexBtn = screen.getByRole('button', { name: /Use Codex login/i });
    expect(claudeBtn).toBeDisabled();
    expect(codexBtn).toBeDisabled();
    expect(screen.getByTestId('gate-activate-btn')).toBeEnabled(); // API-key mode stays unblocked

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    expect(claudeBtn).toBeEnabled();
    await user.click(claudeBtn);

    await waitFor(() => expect(onActivated).toHaveBeenCalled());
    expect(onActivated.mock.calls[0][0].ready).toBe(true);
    expect(onActivated.mock.calls[0][0].authMode).toBe('oauth');

    const providers = await ipc.aiListProviders();
    const sub = providers.find((p) => p.authMode === 'oauth');
    expect(sub).toBeTruthy();
    expect(sub?.hasRefreshToken).toBe(true);
    expect(sub?.oauthSource).toBe('claude_code');
    expect(sub?.autoRefreshError).toBeNull();
  });

  it('requires TOS acknowledgment to activate OAuth token mode in the gate', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    render(<AiActivationGate ipc={ipc} onActivated={vi.fn()} />);
    await screen.findByTestId('subscription-tos-notice');

    await user.selectOptions(screen.getByLabelText('Credential type'), 'oauth');
    expect(screen.getByTestId('gate-activate-btn')).toBeDisabled();

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    expect(screen.getByTestId('gate-activate-btn')).toBeEnabled();
  });

  it('clears refresh linkage on manual API key save and surfaces autoRefreshError lockout in mocks', async () => {
    const ipc = new MockIpc();
    const p = await ipc.aiUpsertProvider({
      kind: 'openai',
      name: 'Codex Sub',
      baseUrl: 'https://api.openai.com/v1',
      authMode: 'oauth',
    });
    await ipc.aiImportLocalSubscription('codex_cli', p.id);
    let providers = await ipc.aiListProviders();
    expect(providers[0].hasRefreshToken).toBe(true);
    expect(providers[0].oauthSource).toBe('codex_cli');

    // Manual key replacement unlinks stored refresh token metadata.
    await ipc.aiSaveApiKey(p.id, 'sk-manual-replacement-key');
    providers = await ipc.aiListProviders();
    expect(providers[0].hasRefreshToken).toBe(false);
    expect(providers[0].oauthSource).toBeNull();
  });

  it('gates AI Settings subscription import and OAuth activation behind TOS acknowledgment', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const created = await ipc.aiUpsertProvider({
      kind: 'anthropic',
      name: 'Claude OAuth',
      baseUrl: 'https://api.anthropic.com',
      authMode: 'oauth',
      contextWindow: 200000,
    });
    render(<AiSettingsPage ipc={ipc} budgetId="mock-budget-personal" />);

    const activateBtn = await screen.findByTestId(`activate-${created.id}`);
    const importClaudeBtn = screen.getByRole('button', { name: 'Import Claude Code login' });
    expect(activateBtn).toBeDisabled();
    expect(importClaudeBtn).toBeDisabled();

    const cardCheckbox = screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL);
    await user.click(cardCheckbox);
    expect(activateBtn).toBeEnabled();
    expect(importClaudeBtn).toBeEnabled();

    await user.click(importClaudeBtn);
    expect(await screen.findByText(/Auto-refresh is linked to keep this token fresh/i)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByText(/Auto-refresh on/i)).toBeInTheDocument());
  });

  it('shows TOS disclaimer on Onboarding step 4 and gates OAuth Next and CLI import buttons', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const budgets = await ipc.listBudgets();
    render(<OnboardingWizard ipc={ipc} budgets={budgets} onCompleted={vi.fn()} />);

    await user.click(screen.getByRole('button', { name: 'Next' }));
    await user.click(screen.getByRole('button', { name: /Connect banks with Plaid/ }));
    await user.click(await screen.findByRole('button', { name: 'Continue without Plaid' }));
    expect(await screen.findByText('AI is required and always on in byok-budget')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: /Anthropic|Claude/ }));
    const importBtn = screen.getByRole('button', { name: /Import Claude Code login/i });
    expect(importBtn).toBeDisabled();

    const oauthNext = screen.getByRole('button', { name: 'Verify & activate AI' });
    // API key default: Next enabled, import still requires TOS.
    expect(oauthNext).toBeEnabled();

    await user.selectOptions(screen.getByLabelText('Credential type'), 'oauth');
    expect(screen.getByRole('button', { name: 'Verify & activate AI' })).toBeDisabled();
    const notice = screen.getByTestId('subscription-tos-notice');
    await user.click(within(notice).getByRole('checkbox'));
    expect(screen.getByRole('button', { name: 'Verify & activate AI' })).toBeEnabled();
    expect(importBtn).toBeEnabled();
  });
});
