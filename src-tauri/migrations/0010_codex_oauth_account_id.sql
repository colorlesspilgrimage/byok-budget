-- Non-secret ChatGPT account identifier needed for Codex Responses `ChatGPT-Account-ID` header.
ALTER TABLE ai_providers ADD COLUMN oauth_account_id TEXT;
