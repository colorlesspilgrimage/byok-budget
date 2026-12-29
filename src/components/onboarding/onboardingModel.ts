import type { TabId } from '../../lib/tabs';

export type StartingPoint = 'demo' | 'csv' | 'plaid' | 'clean';

export const STEP_TITLES = [
  'Welcome & budget',
  'Starting point',
  'Plaid setup (optional)',
  'AI / BYOK setup (required)',
  'Ready summary',
];

export const STARTING_POINTS: Array<{ id: StartingPoint; title: string; desc: string }> = [
  { id: 'demo', title: 'Explore a synthetic demo', desc: 'Create and open a synthetic six-month demo budget labeled DEMO DATA — safe to experiment with.' },
  { id: 'csv', title: 'Import bank CSV', desc: 'Finish onboarding on the Import page with a 4-step bank CSV wizard and rollback support.' },
  { id: 'plaid', title: 'Connect banks with Plaid', desc: 'Configure your own Plaid developer credentials and connect banks via Hosted Link.' },
  { id: 'clean', title: 'Start clean', desc: 'Use a clean real budget with default categories and add accounts manually.' },
];

export function landingTabFor(source: StartingPoint): TabId {
  return source === 'csv' ? 'import' : source === 'plaid' ? 'banks' : 'budget';
}

export function startingPointTitle(source: StartingPoint): string {
  return {
    demo: 'Explore a synthetic demo',
    csv: 'Import bank CSV',
    plaid: 'Connect banks with Plaid',
    clean: 'Start clean',
  }[source];
}
