import { configure, screen } from '@testing-library/react';
import type { userEvent } from '@testing-library/user-event';
import type { MockIpc } from '../lib/mockIpc';

// Lazily loaded page/overlay chunks resolve asynchronously; allow slower CI
// machines enough time for Suspense-driven content to appear.
configure({ asyncUtilTimeout: 5000 });

type User = ReturnType<typeof userEvent.setup>;

export async function activateMockAi(ipc: MockIpc, apiKey = 'sk-test-core-ai-987654321') {
  const existing = (await ipc.aiListProviders())[0];
  const provider =
    existing ??
    (await ipc.aiUpsertProvider({
      kind: 'openai',
      name: 'Test OpenAI',
      baseUrl: 'https://api.openai.com/v1',
      contextWindow: 128000,
      authMode: 'api_key',
    }));
  await ipc.aiSaveApiKey(provider.id, apiKey);
  const r = await ipc.aiActivateProvider({ providerId: provider.id, model: 'gpt-4o-mini' });
  if (!r.ready) throw new Error(`Mock AI activation failed: ${r.reason}`);
  return provider;
}

export async function openMoreTool(user: User, label: string | RegExp) {
  await user.click(screen.getByRole('button', { name: 'More tools and pages' }));
  await user.click(await screen.findByRole('menuitem', { name: label }));
}
