export const ROUTING_TASK_LABELS: Record<string, string> = {
  categorize: 'Categorize',
  merchant_clean: 'Merchant clean',
  budget_plan: 'Budget plan',
  chat: 'Chat',
  csv_map: 'CSV map',
};

export const ROUTING_TASKS = [
  'categorize',
  'merchant_clean',
  'budget_plan',
  'chat',
  'csv_map',
] as const;

export function microsToUsd(micros: number): number {
  return micros / 1_000_000;
}

export function usdToMicros(usd: number): number {
  return Math.round(usd * 1_000_000);
}

export function formatUsdMicros(micros: number): string {
  const usd = micros / 1_000_000;
  if (usd !== 0 && Math.abs(usd) < 0.01) return `$${usd.toFixed(6)}`;
  return `$${usd.toFixed(usd >= 100 ? 2 : 4)}`;
}

export function isLocalBaseUrl(baseUrl: string): boolean {
  try {
    const u = new URL(baseUrl);
    const host = u.hostname.replace(/^\[|\]$/g, '').toLowerCase();
    if (host === 'localhost' || host === '::1') return true;
    if (/^127\./.test(host)) return true;
    if (/^10\./.test(host) || /^192\.168\./.test(host)) return true;
    if (/^172\.(1[6-9]|2\d|3[01])\./.test(host)) return true;
    return false;
  } catch {
    return false;
  }
}

export function confidenceBadgeVariant(
  confidence: number,
  threshold: number,
): 'success' | 'accent' | 'warning' {
  if (confidence >= threshold) return 'success';
  if (confidence >= Math.max(0.5, threshold - 0.25)) return 'accent';
  return 'warning';
}
