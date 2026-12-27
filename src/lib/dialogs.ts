import { open, save, type OpenDialogOptions, type SaveDialogOptions } from '@tauri-apps/plugin-dialog';

/**
 * Cross-platform native file dialogs via tauri-plugin-dialog.
 * Supports test-time path injection (and non-Tauri browser preview) without invoking Rust GTK commands.
 */
export interface DialogDriver {
  open(options?: OpenDialogOptions): Promise<string | string[] | null>;
  save(options?: SaveDialogOptions): Promise<string | null>;
}

let driverOverride: Partial<DialogDriver> | null = null;
let injectedPaths: { open?: string | null; save?: string | null } = {};

export function __setDialogDriverForTests(driver: Partial<DialogDriver> | null): void {
  driverOverride = driver;
}

export function __setMockDialogPathsForTests(paths: { open?: string | null; save?: string | null }): void {
  injectedPaths = paths ?? {};
}

function activeDriver(): Partial<DialogDriver> {
  return driverOverride ?? { open, save };
}

export async function pickCsvFile(): Promise<string | null> {
  const drv = activeDriver();
  if (drv.open) {
    try {
      const picked = await drv.open({
        title: 'Choose CSV file to import',
        multiple: false,
        directory: false,
        filters: [
          { name: 'CSV files', extensions: ['csv'] },
          { name: 'All files', extensions: ['*'] },
        ],
      });
      return typeof picked === 'string' ? picked : null;
    } catch {
      // Fall through to injected path (e.g. non-Tauri browser preview).
    }
  }
  return injectedPaths.open ?? null;
}

export async function pickBackupFile(): Promise<string | null> {
  const drv = activeDriver();
  if (drv.open) {
    try {
      const picked = await drv.open({
        title: 'Choose encrypted backup file',
        multiple: false,
        directory: false,
        filters: [
          { name: 'BYOK Budget encrypted backup', extensions: ['bbkp'] },
          { name: 'All files', extensions: ['*'] },
        ],
      });
      return typeof picked === 'string' ? picked : null;
    } catch {
      // Fall through to injected path.
    }
  }
  return injectedPaths.open ?? null;
}

export async function pickSavePath(
  defaultName?: string | null,
  extension?: string | null,
  label?: string | null,
): Promise<string | null> {
  const ext = (extension ?? 'csv').replace(/^\./, '');
  const drv = activeDriver();
  if (drv.save) {
    try {
      const picked = await drv.save({
        title: 'Choose save location',
        defaultPath: defaultName ?? undefined,
        filters: [{ name: label ?? 'Export file', extensions: [ext] }],
      });
      if (picked) {
        return picked.toLowerCase().endsWith(`.${ext.toLowerCase()}`) ? picked : `${picked}.${ext}`;
      }
      return null;
    } catch {
      // Fall through to injected path.
    }
  }
  if (injectedPaths.save) {
    const p = injectedPaths.save;
    return p.toLowerCase().endsWith(`.${ext.toLowerCase()}`) ? p : `${p}.${ext}`;
  }
  return null;
}
