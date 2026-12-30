# Changelog

All notable changes to byok-budget are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed — UI overhaul

- Redesigned the app shell as a persistent left sidebar with a slim top bar,
  a warm paper/pine "household ledger" palette, and self-hosted Instrument
  Sans + Newsreader (display) fonts.
- Restyled feed summary, filter toolbar, transaction rows, agent panel,
  modals, and form primitives; removed duplicated page headings inside
  modals.
- Fixed dark mode so `bg-white` surfaces flip to ink and `dark:` utilities
  reliably override base utilities.

## [1.1.0] - 2026-12-30

### Changed — internal refactoring, dependencies, and CI

- Consolidated connector HTTP, sync, and ingestion code shared by Plaid and
  SimpleFIN (extracted connector HTTP infrastructure, shared bank ingestion
  core, lazy-loaded mock IPC).
- Replaced hand-written Tauri command wrappers with the `ipc_command`
  proc-macro and a declarative TypeScript `TAURI_COMMAND_ROUTES` table.
- Single-sourced the `TableDef` schema in `src-tauri/src/db/schema.rs` and
  consolidated Rust integration tests into shared suites (`accounting_suite`,
  `ai_suite`, `connectors_suite`).
- Reworked the frontend workspace shell (`PAGES`, `WorkspaceProvider`,
  `QueryStore`) with shared bank UI and `Patch` types.
- Unified AI provider presets and setup flow.
- Moved historical docs to `docs/archive/` and added `scripts/check_docs.py`
  (front matter and relative-link validation) plus its tests.
- Split/extended CI checks and skipped the slow PR `tauri-compile` job on pull
  requests (runs on main merges and manual dispatches only).
- Upgraded Rust dependencies (schemars 1.2, rand 0.10, aes-gcm 0.11, sha2 0.11,
  argon2 0.6, base64 0.23), npm dev dependencies (Vitest 5, jsdom 31,
  eslint-plugin-react-hooks 7, globals 17, @types/node 26), and GitHub Actions
  (checkout v7, setup-node v7, pnpm/action-setup v6, upload-artifact v7,
  download-artifact v8).

## [1.0.0] - 2026-12-27

Initial public release: a local-first desktop envelope budgeting app (Tauri 2,
React 19/TypeScript, Rust + SQLite) with an always-on AI budget manager and
bring-your-own-key credentials.

### Added

- **Local-first envelope budgeting:** Ready to Assign / Available / Budgeted /
  Activity / Move Money, hold-for-next-month, credit-card payment envelopes,
  overspending policies, linked transfers, transaction splits, reconciliation,
  and full undo via `change_batches`.
- **CSV import, rules & exports:** four-step import wizard with bank presets,
  duplicate detection, undoable batch rollback, deterministic prioritized
  rules with dry-run preview, merchant memory, and JSON/CSV exports.
- **Bank sync without a middleman server:**
  - Plaid with BYO `client_id`/`secret`, Hosted Link in the system browser,
    cursor-based `/transactions/sync`, pending-to-posted merging, Update Mode
    re-auth, and safe disconnect options.
  - SimpleFIN Bridge support with setup-token claim, keychain-only Access URL
    storage, account mapping, re-auth, and safe disconnect.
- **Always-on AI (BYOK / subscription / local):** AI Activation Gate for API
  keys, Claude/ChatGPT subscription OAuth (in-app PKCE sign-in, CLI login
  import, automatic token refresh), or local Ollama/LM Studio; OpenAI,
  Anthropic, OpenRouter, and custom OpenAI-compatible endpoints; per-task model
  routing, privacy scopes, redaction, Data Egress Preview, and a default
  $5/month cloud cost cap.
- **AI-managed transaction feed + Budget Agent:** inline categorization,
  Accept/Dismiss suggestions, proactive local insights, streaming chat with
  read-only tools, and proposal-based (Apply/Reject, undoable) budget changes.
- **Goals, bills & reports:** savings goals, AI Budget Plan (zero-sum
  reconciled), recurring bill detection, cash-flow and spending reports, and a
  removable synthetic demo budget.
- **Encrypted backups & round-trip:** Argon2id + AES-256-GCM `.bbkp` backups
  with pre-restore snapshots, plus full JSON export/import.
- **Desktop polish:** 5-step onboarding, command palette, new-transaction
  modal, native menus, dark mode, window-state persistence, opt-in tray
  background sync and OS notifications.
- **Signed updates on unsigned OS builds:** Tauri Updater with minisign
  signature verification against a pinned public key, explicit download/restart
  click, opt-in startup update check, and `SHA256SUMS.txt` on every release.

[Unreleased]: https://github.com/colorlesspilgrimage/byok-budget/compare/v1.1.0...HEAD
[1.1.0]: https://github.com/colorlesspilgrimage/byok-budget/releases/tag/v1.1.0
[1.0.0]: https://github.com/colorlesspilgrimage/byok-budget/releases/tag/v1.0.0
