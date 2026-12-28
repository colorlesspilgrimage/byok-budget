import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { AiActivationGate } from '../components/ai/AiActivationGate';
import { AiSettingsPage } from '../components/ai/AiSettingsPage';
import { SUBSCRIPTION_TOS_ACK_LABEL } from '../components/ai/SubscriptionTosNotice';
import { OnboardingWizard } from '../components/onboarding/OnboardingWizard';
import { MockIpc } from '../lib/mockIpc';

describe('In-app browser subscription OAuth login', () => {
  it('offers browser sign-in in activation gate gated by TOS and activates Codex with Responses defaults', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const onActivated = vi.fn();
    render(<AiActivationGate ipc={ipc} onActivated={onActivated} />);

    await screen.findByTestId('subscription-tos-notice');
    const claudeBrowser = screen.getByRole('button', { name: 'Sign in with Claude (browser)' });
    const chatgptBrowser = screen.getByRole('button', { name: 'Sign in with ChatGPT (browser)' });
    expect(claudeBrowser).toBeDisabled();
    expect(chatgptBrowser).toBeDisabled();

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    expect(chatgptBrowser).toBeEnabled();
    await user.click(chatgptBrowser);

    await waitFor(() => expect(onActivated).toHaveBeenCalled());
    const arg = onActivated.mock.calls[0][0];
    expect(arg.ready).toBe(true);
    expect(arg.authMode).toBe('oauth');
    expect(arg.model).toBe('gpt-6-luna');

    const providers = await ipc.aiListProviders();
    const sub = providers.find((p) => p.id === arg.providerId);
    expect(sub?.baseUrl).toBe('https://chatgpt.com/backend-api/codex');
    expect(sub?.oauthSource).toBe('codex_cli');
    expect(sub?.hasRefreshToken).toBe(true);
  });

  it('activates Claude subscription via browser login in gate', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const onActivated = vi.fn();
    render(<AiActivationGate ipc={ipc} onActivated={onActivated} />);
    await screen.findByTestId('subscription-tos-notice');

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    await user.click(screen.getByRole('button', { name: 'Sign in with Claude (browser)' }));
    await waitFor(() => expect(onActivated).toHaveBeenCalled());
    const arg = onActivated.mock.calls[0][0];
    expect(arg.ready).toBe(true);
    const p = (await ipc.aiListProviders()).find((x) => x.id === arg.providerId);
    expect(p?.oauthSource).toBe('claude_code');
  });

  it('supports browser sign-in on AI Settings provider cards for matching provider kind', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const created = await ipc.aiUpsertProvider({
      kind: 'openai',
      name: 'ChatGPT OAuth',
      baseUrl: 'https://api.openai.com/v1',
      authMode: 'oauth',
      contextWindow: 128000,
    });
    render(<AiSettingsPage ipc={ipc} budgetId="mock-budget-personal" />);
    await screen.findByTestId(`activate-${created.id}`);

    const btn = screen.getByRole('button', { name: 'Sign in with ChatGPT (browser)' });
    expect(btn).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Sign in with Claude (browser)' })).toBeNull();

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    expect(btn).toBeEnabled();
    await user.click(btn);

    expect(await screen.findByText(/Signed in to ChatGPT via browser/i)).toBeInTheDocument();
    await waitFor(async () => {
      const p = (await ipc.aiListProviders()).find((x) => x.id === created.id);
      expect(p?.baseUrl).toBe('https://chatgpt.com/backend-api/codex');
      expect(p?.oauthSource).toBe('codex_cli');
    });
  });

  it('supports browser sign-in on Onboarding step 4 and preserves OAuth tokens on Verify & activate', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const onCompleted = vi.fn();
    render(<OnboardingWizard ipc={ipc} budgets={await ipc.listBudgets()} onCompleted={onCompleted} />);

    await user.click(screen.getByRole('button', { name: 'Next' }));
    await user.click(screen.getByRole('button', { name: /Connect banks with Plaid/ }));
    await user.click(await screen.findByRole('button', { name: 'Continue without Plaid' }));
    expect(await screen.findByText('AI is required and always on in byok-budget')).toBeInTheDocument();

    // Switch to OpenAI preset (default preset is local ollama).
    await user.click(screen.getByRole('button', { name: /^OpenAI https:/ }));
    const browserBtn = screen.getByRole('button', { name: 'Sign in with ChatGPT (browser)' });
    expect(browserBtn).toBeDisabled();

    await user.click(screen.getByLabelText(SUBSCRIPTION_TOS_ACK_LABEL));
    await user.click(browserBtn);

    expect(await screen.findByText('Saved')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Verify & activate AI' }));

    await waitFor(async () => {
      const r = await ipc.aiGetReadiness();
      expect(r.ready).toBe(true);
    });
    const providers = await ipc.aiListProviders();
    const oauthProvider = providers.find((p) => p.oauthSource === 'codex_cli');
    expect(oauthProvider).toBeTruthy();
    expect(oauthProvider?.hasRefreshToken).toBe(true);
    expect(oauthProvider?.baseUrl).toBe('https://chatgpt.com/backend-api/codex');
    const settings = await ipc.aiGetSettings();
    expect(settings.defaultModel).toBe('gpt-6-luna');
  });
});
