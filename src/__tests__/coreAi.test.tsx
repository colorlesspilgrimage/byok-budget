import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { App } from '../App';
import { MockIpc } from '../lib/mockIpc';
import { todayIsoDate } from '../lib/money';
import { queryStoreFor } from '../lib/queryStore';
import { activateMockAi, openMoreTool } from './testUtils';

describe('Core AI architecture', () => {
  it('blocks the workspace with a non-dismissible activation gate until a credential is verified, and locks again if the credential is removed', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    render(<App ipc={ipc} />);

    const gate = await screen.findByTestId('ai-activation-gate');
    expect(gate).toHaveAttribute('aria-modal', 'true');
    expect(within(gate).queryByRole('button', { name: /close/i })).toBeNull();
    expect(screen.queryByTestId('agent-panel')).toBeNull();

    // Escape cannot dismiss the gate.
    await user.keyboard('{Escape}');
    expect(screen.getByTestId('ai-activation-gate')).toBeInTheDocument();

    // Invalid API key fails live inference verification.
    await user.type(screen.getByLabelText('API key'), 'sk-invalid-000');
    await user.click(screen.getByTestId('gate-activate-btn'));
    expect(await within(gate).findByRole('alert')).toHaveTextContent(/Authentication failed|401/i);
    expect((await ipc.aiGetReadiness()).ready).toBe(false);

    // Valid API key activates and unlocks the feed + agent.
    const keyInput = screen.getByLabelText('API key');
    await user.clear(keyInput);
    await user.type(keyInput, 'sk-live-valid-key-7788');
    await user.click(screen.getByTestId('gate-activate-btn'));

    await waitFor(() => expect(screen.queryByTestId('ai-activation-gate')).toBeNull());
    expect(await screen.findByTestId('agent-panel')).toBeInTheDocument();
    expect((await ipc.aiGetSettings()).enabled).toBe(true);

    // Removing the credential invalidates readiness and re-locks the workspace.
    const readiness = await ipc.aiGetReadiness();
    await ipc.aiClearApiKey(readiness.providerId!);
    queryStoreFor(ipc).invalidate('ai');
    expect(await screen.findByTestId('ai-activation-gate')).toBeInTheDocument();
    expect(screen.queryByTestId('agent-panel')).toBeNull();
  });

  it('imports local CLI subscription tokens directly into the secret store without exposing raw tokens to the webview', async () => {
    const ipc = new MockIpc();
    const p = await ipc.aiUpsertProvider({
      kind: 'anthropic',
      name: 'Claude Subscription',
      baseUrl: 'https://api.anthropic.com',
      authMode: 'oauth',
      contextWindow: 200000,
    });
    const status = await ipc.aiImportLocalSubscription('claude_code', p.id);
    expect(status.hasKey).toBe(true);
    expect(status.keyLast4).toBe('1234');

    const views = await ipc.aiListProviders();
    const view = views.find((x) => x.id === p.id)!;
    expect(view.authMode).toBe('oauth');
    expect(JSON.stringify(view)).not.toContain('sk-ant-oat01');

    // OAuth token activates the provider for chat/inference.
    const r = await ipc.aiActivateProvider({ providerId: p.id, model: 'claude-3-5-haiku-latest' });
    expect(r.ready).toBe(true);
    expect(r.authMode).toBe('oauth');
  });

  it('lets users edit categories inline and accept or dismiss inline AI suggestions in the feed', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    const budgetId = 'mock-budget-personal';
    const acct = await ipc.createAccount({
      budgetId,
      type: 'checking',
      name: 'Checking',
      startingBalanceMinor: 100_000,
      startingBalanceDate: todayIsoDate(),
    });
    const cats = await ipc.listCategoryTree(budgetId);
    const dining = cats.categories.find((c) => c.name === 'Dining Out')!;
    const groceries = cats.categories.find((c) => c.name === 'Groceries')!;
    const txn1 = await ipc.createTransaction({
      budgetId,
      accountId: acct.id,
      postedDate: todayIsoDate(),
      amountMinor: -1500,
      payeeName: 'Corner Bistro',
    });
    const txn2 = await ipc.createTransaction({
      budgetId,
      accountId: acct.id,
      postedDate: todayIsoDate(),
      amountMinor: -4200,
      payeeName: 'Neighborhood Market',
    });
    // Simulate an AI job producing suggestions (store suggestions via mock job tick or direct fields).
    await ipc.aiEnqueueCategorizeJob(budgetId);
    await waitFor(async () => {
      expect((await ipc.aiListSuggestions(budgetId)).length).toBeGreaterThan(0);
    }, { timeout: 8000 });

    render(<App ipc={ipc} />);

    // Inline category dropdown changes category immediately.
    const row1 = await screen.findByTestId(`feed-txn-${txn1.id}`);
    const select1 = within(row1).getByRole('combobox', { name: /Category for /i });
    await user.selectOptions(select1, dining.id);
    await waitFor(async () => {
      const page = await ipc.listTransactions(budgetId, { limit: 50 });
      expect(page.items.find((t) => t.id === txn1.id)?.categoryId).toBe(dining.id);
    });

    // Accept one inline AI suggestion and dismiss another (order-independent by suggestion label).
    const suggCards = await screen.findAllByText(/^AI suggests:/);
    expect(suggCards.length).toBeGreaterThan(0);
    const acceptBtns = screen.getAllByRole('button', { name: 'Accept' });
    await user.click(acceptBtns[0]);
    await waitFor(async () => {
      const s = await ipc.aiListSuggestions(budgetId);
      expect(s.length).toBeLessThan(2);
    });
    const dismissBtns = screen.getAllByRole('button', { name: 'Dismiss' });
    if (dismissBtns.length > 0) {
      await user.click(dismissBtns[0]);
    }
    void txn2;
    void groceries;
  });

  it('tracks savings goals in the feed strip and lets the agent answer goal questions with get_savings_goals', async () => {
    const user = userEvent.setup();
    const ipc = new MockIpc();
    await activateMockAi(ipc);
    const budgetId = 'mock-budget-personal';
    const cats = await ipc.listCategoryTree(budgetId);
    const groceries = cats.categories.find((c) => c.name === 'Groceries')!;
    await ipc.createSavingsGoal({
      budgetId,
      name: 'Emergency Buffer',
      categoryId: groceries.id,
      targetMinor: 500_000,
      targetDate: null,
    });

    render(<App ipc={ipc} />);
    const goalRegion = await screen.findByRole('region', { name: 'Savings goals' });
    const goalBtn = await within(goalRegion).findByRole('button', { name: /Emergency Buffer/ });
    await user.click(goalBtn);

    expect(await screen.findByTestId('chat-tool-trace')).toHaveTextContent('get_savings_goals');
    expect((await screen.findAllByTestId('chat-bubble-assistant')).length).toBeGreaterThan(0);

    // Proactive insight cards are rendered and clickable.
    expect(await screen.findByText(/Proactive insights \(/)).toBeInTheDocument();

    // AI Review modal is accessible from More tools and has no master-switch disabled reason.
    await openMoreTool(user, 'AI Review');
    const dialog = await screen.findByRole('dialog', { name: 'AI Review queue' });
    await waitFor(() =>
      expect(within(dialog).queryByText(/master switch is off/i)).toBeNull(),
    );
  });
});
