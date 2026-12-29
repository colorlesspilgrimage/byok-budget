import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it, vi } from 'vitest';
import { formatIpcError, isTauriRuntime } from '../lib/ipc';
import { MockIpc } from '../lib/mockIpc';

function sqlMigrationCount(): number {
  const dir = join(process.cwd(), 'src-tauri', 'migrations');
  return readdirSync(dir).filter((f) => f.endsWith('.sql')).length;
}

describe('ipc bridge', () => {
  it('MockIpc returns health and lists/creates budgets', async () => {
    const ipc = new MockIpc();
    const health = await ipc.getAppHealth();
    expect(health.dbReady).toBe(true);
    const actualMigrations = sqlMigrationCount();
    expect(actualMigrations).toBeGreaterThanOrEqual(11);
    expect(health.migrationCount).toBe(actualMigrations);
    expect(health.secretBackend).toBe('keyring');

    const initial = await ipc.listBudgets();
    expect(initial).toHaveLength(1);
    expect(initial[0].currencyCode).toBe('USD');

    const created = await ipc.createBudget('  Vacation  ', 'eur');
    expect(created.name).toBe('Vacation');
    expect(created.currencyCode).toBe('EUR');
    expect(await ipc.listBudgets()).toHaveLength(2);
  });

  it('MockIpc rejects invalid budget input', async () => {
    const ipc = new MockIpc();
    await expect(ipc.createBudget('', 'USD')).rejects.toThrow();
    await expect(ipc.createBudget('Test', 'DOLLAR')).rejects.toThrow();
  });

  it('MockIpc stores only metadata and returns last4 without keeping secret value', async () => {
    const ipc = new MockIpc();
    const secret = 'sk-test-42424299';
    const res = await ipc.secretPutStatus('my-key', secret);
    expect(res).toEqual({ stored: true, last4: '4299' });
    expect(await ipc.secretHas('my-key')).toBe(true);
    expect(JSON.stringify(await ipc.secretHas('my-key'))).not.toContain(secret);

    await ipc.secretDelete('my-key');
    expect(await ipc.secretHas('my-key')).toBe(false);
  });

  it('MockIpc rejects reserved or unsafe labels and bad passphrases', async () => {
    const ipc = new MockIpc();
    await expect(ipc.secretPutStatus('plaid:secret', 'abc')).rejects.toThrow();
    await expect(ipc.unlockVault('short')).rejects.toThrow();
    await expect(ipc.unlockVault('long-enough-pass')).resolves.toBeUndefined();
  });

  it('detects non-Tauri environment and formats errors cleanly', () => {
    expect(isTauriRuntime()).toBe(false);
    expect(formatIpcError(new Error('boom'))).toBe('boom');
    expect(formatIpcError('plain error')).toBe('plain error');
    expect(formatIpcError({ message: 'structured' })).toBe('structured');
  });

  it('supports subclassing / stubbing for Tauri invoke delegation', async () => {
    const ipc = new MockIpc();
    const spy = vi.spyOn(ipc, 'secretPutStatus');
    await ipc.secretPutStatus('label-1', 'abcd1234');
    expect(spy).toHaveBeenCalledWith('label-1', 'abcd1234');
  });
});
