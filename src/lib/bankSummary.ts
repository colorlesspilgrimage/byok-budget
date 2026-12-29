export type BankProviderKind = 'plaid' | 'simplefin';

export interface BankSyncSummaryLike {
  id: string;
  addedCount: number;
  modifiedCount: number;
  errorMessage?: string | null;
  errorCode?: string | null;
  status?: string | null;
}

export interface BankSyncSummaryView {
  ok: boolean;
  failedCount: number;
  text: string;
}

/**
 * One formatter for Plaid and SimpleFIN sync summaries (header menu action, BanksPage and
 * SimpleFinSection all route through this).
 */
export function formatBankSyncSummaries(
  provider: BankProviderKind,
  summaries: BankSyncSummaryLike[],
  resolveLabel: (id: string) => string = (id) => id,
): BankSyncSummaryView {
  if (provider === 'simplefin') {
    const added = summaries.reduce((sum, s) => sum + s.addedCount, 0);
    const modified = summaries.reduce((sum, s) => sum + s.modifiedCount, 0);
    const needsReauth = summaries.some((s) => s.status === 'needs_reauth');
    if (needsReauth) {
      return {
        ok: false,
        failedCount: summaries.filter((s) => s.status === 'needs_reauth').length,
        text: 'SimpleFIN sync needs re-authentication. Add a fresh setup token to reconnect the connection.',
      };
    }
    const failed = summaries.filter((s) => s.status && s.status !== 'ok');
    if (failed.length > 0) {
      return {
        ok: false,
        failedCount: failed.length,
        text: `SimpleFIN sync failed for ${failed.length} connection(s): ${failed
          .map((s) => `${resolveLabel(s.id)}: ${s.errorMessage ?? s.status}`)
          .join('; ')}.`,
      };
    }
    return {
      ok: true,
      failedCount: 0,
      text: `SimpleFIN sync finished: ${added} added, ${modified} modified.`,
    };
  }

  const added = summaries.reduce((sum, x) => sum + x.addedCount, 0);
  const modified = summaries.reduce((sum, x) => sum + x.modifiedCount, 0);
  const failed = summaries.filter((s) => Boolean(s.errorMessage || s.errorCode));
  if (failed.length === 0) {
    return {
      ok: true,
      failedCount: 0,
      text: `Plaid sync finished for ${summaries.length} item(s) (${added} added, ${modified} modified); AI categorization is running automatically.`,
    };
  }
  const succeededCount = summaries.length - failed.length;
  const details = failed
    .map((s) => {
      const message = s.errorMessage ?? 'Unknown sync error';
      const code = s.errorCode && s.errorCode !== message ? ` (${s.errorCode})` : '';
      return `${resolveLabel(s.id)}: ${message}${code}`;
    })
    .join('; ');
  const partial =
    succeededCount > 0
      ? ` ${succeededCount} other item(s) synced successfully (${added} added, ${modified} modified).`
      : '';
  return {
    ok: false,
    failedCount: failed.length,
    text: `Sync failed for ${failed.length} item(s): ${details}.${partial}`,
  };
}
