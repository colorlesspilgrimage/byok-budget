import { afterEach, describe, expect, it, vi } from 'vitest';
import { MockIpc } from '../lib/ipc';
import type { AiJobRow } from '../types';

const SECRET_KEY = 'sk-test-supersecret-9876543210';

async function seedTransactions(ipc: MockIpc, payees: string[]) {
  const budgets = await ipc.listBudgets();
  const budgetId = budgets[0].id;
  const account = await ipc.createAccount({
    budgetId,
    type: 'checking',
    name: 'Checking',
    startingBalanceMinor: 200_000,
  });
  const created = [];
  for (let i = 0; i < payees.length; i++) {
    const t = await ipc.createTransaction({
      budgetId,
      accountId: account.id,
      postedDate: '2025-06-10',
      amountMinor: -550 - i * 125,
      payeeName: payees[i],
      categoryId: null,
    });
    created.push(t);
  }
  const tree = await ipc.listCategoryTree(budgetId);
  return { budgetId, account, created, categories: tree.categories };
}

async function setupCloudRoute(ipc: MockIpc, opts?: { costCapMicros?: number | null }) {
  await ipc.aiUpdateSettings({
    enabled: true,
    monthlyCostCapMicros: opts?.costCapMicros ?? 5_000_000,
  });
  const provider = await ipc.aiUpsertProvider({
    kind: 'openai',
    name: 'OpenAI Cloud',
    baseUrl: 'https://api.openai.com/v1',
  });
  await ipc.aiSaveApiKey(provider.id, SECRET_KEY);
  await ipc.aiUpdateSettings({
    defaultProviderId: provider.id,
    defaultModel: 'gpt-4o-mini',
  });
  await ipc.aiSetRouting('categorize', provider.id, 'gpt-4o-mini');
  return provider;
}

async function runJobToCompletion(ipc: MockIpc, jobId: string, budgetId: string): Promise<AiJobRow> {
  for (let i = 0; i < 60; i++) {
    await vi.advanceTimersByTimeAsync(400);
    const jobs = await ipc.aiListJobs(budgetId, 10);
    const found = jobs.find((j) => j.id === jobId);
    if (found && !['queued', 'running'].includes(found.status)) return found;
  }
  throw new Error(`Job ${jobId} did not finish in time`);
}

describe('MockIpc AI service', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('rejects turning off the master AI or categorize switches and still enqueues jobs', async () => {
    const ipc = new MockIpc();
    const { budgetId } = await seedTransactions(ipc, ['Starbucks Coffee']);
    await setupCloudRoute(ipc);

    await expect(ipc.aiUpdateSettings({ enabled: false })).rejects.toMatchObject({
      code: 'validation_error',
    });
    await expect(ipc.aiUpdateSettings({ categorizeEnabled: false })).rejects.toMatchObject({
      code: 'validation_error',
    });
    const settings = await ipc.aiGetSettings();
    expect(settings.enabled).toBe(true);
    expect(settings.categorizeEnabled).toBe(true);

    const job = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 10, lane: 'interactive' });
    expect(job.id).toBeTruthy();
  });

  it('never exposes stored API keys in provider, settings, or egress payloads', async () => {
    const ipc = new MockIpc();
    await seedTransactions(ipc, ['Starbucks Coffee #123', 'Whole Foods Market']);
    const provider = await setupCloudRoute(ipc);

    const status = await ipc.aiSaveApiKey(provider.id, SECRET_KEY);
    expect(status).toEqual({ hasKey: true, keyLast4: '3210' });

    const providersJson = JSON.stringify(await ipc.aiListProviders());
    const settingsJson = JSON.stringify(await ipc.aiGetSettings());
    expect(providersJson).not.toContain(SECRET_KEY);
    expect(settingsJson).not.toContain(SECRET_KEY);

    const provView = (await ipc.aiListProviders()).find((p) => p.id === provider.id)!;
    expect(provView.hasKey).toBe(true);
    expect(provView.keyLast4).toBe('3210');

    const preview = await ipc.aiPreviewEgress({ providerId: provider.id, budgetId: null, limit: 5 });
    expect(JSON.stringify(preview)).not.toContain(SECRET_KEY);
    expect(preview.bodyJson).not.toContain(SECRET_KEY);
    expect(preview.bodyJson).toContain('\n'); // pretty-printed
    expect(preview.endpoint).toContain('api.openai.com');
    expect(preview.method).toBe('POST');

    // Probe works independently of routing or master switches (which cannot be turned off).
    const probe = await ipc.aiProbeProvider(provider.id, 'gpt-4o-mini');
    expect(probe.reachable).toBe(true);
    expect(probe.modelsFound).toContain('gpt-4o-mini');
  });

  it('produces deterministic review suggestions, applies overrides on accept, and restores on undo', async () => {
    vi.useFakeTimers();
    const ipc = new MockIpc();
    const payees = Array.from({ length: 8 }, (_, i) =>
      i % 2 === 0 ? `Starbucks Coffee #${1000 + i}` : `Whole Foods Market #${2000 + i}`,
    );
    const { budgetId, created, categories } = await seedTransactions(ipc, payees);
    await setupCloudRoute(ipc);
    const groceries = categories.find((c) => c.name === 'Groceries')!;
    const originalCategoryIds = new Map(created.map((t) => [t.id, t.categoryId]));

    const job = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 20, lane: 'interactive' });
    expect(job.status).toBe('queued');
    const done = await runJobToCompletion(ipc, job.id, budgetId);
    expect(done.status).toBe('succeeded');

    const suggestions = await ipc.aiListSuggestions(budgetId);
    expect(suggestions.length).toBe(8);
    for (const s of suggestions) {
      expect(s.aiConfidence).not.toBeNull();
      expect(s.aiConfidence!).toBeGreaterThanOrEqual(0.55);
      expect(s.aiConfidence!).toBeLessThanOrEqual(0.97);
      expect(s.suggestedCategoryId).toBeTruthy();
      // Review mode: categoryId unchanged until accepted.
      expect(s.categoryId).toBe(originalCategoryIds.get(s.id));
      expect(s.suggestedPayee).toBeTruthy();
    }

    const starbucks = suggestions.find((s) => s.rawPayee.includes('Starbucks'))!;
    const accepted = await ipc.aiAcceptSuggestions({
      budgetId,
      transactionIds: [starbucks.id],
      applyCleanedPayee: true,
      categoryOverrides: { [starbucks.id]: groceries.id },
    });
    expect(accepted.acceptedCount).toBe(1);
    expect(accepted.changeBatchId).toBeTruthy();

    let txns = (await ipc.listTransactions(budgetId, {})).items;
    const afterAccept = txns.find((t) => t.id === starbucks.id)!;
    expect(afterAccept.categoryId).toBe(groceries.id);
    expect(afterAccept.suggestedCategoryId ?? null).toBeNull();

    // Undo the accept batch restores uncategorized state.
    await ipc.undoChangeBatch(budgetId, accepted.changeBatchId!);
    txns = (await ipc.listTransactions(budgetId, {})).items;
    const afterUndo = txns.find((t) => t.id === starbucks.id)!;
    expect(afterUndo.categoryId).toBe(originalCategoryIds.get(starbucks.id));
  });

  it('records rejections as dismissals and clears them via reset-dismissals', async () => {
    vi.useFakeTimers();
    const ipc = new MockIpc();
    const { budgetId } = await seedTransactions(ipc, ['Starbucks Coffee A', 'Whole Foods Market B']);
    await setupCloudRoute(ipc);
    const job = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 10 });
    await runJobToCompletion(ipc, job.id, budgetId);

    const suggestions = await ipc.aiListSuggestions(budgetId);
    expect(suggestions.length).toBe(2);
    const rejected = await ipc.aiRejectSuggestions(budgetId, [suggestions[0].id]);
    expect(rejected).toBe(1);

    let counts = await ipc.aiReviewCounts(budgetId);
    expect(counts.dismissedCount).toBe(1);
    expect(counts.suggestionCount).toBe(1);

    // Dismissed item is skipped on a subsequent run.
    const job2 = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 10 });
    await runJobToCompletion(ipc, job2.id, budgetId);
    expect((await ipc.aiReviewCounts(budgetId)).dismissedCount).toBe(1);

    const cleared = await ipc.aiResetDismissals(budgetId);
    expect(cleared).toBe(1);
    counts = await ipc.aiReviewCounts(budgetId);
    expect(counts.dismissedCount).toBe(0);
  });

  it('stops cloud jobs with costCapReached when monthly spend exceeds the cap', async () => {
    vi.useFakeTimers();
    const ipc = new MockIpc();
    const payees = Array.from({ length: 40 }, (_, i) => `Starbucks Coffee Branch ${i}`);
    const { budgetId } = await seedTransactions(ipc, payees);
    // $0.000001 cap: after the first batch accrues non-zero spend, subsequent batches stop.
    await setupCloudRoute(ipc, { costCapMicros: 1 });

    const job = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 40, batchSize: 5 });
    const done = await runJobToCompletion(ipc, job.id, budgetId);
    expect(done.status).toBe('succeeded');
    const result = JSON.parse(done.resultJson!) as { costCapReached: boolean; processedCount: number };
    expect(result.costCapReached).toBe(true);
    expect(result.processedCount).toBeLessThan(40);
    expect(done.lastError).toContain('ai_cost_cap_exceeded');
    expect((await ipc.aiUsageSummary()).monthSpendMicros).toBeGreaterThan(0);
  });

  it('cancels an active job so it stops making progress', async () => {
    vi.useFakeTimers();
    const ipc = new MockIpc();
    const payees = Array.from({ length: 50 }, (_, i) => `Whole Foods Market Lane ${i}`);
    const { budgetId } = await seedTransactions(ipc, payees);
    await setupCloudRoute(ipc);

    const job = await ipc.aiEnqueueCategorizeJob(budgetId, { limit: 50, batchSize: 2 });
    const cancelled = await ipc.aiCancelJob(job.id);
    expect(cancelled.status).toBe('cancelled');

    await vi.advanceTimersByTimeAsync(1000);
    const fetched = await ipc.aiGetJob(job.id);
    expect(fetched.status).toBe('cancelled');
    expect(fetched.progressDone).toBe(0);
  });
});
