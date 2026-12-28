-- OAuth subscription auto-refresh metadata (non-secret; refresh tokens live only in the OS secret store).
ALTER TABLE ai_providers ADD COLUMN oauth_source TEXT;
ALTER TABLE ai_providers ADD COLUMN oauth_expires_at TEXT;
ALTER TABLE ai_providers ADD COLUMN oauth_refresh_error TEXT;
