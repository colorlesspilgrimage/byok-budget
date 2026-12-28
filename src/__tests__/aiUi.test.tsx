import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import { AiReviewPage } from '../components/AiReviewPage';
import { AiSettingsPage } from '../components/ai/AiSettingsPage';
import { MockIpc } from '../lib/ipc';
import { activateMockAi, openMoreTool } from './testUtils';

async function seedAccountAndTxns(ipc: MockIpc, payees: string[]) {
  const budgets = await ipc.listBudgets();
  const budgetId = budgets[0].id;
  const account = await ipc.createAccount({
    budgetId,
    type: 'checking',
    name: 'Everyday Checking',
    startingBalanceMinor: 100_000,
  });
  for (let i = 0; i < payees.length; i++) {
    await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-12',
      amountMinor: -650 - i * 100,
      payeeName: payees[i],
      categoryId: null,
    });
  }
  return { budgetId, account };
}

async function configureCloudRoute(ipc: MockIpc) {
  const provider = await ipc.aiUpsertProvider({
    kind: 'openai',
    name: 'OpenAI Cloud',
    baseUrl: 'https://api.openai.com/v1',
  });
  await ipc.aiSaveApiKey(provider.id, 'sk-cloud-secret-key-9999');
  await ipc.aiUpdateSettings({
    enabled: true,
    defaultProviderId: provider.id,
    defaultModel: 'gpt-4o-mini',
  });
  return provider;
}

describe('AiSettingsPage UI', () => {
  it('enforces always-on AI, keeps API key write-only, tests connection, and previews egress safely', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const { budgetId } = await seedAccountAndTxns(ipc, ['Starbucks Coffee']);
    render(<AiSettingsPage ipc={ipc} budgetId={budgetId} />);

    expect(screen.queryByLabelText('Master AI switch')).toBeNull();
    expect(screen.getByText('AI always on')).toBeInTheDocument();
    expect((await ipc.aiGetSettings()).enabled).toBe(true);
    expect((await ipc.aiGetSettings()).categorizeEnabled).toBe(true);
    await expect(ipc.aiUpdateSettings({ enabled: false })).rejects.toMatchObject({ code: 'validation_error' });

    await user.type(screen.getByLabelText('Provider name'), 'OpenAI Main');
    await user.click(screen.getByRole('button', { name: 'Add provider' }));
    const provider = await waitFor(async () => {
      const list = await ipc.aiListProviders();
      expect(list).toHaveLength(1);
      return list[0];
    });

    const card = await screen.findByTestId(`provider-card-${provider.id}`);
    const passwordInput = within(card).getByLabelText('API key for OpenAI Main') as HTMLInputElement;
    expect(passwordInput.type).toBe('password');
    expect(passwordInput.getAttribute('autocomplete')).toBe('off');

    const secret = 'sk-live-very-private-4321';
    await user.type(passwordInput, secret);
    await user.click(within(card).getByRole('button', { name: 'Save API key' }));

    await waitFor(() => expect(passwordInput.value).toBe(''));
    expect(await within(card).findByText(/Key saved · last4: 4321/)).toBeInTheDocument();
    expect(document.body.textContent).not.toContain(secret);
    expect(document.body.innerHTML).not.toContain(secret);

    // AI stays always on; Test Connection works directly against the provider.
    await user.click(within(card).getByRole('button', { name: /Test Connection/i }));
    await waitFor(() => expect(within(card).getByText('Reachable')).toBeInTheDocument(), {
      timeout: 5000,
    });

    // Privacy scopes: account exclusion checkbox updates scope.
    const acctCheckbox = screen.getByLabelText('Everyday Checking');
    await user.click(acctCheckbox);
    await waitFor(async () => {
      const scope = await ipc.aiGetPrivacyScopes(provider.id);
      expect(scope.excludedAccountIds).toContain((await ipc.listAccounts(budgetId))[0].id);
    });
    // Re-include account so egress preview includes the transaction.
    await user.click(acctCheckbox);
    await waitFor(async () => {
      expect((await ipc.aiGetPrivacyScopes(provider.id)).excludedAccountIds).toHaveLength(0);
    });

    // Egress preview modal shows pretty bodyJson without the secret.
    await user.click(screen.getByRole('button', { name: /Data Egress Preview/i }));
    const dialog = await screen.findByRole('dialog', { name: 'Data Egress Preview' });
    const pre = within(dialog).getByTestId('egress-body-json');
    expect(pre.textContent).not.toContain(secret);
    expect(pre.textContent!.split('\n').length).toBeGreaterThan(3);
    expect(() => JSON.parse(pre.textContent!)).not.toThrow();
    expect(dialog.textContent).toContain('POST');
    expect(within(dialog).getByRole('button', { name: /Copy to clipboard/i })).toBeInTheDocument();
    await user.click(within(dialog).getByRole('button', { name: /^Close$/ }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

    // Model pricing editor converts USD per 1M tokens to micros.
    const priceInput = screen.getByLabelText('Input price per 1M for gpt-4o-mini');
    expect((priceInput as HTMLInputElement).value).toBe('0.15');
    await user.clear(priceInput);
    await user.type(priceInput, '0.25');
    await user.click(within(priceInput.closest('tr')!).getByRole('button', { name: 'Save price' }));
    await waitFor(async () => {
      const prices = await ipc.aiListModelPrices();
      expect(prices.find((p) => p.model === 'gpt-4o-mini')?.inputPerMillionMicros).toBe(250_000);
    });
  });
});

describe('AiReviewPage UI', () => {
  it('requires a routed provider with a saved credential and never disables for master switch', async () => {
    const ipc = new MockIpc();
    const { budgetId } = await seedAccountAndTxns(ipc, ['Starbucks Coffee']);
    render(<AiReviewPage ipc={ipc} budgetId={budgetId} />);

    const reason = await screen.findByTestId('run-ai-disabled-reason');
    await waitFor(() => expect(reason.dataset.reason).toBe('ai-unrouted'));
    expect(screen.getByRole('button', { name: /Run AI/i })).toBeDisabled();
  });

  it('disables Run AI when categorize route is unrouted or local-only blocks a cloud provider', async () => {
    const ipc = new MockIpc();
    const { budgetId } = await seedAccountAndTxns(ipc, ['Starbucks Coffee']);
        const { unmount } = render(<AiReviewPage ipc={ipc} budgetId={budgetId} />);

    await waitFor(() =>
      expect(screen.getByTestId('run-ai-disabled-reason').dataset.reason).toBe('ai-unrouted'),
    );
    expect(screen.getByRole('button', { name: /Run AI/i })).toBeDisabled();
    unmount();

    await configureCloudRoute(ipc);
    await ipc.aiUpdateSettings({ localOnlyMode: true });
    render(<AiReviewPage ipc={ipc} budgetId={budgetId} />);
    await waitFor(() =>
      expect(screen.getByTestId('run-ai-disabled-reason').dataset.reason).toBe(
        'ai-local-only-blocked',
      ),
    );
    expect(screen.getByText(/Local-only mode blocks the cloud categorize provider/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Run AI/i })).toBeDisabled();
  });

  it('enqueues a job, displays suggestions, and accepts with a category override', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    const { budgetId } = await seedAccountAndTxns(ipc, [
      'Starbucks Coffee',
      'Whole Foods Market',
      'Shell Gasoline',
    ]);
    await configureCloudRoute(ipc);
    const tree = await ipc.listCategoryTree(budgetId);
    const dining = tree.categories.find((c) => c.name === 'Dining Out')!;
    const onDataChanged = vi.fn();

    render(<AiReviewPage ipc={ipc} budgetId={budgetId} onDataChanged={onDataChanged} />);

    const runBtn = await screen.findByRole('button', { name: /Run AI/i });
    await waitFor(() => expect(runBtn).toBeEnabled(), { timeout: 5000 });
    await user.click(runBtn);

    const acceptButtons = await screen.findAllByRole('button', { name: 'Accept' }, { timeout: 8000 });
    expect(acceptButtons.length).toBe(3);
    expect(screen.getAllByText('Dining Out').length).toBeGreaterThan(0);
    expect(screen.getAllByText('Groceries').length).toBeGreaterThan(0);

    // Select all and override a category for Starbucks via dropdown.
    await user.click(screen.getByLabelText('Select all suggestions'));
    const overrideSelect = screen.getByLabelText('Category override for Starbucks Coffee');
    await user.selectOptions(overrideSelect, dining.id);

    const acceptSelected = screen.getByRole('button', { name: /Accept selected \(3\)/i });
    await user.click(acceptSelected);

    await screen.findByText(/No pending AI suggestions/i, undefined, { timeout: 8000 });
    expect(onDataChanged).toHaveBeenCalled();

    const txns = (await ipc.listTransactions(budgetId, {})).items;
    const starbucks = txns.find((t) => t.rawPayee === 'Starbucks Coffee')!;
    expect(starbucks.categoryId).toBe(dining.id);
  });
});

describe('App M3 navigation wiring', () => {
  it('opens AI Settings and AI Review in contextual modals from the single-page shell', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    render(<App ipc={ipc} />);

    await openMoreTool(user, 'AI Settings');
    expect(await screen.findByRole('dialog', { name: 'AI Providers, Keys & Privacy' })).toBeInTheDocument();
    expect(await screen.findByText('Core AI and budget cap')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: /Close AI Providers/i }));

    await openMoreTool(user, 'AI Review');
    expect(await screen.findByRole('dialog', { name: 'AI Review queue' })).toBeInTheDocument();
    expect(await screen.findByText(/Review AI category suggestions before applying them/i)).toBeInTheDocument();
  });
});
