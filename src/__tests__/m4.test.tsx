import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BudgetPlanModal } from '../components/ai/BudgetPlanModal';
import { ChatPage } from '../components/ai/ChatPage';
import { ProposalCard } from '../components/ai/ProposalCard';
import { UiCardView } from '../components/ai/UiCardView';
import { MockIpc } from '../lib/ipc';
import { formatMoneyMinor, parseMoneyToMinor } from '../lib/money';
import type { BudgetPlanPreview, UiCard } from '../types';

const MONTH = '2025-06';

async function seedBudget({ aiEnabled = true, balanceMinor = 500_000 } = {}) {
  const ipc = new MockIpc();
  if (aiEnabled) await ipc.aiUpdateSettings({ enabled: true });
  const budgetId = (await ipc.listBudgets())[0].id;
  const account = await ipc.createAccount({
    budgetId,
    type: 'checking',
    name: 'Everyday Checking',
    startingBalanceMinor: balanceMinor,
    startingBalanceDate: '2025-01-01',
  });
  const summary = await ipc.getBudgetMonth(budgetId, MONTH);
  const catId = (name: string) => {
    const found = summary.categories.find((c) => c.name === name);
    if (!found) throw new Error(`category ${name} missing`);
    return found.categoryId;
  };
  return { ipc, budgetId, account, summary, catId };
}

function readAmountInputs(container: HTMLElement): HTMLInputElement[] {
  return Array.from(
    container.querySelectorAll<HTMLInputElement>('[data-testid^="plan-amount-"]'),
  );
}

function sumAmountInputs(container: HTMLElement): number {
  return readAmountInputs(container).reduce((acc, el) => acc + (parseMoneyToMinor(el.value) ?? 0), 0);
}

describe('BudgetPlanModal', () => {
  it('returns null when closed and shows AI disabled alert when master switch is off', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget({ aiEnabled: false });
    const onClose = vi.fn();
    const { rerender } = render(
      <BudgetPlanModal
        ipc={ipc}
        budgetId={budgetId}
        initialMonth={MONTH}
        open={false}
        onClose={onClose}
      />,
    );
    expect(screen.queryByTestId('budget-plan-modal')).toBeNull();

    rerender(
      <BudgetPlanModal
        ipc={ipc}
        budgetId={budgetId}
        initialMonth={MONTH}
        open={true}
        onClose={onClose}
      />,
    );
    const dialog = screen.getByTestId('budget-plan-modal');
    expect(screen.getByLabelText('Plan month')).toHaveValue(MONTH);
    expect(screen.getByLabelText('Reserve in Ready to Assign')).toHaveValue('0.00');
    expect(screen.getByLabelText('Priorities or preferences')).toBeInTheDocument();

    await user.click(screen.getByTestId('budget-plan-generate'));
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toMatch(/AI features are disabled|ai_disabled/i);
    expect(within(dialog).queryByTestId('budget-plan-apply')).toBeNull();
    expect(await ipc.aiListProposals(budgetId)).toHaveLength(0);

    await user.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('generates a cent-exact preview and auto-balances edited draft amounts', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId, catId } = await seedBudget();
    // Add trailing spend so trailing averages are non-zero.
    await ipc.createTransaction({
      budgetId,
      accountId: (await ipc.listAccounts(budgetId))[0].id,
      postedDate: '2025-05-10',
      amountMinor: -30_000,
      payeeName: 'Market',
      categoryId: catId('Groceries'),
    });

    const { container } = render(
      <BudgetPlanModal
        ipc={ipc}
        budgetId={budgetId}
        initialMonth={MONTH}
        open={true}
        onClose={() => {}}
      />,
    );
    await user.clear(screen.getByLabelText('Reserve in Ready to Assign'));
    await user.type(screen.getByLabelText('Reserve in Ready to Assign'), '25.00');
    await user.type(screen.getByLabelText('Priorities or preferences'), 'Prioritize food');
    await user.click(screen.getByTestId('budget-plan-generate'));

    await screen.findByTestId('budget-plan-apply');
    await waitFor(() => expect(readAmountInputs(container).length).toBeGreaterThan(5));

    const monthBefore = await ipc.getBudgetMonth(budgetId, MONTH);
    const poolMinor = monthBefore.rtaMinor + monthBefore.budgetedTotalMinor;
    const props = await ipc.aiListProposals(budgetId, 'pending');
    expect(props).toHaveLength(1);
    const preview = props[0].previewDiff as unknown as BudgetPlanPreview;
    expect(preview.proposedTotal + preview.effectiveReserveMinor).toBe(poolMinor);
    expect(preview.items.reduce((a, i) => a + i.proposedBudgetedMinor, 0)).toBe(preview.proposedTotal);
    expect(sumAmountInputs(container)).toBe(poolMinor - 2_500);

    // Pool and resulting RTA formatted values are visible.
    expect(screen.getByTestId('budget-plan-pool')).toHaveTextContent(formatMoneyMinor(poolMinor));
    expect(screen.getByText(formatMoneyMinor(poolMinor - 2_500))).toBeInTheDocument();

    // Edit one row then Auto-balance to re-fit exact cents.
    const first = readAmountInputs(container)[0];
    await user.clear(first);
    await user.type(first, '10.00');
    expect(sumAmountInputs(container)).not.toBe(poolMinor - 2_500);

    await user.click(screen.getByTestId('budget-plan-auto-balance'));
    await waitFor(() => expect(sumAmountInputs(container)).toBe(poolMinor - 2_500));
  });

  it('applies the plan to real budget allocations and undoes them via Undo', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId, catId } = await seedBudget();
    await ipc.setAllocation(budgetId, MONTH, catId('Groceries'), 20_000);
    const before = await ipc.getBudgetMonth(budgetId, MONTH);
    expect(before.budgetedTotalMinor).toBe(20_000);

    const onApplied = vi.fn();
    render(
      <BudgetPlanModal
        ipc={ipc}
        budgetId={budgetId}
        initialMonth={MONTH}
        open={true}
        onClose={() => {}}
        onApplied={onApplied}
      />,
    );
    await user.click(screen.getByTestId('budget-plan-generate'));
    await screen.findByTestId('budget-plan-apply');
    await user.click(screen.getByTestId('budget-plan-apply'));

    await screen.findByTestId('budget-plan-undo');
    expect(screen.getByText('Applied')).toBeInTheDocument();
    const after = await ipc.getBudgetMonth(budgetId, MONTH);
    expect(after.budgetedTotalMinor).toBeGreaterThan(20_000);
    expect(after.budgetedTotalMinor).toBe(before.rtaMinor + before.budgetedTotalMinor);
    expect(onApplied).toHaveBeenCalledTimes(1);

    await user.click(screen.getByTestId('budget-plan-undo'));
    await waitFor(() => expect(screen.queryByTestId('budget-plan-undo')).toBeNull());
    const reverted = await ipc.getBudgetMonth(budgetId, MONTH);
    expect(reverted.budgetedTotalMinor).toBe(before.budgetedTotalMinor);
    expect(
      reverted.categories.find((c) => c.categoryId === catId('Groceries'))?.budgetedMinor,
    ).toBe(20_000);
    expect(onApplied).toHaveBeenCalledTimes(2);
  });

  it('recovers from proposal_stale via Re-preview and then applies successfully', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId, catId } = await seedBudget();
    render(
      <BudgetPlanModal
        ipc={ipc}
        budgetId={budgetId}
        initialMonth={MONTH}
        open={true}
        onClose={() => {}}
      />,
    );
    await user.click(screen.getByTestId('budget-plan-generate'));
    await screen.findByTestId('budget-plan-apply');

    // Bump budget revision after preview was created.
    await ipc.setAllocation(budgetId, MONTH, catId('Dining Out'), 10_000);
    await user.click(screen.getByTestId('budget-plan-apply'));

    await waitFor(() =>
      expect(screen.getByRole('alert').textContent).toMatch(/proposal_stale|stale/i),
    );

    await user.click(screen.getByTestId('budget-plan-rebase'));
    await waitFor(() => expect(screen.queryByText(/This proposal is stale/)).toBeNull());
    await user.click(screen.getByTestId('budget-plan-apply'));

    await screen.findByTestId('budget-plan-undo');
    const appliedList = await ipc.aiListProposals(budgetId, 'applied');
    expect(appliedList).toHaveLength(1);
    expect(appliedList[0].isStale).toBe(false);
  });
});

describe('ProposalCard and UiCardView', () => {
  it('renders recategorize preview, applies and undoes transaction categories', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId, catId } = await seedBudget();
    const groceriesId = catId('Groceries');
    const uncatId = catId('Uncategorized');
    const accountId = (await ipc.listAccounts(budgetId))[0].id;

    const t1 = await ipc.createTransaction({
      budgetId,
      accountId,
      postedDate: '2025-06-10',
      amountMinor: -650,
      payeeName: 'Bean Coffee',
      categoryId: uncatId,
    });
    const t2 = await ipc.createTransaction({
      budgetId,
      accountId,
      postedDate: '2025-06-11',
      amountMinor: -700,
      payeeName: 'Bean Roasters',
      categoryId: uncatId,
    });

    const prop = await ipc.aiCreateProposal({
      budgetId,
      kind: 'recategorize',
      title: 'Recategorize coffee transactions',
      rationale: 'Merchant looks like dining/coffee spend',
      payload: {
        recategorizations: [
          { transactionId: t1.id, categoryId: groceriesId },
          { transactionId: t2.id, categoryId: groceriesId },
        ],
      },
      previewDiff: {
        kind: 'recategorize',
        count: 2,
        items: [
          {
            transactionId: t1.id,
            date: '2025-06-10',
            payee: 'Bean Coffee',
            amountMinor: -650,
            fromCategoryId: uncatId,
            fromCategoryName: 'Uncategorized',
            toCategoryId: groceriesId,
            toCategoryName: 'Groceries',
          },
          {
            transactionId: t2.id,
            date: '2025-06-11',
            payee: 'Bean Roasters',
            amountMinor: -700,
            fromCategoryId: uncatId,
            fromCategoryName: 'Uncategorized',
            toCategoryId: groceriesId,
            toCategoryName: 'Groceries',
          },
        ],
      },
    });

    render(<ProposalCard ipc={ipc} proposal={prop} />);
    expect(screen.getByText('Bean Coffee')).toBeInTheDocument();
    expect(screen.getAllByText('Uncategorized → Groceries')).toHaveLength(2);
    expect(screen.getByText('pending')).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Apply' }));
    await screen.findByText('applied');
    const afterApply = (await ipc.listTransactions(budgetId)).items.filter((t) =>
      [t1.id, t2.id].includes(t.id),
    );
    expect(afterApply.every((t) => t.categoryId === groceriesId)).toBe(true);

    await user.click(screen.getByRole('button', { name: 'Undo' }));
    await screen.findByTestId('proposal-batch-undone');
    const afterUndo = (await ipc.listTransactions(budgetId)).items.filter((t) =>
      [t1.id, t2.id].includes(t.id),
    );
    expect(afterUndo.every((t) => t.categoryId === uncatId)).toBe(true);
    expect((await ipc.aiGetProposal(prop.id)).batchUndone).toBe(true);
  });

  it('rejects a proposal and disables Apply for stale proposals until re-previewed', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId, catId } = await seedBudget();
    const onChanged = vi.fn();

    const preview = await ipc.aiGenerateBudgetPlan({ budgetId, month: MONTH });
    const propId = preview.proposalId;
    await ipc.setAllocation(budgetId, MONTH, catId('Transportation'), 5_000);
    const staleProp = await ipc.aiGetProposal(propId);
    expect(staleProp.isStale).toBe(true);

    render(<ProposalCard ipc={ipc} proposal={staleProp} onChanged={onChanged} />);
    expect(screen.getByText(/Budget changed since this proposal was created/)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();

    await user.click(screen.getByRole('button', { name: 'Re-preview' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Apply' })).toBeEnabled());
    expect(onChanged).toHaveBeenCalled();

    await user.click(screen.getByRole('button', { name: 'Reject' }));
    await screen.findByText('rejected');
    expect(screen.queryByRole('button', { name: 'Apply' })).toBeNull();
  });

  it('renders non-proposal UiCards and read-only proposal cards without ipc', () => {
    const summaryCard: UiCard = {
      kind: 'upcoming_bills',
      data: {
        daysAhead: 30,
        bills: [
          {
            payee: 'Power Co',
            typicalAmountMinor: 8_500,
            cadence: 'monthly',
            lastSeenDate: '2025-05-05',
            expectedNextDate: '2025-06-05',
            occurrences: 4,
          },
        ],
      },
    };
    const { rerender } = render(<UiCardView card={summaryCard} />);
    expect(screen.getByTestId('ui-card-upcoming_bills')).toHaveTextContent('Power Co');

    const fakeProposal = {
      id: 'p1',
      budgetId: 'b1',
      kind: 'allocation',
      status: 'pending',
      title: 'Read-only allocation',
      rationale: 'Summary only',
      payload: {},
      previewDiff: {},
      baseRevision: 1,
      appliedBatchId: null,
      source: 'test',
      expiresAt: new Date(Date.now() + 86_400_000).toISOString(),
      createdAt: new Date().toISOString(),
      resolvedAt: null,
      isStale: false,
      batchUndone: false,
    };
    rerender(<UiCardView card={{ kind: 'proposal', proposal: fakeProposal }} />);
    expect(screen.getByText('Read-only allocation')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Apply' })).toBeNull();
  });
});

describe('ChatPage', () => {
  async function sendMessage(user: ReturnType<typeof userEvent.setup>, text: string) {
    const box = screen.getByLabelText('Ask about your budget...');
    await user.clear(box);
    await user.type(box, text);
    await user.click(screen.getByRole('button', { name: 'Send' }));
  }

  async function waitForTurnSettled() {
    await waitFor(() => expect(screen.queryByTestId('chat-streaming')).toBeNull(), { timeout: 5000 });
  }

  it('renders empty state without budgetId', () => {
    const ipc = new MockIpc();
    render(<ChatPage ipc={ipc} budgetId={null} />);
    expect(screen.getByText('Select a budget to start AI Chat')).toBeInTheDocument();
  });

  it('streams a budget answer, reconciles persisted messages, and reuses the conversation', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget();
    const onOpenAiSettings = vi.fn();
    render(<ChatPage ipc={ipc} budgetId={budgetId} onOpenAiSettings={onOpenAiSettings} />);

    await sendMessage(user, 'How is my budget?');
    await screen.findByTestId('chat-streaming');
    await waitForTurnSettled();

    await screen.findByTestId('ui-card-budget_summary');
    expect(within(screen.getByTestId('chat-bubble-user')).getByText('How is my budget?')).toBeInTheDocument();
    expect(screen.getAllByTestId('ui-card-budget_summary')).toHaveLength(1);

    const convs = await ipc.aiChatListConversations(budgetId);
    expect(convs).toHaveLength(1);
    const msgs = await ipc.aiChatGetMessages(convs[0].id);
    expect(msgs.map((m) => m.role)).toEqual(['user', 'assistant']);
    expect(msgs[1].cards.some((c) => c.kind === 'budget_summary')).toBe(true);
    expect(screen.getByTestId('chat-tool-trace')).toHaveTextContent('get_budget_summary');

    // Subsequent send reuses the active conversation id.
    await sendMessage(user, 'What about my budget now?');
    await waitForTurnSettled();
    expect(await ipc.aiChatListConversations(budgetId)).toHaveLength(1);
    expect(await ipc.aiChatGetMessages(convs[0].id)).toHaveLength(4);

    await user.click(screen.getByRole('button', { name: 'AI Settings' }));
    expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
  });

  it('creates an inline recategorization proposal, applies it, and undoes it from chat', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget({ balanceMinor: 0 });
    const account = await ipc.createAccount({
      budgetId,
      type: 'checking',
      name: 'Unbudgeted Cash',
      startingBalanceMinor: 0,
      startingBalanceDate: '2025-01-01',
      includeInBudget: false,
    });
    for (const [i, payee] of ['Cafe A', 'Cafe B'].entries()) {
      await ipc.createTransaction({
        budgetId,
        accountId: account.id,
        postedDate: `2025-06-1${i + 1}`,
        amountMinor: -900 - i * 100,
        payeeName: payee,
        categoryId: null,
      });
    }
    const originalTxns = (await ipc.listTransactions(budgetId)).items.filter(
      (t) => t.payeeName?.startsWith('Cafe') && t.categoryId === null,
    );
    expect(originalTxns.length).toBeGreaterThan(0);

    const onDataChanged = vi.fn();
    render(<ChatPage ipc={ipc} budgetId={budgetId} onDataChanged={onDataChanged} />);
    await sendMessage(user, 'categorize my transactions');
    await waitForTurnSettled();

    await screen.findByText('pending');
    const cardEl = screen.getByTestId(/^proposal-card-/) as HTMLElement;
    await user.click(within(cardEl).getByRole('button', { name: 'Apply' }));
    await waitFor(() => expect(within(cardEl).queryByText('applied')).not.toBeNull());

    const proposals = await ipc.aiListProposals(budgetId);
    expect(proposals).toHaveLength(1);
    expect(proposals[0].status).toBe('applied');
    const appliedTxns = (await ipc.listTransactions(budgetId)).items.filter((t) =>
      originalTxns.some((o) => o.id === t.id),
    );
    expect(appliedTxns.every((t) => t.categoryId !== null)).toBe(true);
    expect(onDataChanged).toHaveBeenCalled();

    // Re-query card after parent message refresh.
    const refreshedCard = screen.getByTestId(`proposal-card-${proposals[0].id}`);
    await user.click(within(refreshedCard).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect((screen.getByTestId(`proposal-card-${proposals[0].id}`)).textContent).toContain('undone'));
    const reverted = (await ipc.listTransactions(budgetId)).items.filter((t) =>
      originalTxns.some((o) => o.id === t.id),
    );
    expect(reverted.every((t) => t.categoryId === null)).toBe(true);
  });

  it('blocks execute_sql and records a blocked tool trace without mutating budget revision', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget();
    const revBefore = await ipc.getBudgetRevision(budgetId);
    render(<ChatPage ipc={ipc} budgetId={budgetId} />);

    await sendMessage(user, 'please execute_sql DROP TABLE transactions');
    await waitForTurnSettled();

    const trace = await screen.findByTestId('chat-tool-trace');
    expect(trace).toHaveTextContent('execute_sql');
    expect(trace).toHaveTextContent('blocked');
    expect(screen.getByText(/I cannot run SQL or arbitrary code/)).toBeInTheDocument();
    expect(await ipc.getBudgetRevision(budgetId)).toBe(revBefore);
    expect(await ipc.aiListProposals(budgetId)).toHaveLength(0);
  });

  it('enforces the 4-proposals-per-turn limit and shows the limit trace', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget();
    render(<ChatPage ipc={ipc} budgetId={budgetId} />);

    await sendMessage(user, 'limit proposals please');
    await waitForTurnSettled();

    await screen.findByText(/Created 4 pending proposals/);
    expect(await ipc.aiListProposals(budgetId)).toHaveLength(4);
    const traces = screen.getAllByTestId('chat-tool-trace');
    const joined = traces.map((t) => t.textContent).join(' ');
    expect(joined).toMatch(/limit/i);
    expect(joined).toContain('proposal_limit_reached');
  });

  it('cancels a slow stream with Stop and settles without a red error banner', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget();
    render(<ChatPage ipc={ipc} budgetId={budgetId} />);

    await sendMessage(user, 'slow budget summary please');
    const stopBtn = await screen.findByRole('button', { name: 'Stop' });
    await waitFor(() => expect(screen.getByTestId('chat-streaming-text').textContent?.length ?? 0).toBeGreaterThan(0), {
      timeout: 3000,
    });
    await user.click(stopBtn);

    await waitFor(() => expect(screen.queryByRole('button', { name: 'Stop' })).toBeNull(), {
      timeout: 5000,
    });
    expect(screen.queryByRole('alert')).toBeNull();
    expect(
      within(screen.getByTestId('chat-bubble-user')).getByText('slow budget summary please'),
    ).toBeInTheDocument();

    const convs = await ipc.aiChatListConversations(budgetId);
    const msgs = await ipc.aiChatGetMessages(convs[0].id);
    expect(msgs.some((m) => m.role === 'user' && m.content === 'slow budget summary please')).toBe(true);
    expect(msgs.some((m) => m.role === 'assistant')).toBe(true);
  });

  it('shows an Open AI Settings action when chat fails because AI is disabled', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget({ aiEnabled: false });
    const onOpenAiSettings = vi.fn();
    render(<ChatPage ipc={ipc} budgetId={budgetId} onOpenAiSettings={onOpenAiSettings} />);

    await sendMessage(user, 'How is my budget?');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('AI features are disabled');
    await user.click(screen.getByRole('button', { name: 'Open AI Settings' }));
    expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
  });

  it('renders HTML-like user content as literal text without injecting elements', async () => {
    const user = userEvent.setup();
    const { ipc, budgetId } = await seedBudget();
    render(<ChatPage ipc={ipc} budgetId={budgetId} />);

    const xss = '<img src=x onerror=alert(1)>';
    await sendMessage(user, xss);
    await waitFor(() =>
      expect(within(screen.getByTestId('chat-bubble-user')).getByText(xss)).toBeInTheDocument(),
    );
    await waitForTurnSettled();
    expect(within(screen.getByTestId('chat-bubble-user')).getByText(xss)).toBeInTheDocument();
    expect(document.querySelector('img')).toBeNull();
  });
});
