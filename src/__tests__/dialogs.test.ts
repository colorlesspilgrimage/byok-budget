import { afterEach, describe, expect, it } from 'vitest';
import {
  __setDialogDriverForTests,
  __setMockDialogPathsForTests,
  pickBackupFile,
  pickCsvFile,
  pickSavePath,
  type DialogDriver,
} from '../lib/dialogs';

describe('native file dialogs wrapper', () => {
  afterEach(() => {
    __setDialogDriverForTests(null);
    __setMockDialogPathsForTests({});
  });

  it('uses driver open paths and filters for CSV and backup files', async () => {
    const calls: unknown[] = [];
    const driver: Partial<DialogDriver> = {
      open: async (opts) => {
        calls.push(opts);
        return '/home/user/statements/checking.csv';
      },
    };
    __setDialogDriverForTests(driver);

    expect(await pickCsvFile()).toBe('/home/user/statements/checking.csv');
    expect((calls[0] as { filters: { extensions: string[] }[] }).filters[0].extensions).toContain('csv');

    __setDialogDriverForTests({
      open: async (opts) => {
        calls.push(opts);
        return '/backups/household.bbkp';
      },
    });
    expect(await pickBackupFile()).toBe('/backups/household.bbkp');
    expect((calls[1] as { filters: { extensions: string[] }[] }).filters[0].extensions).toContain('bbkp');
  });

  it('returns null when driver returns null or multiple paths for single-pick', async () => {
    __setDialogDriverForTests({ open: async () => null });
    expect(await pickCsvFile()).toBeNull();

    __setDialogDriverForTests({ open: async () => ['/a.csv', '/b.csv'] });
    expect(await pickCsvFile()).toBeNull();
  });

  it('falls back to injected mock paths when driver throws or is omitted', async () => {
    __setDialogDriverForTests({
      open: async () => {
        throw new Error('no Tauri runtime');
      },
      save: async () => {
        throw new Error('no Tauri runtime');
      },
    });
    __setMockDialogPathsForTests({ open: '/mock/data.csv', save: '/mock/backup' });

    expect(await pickCsvFile()).toBe('/mock/data.csv');
    expect(await pickBackupFile()).toBe('/mock/data.csv');
    expect(await pickSavePath('backup', 'bbkp')).toBe('/mock/backup.bbkp');

    // Omitted driver methods use injected paths directly.
    __setDialogDriverForTests({});
    expect(await pickCsvFile()).toBe('/mock/data.csv');
  });

  it('normalizes save extensions and respects clean null cancellations', async () => {
    __setDialogDriverForTests({
      save: async (opts) => {
        const ext = opts?.filters?.[0]?.extensions[0] ?? 'csv';
        return ext === 'csv' ? '/tmp/export' : null;
      },
    });
    __setMockDialogPathsForTests({ save: '/tmp/ignored.csv' });

    expect(await pickSavePath('export', 'csv')).toBe('/tmp/export.csv');
    expect(await pickSavePath('export', 'csv')).toBe('/tmp/export.csv');

    __setDialogDriverForTests({
      save: async () => '/tmp/already.CSV',
    });
    expect(await pickSavePath('x', '.csv')).toBe('/tmp/already.CSV');

    __setDialogDriverForTests({ save: async () => null });
    expect(await pickSavePath('x', 'csv')).toBeNull();
  });
});
