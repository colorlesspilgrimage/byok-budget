export type SecretBackend = 'keyring' | 'encrypted-file';

export interface AppHealth {
  version: string;
  dbPath: string;
  dbReady: boolean;
  secretBackend: SecretBackend;
  migrationCount: number;
  secretVaultLocked: boolean;
}

export interface Budget {
  id: string;
  name: string;
  currencyCode: string;
  createdAt: string;
  settingsJson: string;
}

export interface SecretPutStatus {
  stored: boolean;
  last4: string;
}
