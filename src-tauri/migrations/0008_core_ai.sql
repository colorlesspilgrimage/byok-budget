-- Core AI architecture: AI is always on, categorization is built-in, Plaid sync feeds AI categorization.
UPDATE ai_settings SET enabled = 1, categorize_enabled = 1, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = 1;
UPDATE plaid_settings SET auto_ai_on_sync = 1, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = 1;

-- Provider credential mode: raw API key ('api_key') or subscription OAuth bearer token ('oauth').
ALTER TABLE ai_providers ADD COLUMN auth_mode TEXT NOT NULL DEFAULT 'api_key' CHECK (auth_mode IN ('api_key', 'oauth'));

-- Defense-in-depth at the SQLite layer so the master/categorization switches can never be turned off.
CREATE TRIGGER ai_settings_core_insert
AFTER INSERT ON ai_settings
BEGIN
    UPDATE ai_settings SET enabled = 1, categorize_enabled = 1 WHERE id = NEW.id;
END;

CREATE TRIGGER ai_settings_core_update
AFTER UPDATE OF enabled, categorize_enabled ON ai_settings
BEGIN
    UPDATE ai_settings SET enabled = 1, categorize_enabled = 1 WHERE id = NEW.id;
END;
