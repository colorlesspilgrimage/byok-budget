import { useCallback, useEffect, useRef, useState } from 'react';
import { Bell, Download, PanelBottom, RefreshCw } from 'lucide-react';
import type { IpcBridge } from '../../lib/ipc';
import { formatIpcError } from '../../lib/ipc';
import type { UpdateCheckInfo } from '../../types';
import { Badge } from '../ui/badge';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader } from '../ui/card';

export function DesktopBehaviorCard({
  ipc,
  onReopenOnboarding,
}: {
  ipc: IpcBridge;
  onReopenOnboarding: () => void;
}) {
  const [trayClose, setTrayClose] = useState(false);
  const [notifications, setNotifications] = useState(false);
  const [autoUpdates, setAutoUpdates] = useState(false);
  const [permission, setPermission] = useState<string>('prompt');
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const [flags, perm] = await Promise.all([
        ipc.getAppFlags(),
        ipc.getNotificationPermission(),
      ]);
      setTrayClose(flags.minimize_to_tray_on_close === 'true');
      setNotifications(flags.notifications_enabled === 'true');
      setAutoUpdates(flags.auto_check_updates === 'true');
      setPermission(perm);
      setLoaded(true);
      setError(null);
    } catch (err) {
      setError(formatIpcError(err));
    }
  }, [ipc]);

  useEffect(() => {
    void load();
  }, [load]);

  async function toggleFlag(key: string, checked: boolean, setter: (v: boolean) => void) {
    setError(null);
    try {
      const next = await ipc.setAppFlag(key, checked ? 'true' : 'false');
      setter(next[key as keyof typeof next] === 'true');
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  async function toggleNotifications(checked: boolean) {
    setError(null);
    try {
      if (checked) {
        const perm = await ipc.requestNotificationPermission();
        setPermission(perm);
      }
      const next = await ipc.setAppFlag('notifications_enabled', checked ? 'true' : 'false');
      setNotifications(next.notifications_enabled === 'true');
    } catch (err) {
      setError(formatIpcError(err));
    }
  }

  return (
    <Card>
      <CardHeader
        title="Desktop, background & onboarding"
        description="Opt-in tray behavior, permission-gated OS notifications, and startup update checks. All default to off."
        action={<PanelBottom className="h-4 w-4 text-slate-400" aria-hidden="true" />}
      />
      <CardContent className="space-y-4">
        {error && (
          <p role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </p>
        )}
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            aria-label="Minimize to system tray on close"
            checked={trayClose}
            disabled={!loaded}
            onChange={(e) => void toggleFlag('minimize_to_tray_on_close', e.target.checked, setTrayClose)}
            className="mt-1"
          />
          <span>
            <span className="block text-sm font-medium text-slate-800 dark:text-slate-200">
              Minimize to system tray on close
            </span>
            <span className="block text-xs text-slate-500 dark:text-slate-400">
              Closing the window hides it to the tray instead of quitting. Use the tray menu&apos;s Show or Quit to bring
              it back or exit fully.
            </span>
          </span>
        </label>

        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            aria-label="Enable desktop notifications"
            checked={notifications}
            disabled={!loaded}
            onChange={(e) => void toggleNotifications(e.target.checked)}
            className="mt-1"
          />
          <span>
            <span className="block text-sm font-medium text-slate-800 dark:text-slate-200">
              Enable desktop notifications
            </span>
            <span className="block text-xs text-slate-500 dark:text-slate-400">
              Notifies only when a Plaid bank login needs reconnecting or consent expires within 14 days (at most once
              per item per day).
            </span>
          </span>
        </label>

        <div className="flex flex-wrap items-center gap-2 text-xs text-slate-600 dark:text-slate-300">
          <Bell className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
          <span>Notification permission: {permission}</span>
          {notifications && permission !== 'granted' && (
            <Badge variant="warning">OS notifications may be blocked by system settings</Badge>
          )}
        </div>

        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            aria-label="Automatically check for updates on startup"
            checked={autoUpdates}
            disabled={!loaded}
            onChange={(e) =>
              void toggleFlag('auto_check_updates', e.target.checked, setAutoUpdates)
            }
            className="mt-1"
          />
          <span>
            <span className="block text-sm font-medium text-slate-800 dark:text-slate-200">
              Automatically check for updates on startup
            </span>
            <span className="block text-xs text-slate-500 dark:text-slate-400">
              Silent check once 5 seconds after launch in release builds. Shows an &quot;Update available&quot; header
              pill — never downloads automatically.
            </span>
          </span>
        </label>

        <div className="border-t border-slate-100 pt-4 dark:border-slate-800">
          <Button type="button" size="sm" variant="secondary" onClick={onReopenOnboarding}>
            Reopen onboarding guide
          </Button>
        </div>
      </CardContent>
    </Card>
  );
}

export function UpdatesAboutCard({
  ipc,
  version,
  checkTrigger = 0,
}: {
  ipc: IpcBridge;
  version: string | null;
  checkTrigger?: number;
}) {
  const [status, setStatus] = useState<'idle' | 'checking' | 'up-to-date' | 'available' | 'installing' | 'error'>(
    'idle',
  );
  const [info, setInfo] = useState<UpdateCheckInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ downloaded: number; contentLength: number | null } | null>(null);
  const [installDone, setInstallDone] = useState(false);
  const lastTriggerRef = useRef(checkTrigger);

  useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void ipc
      .onUpdaterProgress((p) => {
        if (active) setProgress({ downloaded: p.downloaded, contentLength: p.contentLength ?? null });
      })
      .then((fn) => {
        if (active) unlisten = fn;
        else fn();
      })
      .catch(() => {
        // Event subscription is best-effort (e.g. non-Tauri test environments).
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [ipc]);

  const runCheck = useCallback(async () => {
    setStatus('checking');
    setError(null);
    setInstallDone(false);
    setProgress(null);
    try {
      const res = await ipc.updaterCheck();
      setInfo(res);
      setStatus(res.available ? 'available' : 'up-to-date');
    } catch (err) {
      setStatus('error');
      setError(formatIpcError(err));
    }
  }, [ipc]);

  useEffect(() => {
    if (checkTrigger !== lastTriggerRef.current) {
      lastTriggerRef.current = checkTrigger;
      void runCheck();
    }
  }, [checkTrigger, runCheck]);

  async function installUpdate() {
    setStatus('installing');
    setError(null);
    setInstallDone(false);
    setProgress({ downloaded: 0, contentLength: null });
    try {
      await ipc.updaterInstallAndRestart();
      setInstallDone(true);
      // In a real Tauri release build app.restart() runs here; in mock we stay mounted.
      setStatus('available');
    } catch (err) {
      setStatus('error');
      setError(formatIpcError(err));
    }
  }

  const pct =
    progress && progress.contentLength && progress.contentLength > 0
      ? Math.min(100, Math.round((progress.downloaded / progress.contentLength) * 100))
      : progress
        ? 100
        : 0;
  const displayVersion = version ?? info?.currentVersion ?? '—';

  return (
    <Card>
      <CardHeader
        title="Updates & About"
        description={`Version ${displayVersion} · Tauri Updater verifies minisign signatures before installing.`}
        action={<Download className="h-4 w-4 text-slate-400" aria-hidden="true" />}
      />
      <CardContent className="space-y-4">
        <div className="flex flex-wrap items-center gap-2 text-sm">
          <Badge variant="accent">byok-budget {displayVersion}</Badge>
          <span className="text-xs text-slate-500 dark:text-slate-400">
            Bundle ID com.byokbudget.app · MIT License. OS installers are unsigned; updater artifacts are signed.
          </span>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button type="button" size="sm" variant="secondary" onClick={() => void runCheck()} disabled={status === 'checking' || status === 'installing'}>
            <RefreshCw className={`h-3.5 w-3.5 ${status === 'checking' ? 'animate-spin' : ''}`} aria-hidden="true" />
            Check for updates
          </Button>
          {status === 'available' && info?.available && (
            <Button type="button" size="sm" onClick={() => void installUpdate()}>
              <Download className="h-3.5 w-3.5" aria-hidden="true" /> Download and restart
            </Button>
          )}
        </div>

        {status === 'idle' && (
          <p className="text-sm text-slate-600 dark:text-slate-300">
            Click &quot;Check for updates&quot; to check GitHub Releases. Updates never download automatically.
          </p>
        )}
        {status === 'checking' && (
          <p role="status" className="text-sm text-slate-600 dark:text-slate-300">
            Checking for updates...
          </p>
        )}
        {status === 'up-to-date' && (
          <p role="status" className="rounded-lg bg-emerald-50 p-3 text-sm text-emerald-800 dark:bg-emerald-950 dark:text-emerald-200">
            You&apos;re up to date ({info?.currentVersion ?? displayVersion}).
          </p>
        )}
        {status === 'available' && info?.available && (
          <div role="status" className="space-y-2 rounded-lg border border-accent-200 bg-accent-50/60 p-3 dark:border-accent-900 dark:bg-accent-950/40">
            <p className="text-sm font-semibold text-slate-900 dark:text-slate-100">
              Update available: {info.version}
            </p>
            {info.date && <p className="text-xs text-slate-500 dark:text-slate-400">Published: {info.date}</p>}
            {info.body && (
              <pre className="max-h-40 overflow-y-auto whitespace-pre-wrap rounded bg-white/80 p-2 font-sans text-xs text-slate-700 dark:bg-slate-950 dark:text-slate-300">
                {info.body}
              </pre>
            )}
          </div>
        )}

        {status === 'installing' && (
          <div className="space-y-2">
            <p className="text-sm text-slate-700 dark:text-slate-200">Downloading and verifying update... {pct}%</p>
            <div
              role="progressbar"
              aria-label="Update download progress"
              aria-valuenow={pct}
              aria-valuemin={0}
              aria-valuemax={100}
              className="h-2.5 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800"
            >
              <div className="h-full bg-accent-600 transition-all" style={{ width: `${pct}%` }} />
            </div>
          </div>
        )}
        {installDone && status === 'available' && (
          <p role="status" className="text-xs text-emerald-700 dark:text-emerald-300">
            Update package downloaded and signature verified (simulated in browser mock — app would now restart).
          </p>
        )}
        {status === 'error' && (
          <p role="alert" className="rounded-lg bg-red-50 p-3 text-sm text-red-700 dark:bg-red-950 dark:text-red-300">
            {error}
          </p>
        )}
        <p className="text-xs text-slate-500 dark:text-slate-400">
          Linux note: in-app updates apply to AppImage builds. If you installed the .deb package, download and install
          the newer .deb manually from Releases (verify SHA256SUMS.txt).
        </p>
      </CardContent>
    </Card>
  );
}
