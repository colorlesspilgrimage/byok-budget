import { invoke } from '@tauri-apps/api/core';
import type { AppHealth, Budget, SecretPutStatus } from '../types';

export interface IpcBridge {
  getAppHealth(): Promise<AppHealth>;
  listBudgets(): Promise<Budget[]>;
  createBudget(name: string, currencyCode: string): Promise<Budget>;
  secretPutStatus(label: string, secret: string): Promise<SecretPutStatus>;
  secretHas(label: string): Promise<boolean>;
  secretDelete(label: string): Promise<void>;
  unlockVault(passphrase: string): Promise<void>;
}

class TauriIpc implements IpcBridge {
  getAppHealth(): Promise<AppHealth> {
    return invoke<AppHealth>('get_app_health');
  }

  listBudgets(): Promise<Budget[]> {
    return invoke<Budget[]>('list_budgets');
  }

  createBudget(name: string, currencyCode: string): Promise<Budget> {
    return invoke<Budget>('create_budget', { name, currencyCode });
  }

  secretPutStatus(label: string, secret: string): Promise<SecretPutStatus> {
    return invoke<SecretPutStatus>('secret_put_status', { label, secret });
  }

  secretHas(label: string): Promise<boolean> {
    return invoke<boolean>('secret_has', { label });
  }

  secretDelete(label: string): Promise<void> {
    return invoke<void>('secret_delete', { label });
  }

  unlockVault(passphrase: string): Promise<void> {
    return invoke<void>('unlock_vault', { passphrase });
  }
}

/**
 * In-memory mock bridge for browser `vite dev` and automated UI tests.
 * Like the Rust command boundary, it never retains the secret value — only last4 metadata.
 */
export class MockIpc implements IpcBridge {
  private budgets: Budget[] = [
    {
      id: 'mock-budget-personal',
      name: 'Personal',
      currencyCode: 'USD',
      createdAt: new Date().toISOString(),
      settingsJson: '{}',
    },
  ];
  private storedLabels = new Set<string>();
  private vaultLocked = false;
  private nextId = 1;

  async getAppHealth(): Promise<AppHealth> {
    return {
      version: '0.1.0 (browser mock)',
      dbPath: '/mock/app-data/byok-budget/budget.db',
      dbReady: true,
      secretBackend: 'keyring',
      migrationCount: 1,
      secretVaultLocked: this.vaultLocked,
    };
  }

  async listBudgets(): Promise<Budget[]> {
    return [...this.budgets];
  }

  async createBudget(name: string, currencyCode: string): Promise<Budget> {
    const trimmed = name.trim();
    const currency = currencyCode.trim().toUpperCase();
    if (!trimmed || trimmed.length > 100) {
      throw new Error('Budget name must be between 1 and 100 characters');
    }
    if (!/^[A-Z]{3}$/.test(currency)) {
      throw new Error('Currency must be a 3-letter ISO code');
    }
    const budget: Budget = {
      id: `mock-budget-${this.nextId++}`,
      name: trimmed,
      currencyCode: currency,
      createdAt: new Date().toISOString(),
      settingsJson: '{}',
    };
    this.budgets.push(budget);
    return budget;
  }

  async secretPutStatus(label: string, secret: string): Promise<SecretPutStatus> {
    if (!isValidLabel(label)) {
      throw new Error(
        "Label must be 1-64 characters using letters, digits, '_', '-', '.'",
      );
    }
    if (!secret) {
      throw new Error('Secret value must not be empty');
    }
    const normalized = label.trim();
    const chars = [...secret];
    const last4 = chars.slice(-4).join('');
    this.storedLabels.add(normalized);
    return { stored: true, last4 };
  }

  async secretHas(label: string): Promise<boolean> {
    if (!isValidLabel(label)) {
      return false;
    }
    return this.storedLabels.has(label.trim());
  }

  async secretDelete(label: string): Promise<void> {
    const normalized = label.trim();
    this.storedLabels.delete(normalized);
  }

  async unlockVault(passphrase: string): Promise<void> {
    if (passphrase.length < 8) {
      throw new Error('Passphrase must be at least 8 characters');
    }
    this.vaultLocked = false;
  }
}

function isValidLabel(label: string): boolean {
  return /^[A-Za-z0-9_.-]{1,64}$/.test(label.trim());
}

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

export function formatIpcError(err: unknown): string {
  if (err instanceof Error) {
    return err.message;
  }
  if (typeof err === 'string') {
    return err;
  }
  if (err && typeof err === 'object' && 'message' in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

let singleton: IpcBridge | null = null;

export function getDefaultIpc(): IpcBridge {
  if (!singleton) {
    singleton = isTauriRuntime() ? new TauriIpc() : new MockIpc();
  }
  return singleton;
}
