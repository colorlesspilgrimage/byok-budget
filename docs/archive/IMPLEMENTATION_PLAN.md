---
status: historical
verified: 2026-12-29
---

> **Post-v1.0 update (core AI architecture):** AI is now a required, non-toggleable core feature (migration `0008` and SQLite triggers enforce `enabled = 1`, `categorize_enabled = 1`). The sidebar was replaced by a single-page transaction feed + persistent Budget Agent panel, with contextual modals for secondary tools. References below to AI being "off by default" or gated by a master switch describe the original milestone plan and are superseded by `docs/USER_GUIDE.md`.

# Implementation Plan: byok-budget (Local Desktop + Plaid + BYOK)

*Historical planning document (baseline December 27, 2026). Milestones M0–M6 are implemented in v1.0.0; see [`../../README.md`](../../README.md) and [`../USER_GUIDE.md`](../USER_GUIDE.md) for current product status and usage. All major v1 decisions are locked in (see §10): **local Tauri desktop app** (`com.byokbudget.app`, MIT, unsigned OS installers) with **Plaid** bank sync and **BYOK** LLM inference.*

Companion document: [`../PLAID_DESKTOP.md`](../PLAID_DESKTOP.md) details the Plaid Hosted Link + cursor-sync design and compliance notes.

---

## 1. Scope & guiding principles

**Product shape:** A cross-platform **local desktop application** for macOS, Windows, and Linux. All financial records live in a local SQLite database in the user's OS application-data directory. AI features call the user's chosen LLM provider directly from the desktop app using the user's own API key (BYOK). Bank sync calls Plaid directly from the desktop app using Plaid credentials configured by the user — there is **no byok-budget cloud server** in v1.

**Principles**
1. **Deterministic finance core; probabilistic intelligence around it.** Rust domain code and SQL compute balances, rollovers, and allocations. LLMs never compute authoritative balances and never write to the database directly.
2. **Secrets never enter the webview.** LLM API keys, Plaid `client_secret`, and Plaid `access_token`s are created/read/used only inside the Rust process and persisted via the OS keychain. Frontend TypeScript receives metadata (provider names, `key_last4`, account masks, connection status) — never raw secrets.
3. **Rules first, AI second, humans approve.** Deterministic rules and merchant memory handle known merchants for free. AI handles the long tail. AI proposals preview as diffs and commit as reversible batches.
4. **Works completely without network or AI.** Envelope budgeting, manual transactions, CSV import, rules, reports, reconciliation, and exports all work offline.
5. **Desktop-appropriate background work.** Scheduled sync and background AI categorization run while the app is running (and catch up on launch/resume). v1 does not install a privileged OS daemon or background service.

---

## 2. Recommended technical stack

| Layer | Choice | Why |
|---|---|---|
| Desktop shell | **Tauri 2** (Rust + OS webview) | Small installer/memory footprint compared with Electron; native OS keychain, deep-link, file-dialog, updater, and opener plugins; keeps secrets in the Rust process instead of a Node/Chromium renderer. |
| Frontend | React + TypeScript (strict) + Vite + Tailwind CSS + shadcn/ui + TanStack Query/Table + Recharts | Fast, polished spreadsheet-like budget grid, diff cards, and native-feeling desktop layout rendered inside Tauri's webview. Communicates with Rust only via typed `invoke` commands and Tauri Channels/events. |
| Core backend | **Rust** modules inside `src-tauri` (Tokio async runtime) | Single-process security boundary for ledger logic, SQLite transactions, Plaid HTTP, LLM HTTP/SSE streaming, and keychain access. |
| Database | **SQLite 3** (WAL mode, `foreign_keys = ON`, `busy_timeout`) via `sqlx` (runtime `sqlite`, compile-checked queries, `sqlx::migrate`) | Zero-setup local persistence, ACID transactions for ledger + sync cursor commits, easy single-file backup/export. |
| LLM client | Rust `reqwest` (rustls) + `serde` + `schemars` (Rust types -> JSON Schema) + `jsonschema` crate for validation; SSE parsing via `eventsource-stream` or line parser | Direct streaming HTTPS calls to OpenAI, Anthropic, and OpenAI-compatible servers from Rust. Keys stay out of JS. Provider-neutral `InferenceGateway` trait in Rust. |
| Secret storage | `keyring` crate (macOS Keychain, Windows Credential Manager, Linux Secret Service via D-Bus) | Hardware/OS-backed protection for LLM keys, Plaid `secret`, and Plaid `access_token`s. |
| HTTP for Plaid | `reqwest` (rustls-tls, no default OpenSSL dependency headaches) | Direct calls to `https://production.plaid.com` and `https://sandbox.plaid.com`. Plaid has no official Rust SDK — endpoints needed are few and well-documented (see `PLAID_DESKTOP.md`), modeled with `serde` structs. |
| Money math | `rust_decimal` (`Decimal`) in Rust; SQLite integer minor units (`i64` cents) for persisted amounts | Exact decimal parsing/conversion (especially Plaid string/float amounts converted at boundary to cents), zero IEEE-754 float drift in sums. |
| Background jobs | SQLite `jobs` table + in-process Tokio worker with priority lanes and per-model semaphores | Interactive chat never starves behind bulk categorization; resumable jobs survive app restarts. |
| Testing | `cargo test` + `proptest` (Rust property tests), `insta` (snapshot tests), Vitest (TS UI utils), Playwright (web UI component/E2E against mocked Tauri IPC), Tauri WebDriver (`tauri-driver`) for native smoke tests | Golden accounting tests and randomized invariant checks run fast in CI. |
| Packaging & updates | Tauri bundler (`.dmg`/`.app` per-arch, `.msi`/NSIS, AppImage/`.deb`) + Tauri Updater (using Tauri updater artifact signatures, independent of OS code signing) + GitHub Actions matrix builds | Real desktop install experience. v1 ships **unsigned** OS builds with clear first-launch bypass docs (right-click → Open on macOS, SmartScreen "Run anyway" on Windows); no Apple/Windows code-signing certs budgeted for v1. |

### Alternatives considered (and why not chosen)
- **Electron + TypeScript + `better-sqlite3`:** Keeps one language and allows Vercel AI SDK / official Plaid Node SDK. Rejected as default because Electron increases memory/install size and runs secrets/API calls in a Node context that is harder to isolate from the renderer; still a viable fallback if Rust velocity becomes a blocker. (Plaid has no official Rust SDK, but we only use ~8 REST endpoints via `reqwest`.)
- **Tauri + TypeScript domain logic in webview + Node sidecar:** Adds a second runtime process and IPC hop for no benefit. Rejected.
- **PostgreSQL + Fastify + Docker (previous plan):** Superseded by local-desktop decision.

---

## 3. Application architecture

```
┌────────────────────────────────────────────────────────────────────┐
│ OS Window — Tauri Webview (React + TypeScript)                      │
│ Budget Grid │ Accounts & Reconcile │ Import Wizard │ Plaid Link UI  │
│ AI Review Queue │ Chat + Native Charts/Tables │ Privacy & Keys UI  │
│ Only talks to Rust via typed IPC (`invoke`) & streaming Channels.   │
│ Never holds API keys, Plaid secret, or Plaid access_token.          │
└──────────────────────────────┬─────────────────────────────────────┘
                               │ Tauri IPC (serde-typed commands)
┌──────────────────────────────▼─────────────────────────────────────┐
│ Rust Core (single desktop process, Tokio runtime)                   │
│ ├─ commands/         Tauri command handlers (thin, permission-checked)│
│ ├─ ledger/           Accounts, txns, splits, transfers, reconcile   │
│ ├─ budget/           Envelope months, allocations, rollover, goals  │
│ ├─ rules/            Deterministic rules + merchant memory          │
│ ├─ importer/         CSV (+ OFX/QFX later) parser, dedupe, batches  │
│ ├─ plaid/            Hosted Link sessions, token exchange, update   │
│ │                    mode, /transactions/sync cursor engine, items  │
│ ├─ ai/               InferenceGateway, provider adapters, probes,   │
│ │                    prompt/context builder, PII redaction, Zod-    │
│ │                    equivalent JSON Schema validation, proposals   │
│ ├─ jobs/             SQLite-backed queue, priority lanes, scheduler │
│ ├─ secrets/          OS keychain wrapper (+ fallback encrypted file)│
│ └─ db/               sqlx pools, migrations, repositories, undo log │
└───────┬──────────────────────────┬─────────────────────────────────┘
        │ SQLite file (WAL)        │ HTTPS only, direct from device
┌───────▼───────────────┐  ┌───────▼──────────────────────────────────┐
│ App data dir SQLite   │  │ External endpoints (only when triggered) │
│ + OS Keychain secrets │  │ • api.openai.com / api.anthropic.com / …  │
│                       │  │ • Ollama / LM Studio on loopback or LAN  │
│                       │  │ • production.plaid.com / sandbox.plaid…  │
└───────────────────────┘  └──────────────────────────────────────────┘
```

### Tauri command & streaming conventions
- Narrow, explicit `#[tauri::command]` functions (e.g., `list_budget_month`, `create_transaction`, `preview_csv_import`, `apply_ai_proposal`, `plaid_start_link`, `plaid_poll_link_session`, `ai_chat_start`). No generic `execute_sql` or `http_fetch` exposed to JS — webview XSS therefore cannot exfiltrate secrets or call arbitrary URLs with credentials.
- Long-running streams (chat tokens, bulk job progress, Plaid sync progress) use Tauri's `tauri::ipc::Channel<T>` so React receives incremental events with cancellation support (`CancellationToken` stored per job ID).
- Strict Content Security Policy in `tauri.conf.json`: `default-src 'self'`, `script-src 'self'`, `connect-src 'self' ipc: http://ipc.localhost` (no remote script execution in the app webview). **This is also why we use Plaid Hosted Link in the system browser rather than loading Plaid's Link web SDK inside our webview** — Plaid's web SDK CSP guidance requires `'unsafe-inline'` script/style allowances and `cdn.plaid.com` iframe/script privileges.

---

## 4. Local data storage, schema & accounting model

### File locations & permissions
- SQLite DB: OS app-data dir resolved via Tauri path API (`~/Library/Application Support/com.byokbudget.app/budget.db`, `%APPDATA%\com.byokbudget.app\budget.db`, `~/.local/share/com.byokbudget.app/budget.db`).
- Set file/directory permissions to owner-only (`0700` dir / `0600` DB files) on Unix at creation.
- SQLite pragmas per connection: `journal_mode = WAL`, `foreign_keys = ON`, `synchronous = FULL` (or `NORMAL` for batch imports with documented trade-off; use `FULL` for financial ledger safety), `busy_timeout = 5000`. Enforce single writer via sqlx write pool size 1 (or transaction mutex) to avoid `SQLITE_BUSY` contention with background jobs.
- Schema migrations: embedded `sqlx::migrate!` run at startup with automatic pre-migration backup copy into `backups/pre-migration-<timestamp>.sqlite` (using SQLite online backup API or `VACUUM INTO`, never raw file copy of an open WAL DB).

### Money & currency conventions
- Persist amounts as **signed integer minor units** (`i64` cents for 2-decimal currencies) with `currency_code` on accounts/budgets (`USD` default, single home currency in v1).
- Internal sign convention (document and test in `docs/ACCOUNTING.md`): **positive = increases account's own balance, negative = decreases it**.
  - Checking deposit `+100.00`, checking debit `-50.00`.
  - Credit card (`type = credit`): represent credit card balance as liability (owe money -> negative available-to-spend / positive debt? **Lock one representation in `ACCOUNTING.md` before M1**: recommended convention is asset-positive accounting where credit-card debt is negative equity/liability balance; purchase on credit card increases liability debt and consumes envelope Available; payment is a linked transfer from checking to credit card). Write explicit golden scenarios for purchases, returns, and payments.
- **Plaid sign boundary:** Plaid returns `amount > 0` for money leaving an account and `amount < 0` for money entering. Conversion at Plaid adapter boundary is `amount_minor = -(plaid_amount_decimal * 100)` rounded half-up to exact cent. Unit tests must cover Plaid `10.00` -> internal `-1000` cents on checking, and credit-card purchase sign mapping.

### Core tables (SQLite)
- `budgets` (`id` TEXT PK, `name`, `currency_code`, `created_at`, `settings_json`)
- `accounts` (`id` TEXT PK, `budget_id`, `type` [`checking`,`savings`,`cash`,`credit_card`,`loan`,`other_asset`], `name`, `mask` nullable, `currency_code`, `starting_balance_minor` INTEGER, `starting_balance_date` TEXT, `is_closed` INTEGER, `include_in_budget` INTEGER, `plaid_account_id` TEXT UNIQUE nullable, `plaid_item_id` TEXT nullable, `plaid_balance_current_minor` nullable, `plaid_balance_updated_at` nullable)
- `payees` (`id` TEXT PK, `budget_id`, `display_name`, `normalized_name`, `default_category_id` nullable, UNIQUE(budget_id, normalized_name))
- `category_groups` (`id` TEXT PK, `budget_id`, `name`, `sort_order`, `is_archived`)
- `categories` (`id` TEXT PK, `budget_id`, `group_id`, `name`, `is_income` INTEGER, `is_credit_card_payment` INTEGER, `sort_order`, `is_archived`)
- `transactions` (
  `id` TEXT PK, `budget_id`, `account_id`, `posted_date` TEXT, `amount_minor` INTEGER, `payee_id` nullable,
  `raw_payee` TEXT, `normalized_payee` TEXT, `memo` TEXT, `is_cleared` INTEGER, `is_reconciled` INTEGER, `pending` INTEGER,
  `source` [`manual`,`csv`,`plaid`], `external_id` TEXT nullable (`plaid.transaction_id`), `pending_transaction_id` TEXT nullable,
  `import_hash` TEXT nullable, `transfer_pair_id` TEXT nullable, `category_id` TEXT nullable,
  `plaid_pfc_primary` TEXT nullable, `plaid_pfc_detailed` TEXT nullable,
  `user_edited_fields_json` TEXT NOT NULL DEFAULT `'[]'` — tracks which fields user manually set so Plaid `modified` updates and AI never clobber user edits,
  `source_deleted_at` TEXT nullable — tombstone for Plaid `removed` items (see `PLAID_DESKTOP.md`),
  `review_status` [`ok`,`needs_review`,`ai_suggested`], `created_at`, `updated_at`
  )
  - Unique partial index: `UNIQUE(account_id, external_id) WHERE external_id IS NOT NULL`; index on `(account_id, posted_date)` and `(import_hash)` for CSV dedupe.
- `transaction_splits` (`id` TEXT PK, `transaction_id`, `category_id` nullable, `amount_minor` INTEGER, `memo` TEXT) — `CHECK` enforced in Rust transaction: non-transfer non-split txn has one `category_id`; when splits exist, `sum(splits.amount_minor) = transactions.amount_minor` and `transactions.category_id IS NULL`.
- `budget_months` (`id` TEXT PK, `budget_id`, `month` TEXT `YYYY-MM-01`, `income_held_minor` INTEGER DEFAULT 0, `notes` TEXT, UNIQUE(budget_id, month))
- `budget_allocations` (`budget_month_id`, `category_id`, `budgeted_minor` INTEGER DEFAULT 0, PK(budget_month_id, category_id))
- `rules` (`id` TEXT PK, `budget_id`, `priority` INTEGER, `conditions_json` TEXT, `actions_json` TEXT, `enabled` INTEGER, `source` [`user`,`ai_suggested`], `hit_count` INTEGER)
- `import_batches` (`id` TEXT PK, `budget_id`, `source_type` [`csv`,`plaid`], `label` TEXT, `row_count` INTEGER, `imported_count` INTEGER, `skipped_duplicate_count` INTEGER, `status` TEXT, `rollback_json` TEXT, `created_at` TEXT)

### Envelope accounting invariants
Computed on demand in a pure Rust `budget` module from ledger rows inside the current SQLite transaction (the unused `budget_month_category_cache` / `budget_month_summary_cache` tables were removed in migration 0007):
1. Category `Available(M)` = prior month carryover + this month `budgeted` + this month activity (signed per envelope convention) + explicit transfers in/out, adjusted by the configured overspending policy.
2. `To Budget / Ready to Assign(M)` = cash income available to budget (including unallocated prior-month carryover and minus holds) − sum of positive allocations. `ACCOUNTING.md` (written in M0) defines exact equations for overspending subtraction next month vs. negative rollover, refunds, and "hold for next month".
3. Transfers between on-budget accounts never count as income or expense (with the documented exception of how credit-card payment categories interact with liability accounts — modeled explicitly and golden-tested).
4. Every undoable operation writes an inverse patch into `change_batches` (`id`, `description`, `source` [`user`,`rule`,`ai_proposal`,`plaid_sync`], `inverse_json` TEXT, `applied_at`, `undone_at`).

---

## 5. Plaid integration architecture (summary — full spec in `PLAID_DESKTOP.md`)

- **Bank provider: Plaid only in v1** (replaces SimpleFIN from earlier draft). Uses `Transactions` product (`products: ["transactions"]`), `country_codes: ["US", "CA"]`, `transactions: { days_requested: 365 }` (configurable 30–730; 180+ if recurring features rely on it).
- **Credential model (v1): Bring-Your-Own Plaid credentials.** User enters their own Plaid `client_id` and `secret` (and selects `sandbox` or `production`) in Settings -> Connections. Stored in OS keychain. Never compiled into the binary. UI links to Plaid Dashboard signup and explains Plaid's plans:
  - **Trial:** free Production access up to 10 Items for new US/CA Plaid teams (created on/after April 15, 2026); Plaid OAuth guide notes Compliance Center requirements are waived on Trial until upgrading (institution-specific rules still apply — verify in M5 spike).
  - **Pay-as-you-go:** no minimum spend/commitment; usage billed by Plaid per active Item/product per month. Plaid `secret` belongs to the user's Plaid team.
  - *Why BYO Plaid credentials?* A local desktop binary cannot safely embed a shared Plaid `secret` (anyone could extract it and access linked bank data). Avoiding a project-hosted Plaid token broker preserves our zero-middleman privacy model. A future optional self-hosted/hosted token broker can be added behind a trait without changing the ledger engine.
- **Link flow: Hosted Link in the OS default browser, polled via `/link/token/get`** — solves Plaid's Production HTTPS-only `redirect_uri` requirement (HTTP localhost allowed only in Sandbox; custom URI schemes unsupported) and avoids webview OAuth reinitialization and CSP problems. Full sequence in `PLAID_DESKTOP.md`.
- **Sync flow: cursor-based `/transactions/sync` polling** on app launch, manual "Sync now", foreground resume, and a conservative timer (default every 60 min while running; Plaid itself updates institution data ~1–4x/day). Optional `/transactions/refresh` only on explicit "Force refresh at bank" button with cost warning. No webhooks required.
- **Update mode** via Hosted Link for `ITEM_LOGIN_REQUIRED`, expired OAuth consent (`consent_expiration_time` tracked locally from `/item/get` with 14-day advance banner), and account re-selection. Plaid Update Mode docs support `access_token` in `/link/token/create`.

---

## 6. BYOK inference layer design (in Rust)

### 6.1 `InferenceGateway` trait & provider adapters
Rust trait (async, object-safe or enum-dispatched for simplicity):
- `probe(&self, provider_config) -> ProbeResult { reachable, models_found, supports_structured_output, supports_tools, supports_vision, latency_ms, detail }`
- `generate_structured<T: DeserializeOwned + JsonSchema>(&self, task, system_prompt, untrusted_payload, model_opts) -> Result<ValidatedOutput<T>, AiError>` — generates JSON Schema via `schemars::schema_for!(T)`, sends via provider's structured-output mechanism, validates response against schema **and** semantic allowlists in Rust.
- `stream_chat(&self, messages, tools, model_opts, channel: tauri::ipc::Channel<ChatEvent>, cancel: CancellationToken) -> Result<ChatUsage, AiError>`

Provider implementations (`reqwest`):
1. **OpenAI** (`https://api.openai.com/v1`): Chat Completions or Responses API with `response_format: { type: "json_schema", strict: true }` for structured tasks; tool calling for chat. (Keep endpoints abstracted so newer OpenAI model endpoints can be configured.)
2. **Anthropic** (`https://api.anthropic.com/v1/messages`): Messages API with a forced tool (`tool_choice`) whose `input_schema` is our JSON schema — reliable structured JSON pattern across Claude models; native tool use for chat; SSE streaming (`content_block_delta`, `message_delta` usage).
3. **Google Gemini** (v1.1 if not in initial batch — OpenAI-compatible endpoint works as interim): Generative Language API `responseSchema` / OpenAI-compatible endpoint.
4. **Custom OpenAI-compatible endpoint** (Ollama `http://127.0.0.1:11434/v1`, LM Studio `http://127.0.0.1:1234/v1`, llama.cpp, vLLM, OpenRouter, LiteLLM):
   - Base URL user-configurable; model name free-text or pulled from `GET /models` when supported.
   - Structured output fallback ladder: `response_format: json_schema` -> `response_format: { type: "json_object" }` + schema-in-prompt -> extract first balanced JSON object from text -> **single** repair retry with validation errors fed back -> fail cleanly and disable auto-run for that model/task with actionable guidance.
   - Context window configured by user (e.g., 8192 / 32768) since local servers rarely report it consistently.

### 6.2 Task routing & concurrency
- Separate model assignments per task: `categorize`, `merchant_clean`, `budget_plan`, `chat`, `csv_map` (stored in `ai_routing` table; default all to one configured model for simple onboarding, advanced users can split).
- SQLite-backed job lanes: `interactive` (chat, budget plan button click) checked first; `background` (bulk categorization, merchant cleanup) lower priority. Per-provider/model semaphore defaults to `1` for loopback/local endpoints (single-slot llama.cpp/Ollama won't be overwhelmed) and `3` for cloud APIs (user-configurable).
- Background jobs are cooperative: before picking up each batch, check whether an interactive job is queued; skip/idle briefly if so.
- App shutdown / laptop sleep: jobs checkpoint after each committed batch. Never hold a SQLite transaction open across an LLM network request — read batch IDs/rows, drop transaction, await LLM, then open short write transaction to apply validated results with optimistic `updated_at` check (skip rows user already recategorized meanwhile).

### 6.3 Context budgeting, privacy scoping & redaction
- Dynamic batch sizing: `max_items_per_call` default 25, capped by estimated input tokens `(context_window - reserved_output_tokens - system_prompt_tokens) / est_tokens_per_item`; use a fast tokenizer approximation or char/4 estimate conservatively. If response hits `max_tokens`/length limit or schema fails from truncation, halve batch and retry once.
- Per-provider `ai_privacy_scopes`:
  - Allowed account IDs / category groups (default: exclude closed accounts; user can deselect specific accounts per AI provider).
  - Toggles: send real merchant names (needed for good categorization; off -> send merchant tokens like `MERCHANT_017`), include memos (default off for chat, on/off choice for categorization), include exact amounts (default on for budget planning, aggregate rounding option for general chat).
  - Local-only mode toggle: refuses to send to any non-loopback/private-network endpoint.
- Redaction in Rust before serialization to HTTP body: strip 9+ digit sequences, emails, phone numbers from text fields; map account names to `Account A`, `Account B` aliases in prompts unless user opts out.
- **Data Egress Preview UI:** renders the exact JSON payload the next categorization batch or chat turn would send (secrets never present) so users can verify scopes.

### 6.4 Structured output & action safety (Rust `serde` + `jsonschema`)
Categorization schema (deny unknown fields):
- Request items have stable UUIDs. Model returns `{ items: [{ transaction_id, category_id, confidence (0..1), cleaned_payee? }] }`.
- Semantic validation in Rust: `transaction_id` must be in the request batch; `category_id` must belong to the budget's active categories and not be an income category for an expense (unless split/transfer context justifies — enforce direction check). Unknown IDs dropped and counted as invalid output, never guessed.
- Confidence policy: by default all AI results land in `ai_suggested` review queue; user can opt into auto-apply above threshold (e.g., `>= 0.90`) with a 7-day "Recently AI-categorized" undo view.

Action proposals & chat tools:
- Chat tools (executed in Rust, read-only SQL): `get_budget_summary(month)`, `get_category_spending(from, to, category_ids?)`, `search_transactions(filter, limit<=100)`, `get_upcoming_bills()`, `simulate_budget_change(changes)`. Results returned both as JSON to the model (for explanation) and directly to the UI as typed result cards (numbers never pass through model arithmetic to reach the screen).
- Mutation requests (`propose_recategorization`, `propose_budget_allocation`, `propose_rule`, `rebalance_month`) only insert an `ai_proposals` row (`pending`, `base_revision`, `preview_diff_json`, `expires_at`). The UI renders a diff card with **Apply** / **Reject**. Apply runs Rust validation against current DB revision and commits atomically with `change_batches` inverse patch for Undo. Model can never self-approve.

### 6.5 Cost & reliability controls
- `ai_usage_events` table records `(provider_id, model, task, prompt_tokens, completion_tokens, estimated_cost_micros, item_count, duration_ms, status, created_at)` — **no prompt/response bodies stored by default** (opt-in local debug mode with warning).
- Default monthly cloud estimated-cost budget cap (e.g., $5, user-editable; loopback endpoints exempt from dollar cap). Price table editable per 1M input/output tokens in settings since model prices change.
- SSRF protections for custom LLM base URLs: HTTPS required for public hosts; plain HTTP allowed only for loopback or explicitly confirmed private/LAN addresses; always block link-local/cloud metadata IPs (`169.254.0.0/16`, `fe80::/10`, `100.100.100.200`) with DNS resolution check; never send a provider's API key to a different base URL than the one it was saved with.

---

## 7. Security, privacy & desktop threat model

**Threat model we protect against:**
- Casual inspection of DB file / logs / app config files for API keys or bank tokens -> secrets live in OS keychain, not SQLite or config JSON.
- XSS or malicious content in transaction memos rendering in webview -> React auto-escaping (no `dangerouslySetInnerHTML` with unsanitized HTML), strict CSP with no remote scripts and no `unsafe-inline` scripts, narrow IPC command surface with argument validation, no generic HTTP/SQL bridge.
- Prompt injection via bank transaction descriptions/memos -> untrusted-data delimiters in prompts, zero tools on background categorization calls, read-only tools in chat, human confirmation on all proposals.
- Accidental cloud AI data leakage -> AI off by default, per-feature toggles, per-provider scopes, local-only mode, redaction, egress preview.

**Limitations stated honestly in docs:**
- Malware running as the same OS user can potentially call the unlocked OS keychain or read process memory. v1 relies on OS user account isolation and OS full-disk encryption (FileVault / BitLocker / LUKS). Optional app-lock passphrase / SQLCipher DB encryption can be evaluated post-v1.
- Linux systems without a running Secret Service (e.g., minimal window-manager setups): `keyring` cannot connect -> show clear setup guidance and offer an explicit fallback **passphrase-protected encrypted secrets store** (Argon2id key derivation + AES-256-GCM file in app config dir). Never silently write secrets in plaintext.

**Data ownership & backups:**
- Export full data to JSON/CSV any time without network.
- Encrypted backup file: SQLite online backup snapshot + metadata (excluding or re-wrapping secrets; Plaid `access_token`s are re-linkable after moving machines — never silently write plaintext secrets into an unencrypted backup). Encrypt backup archive with user passphrase (Argon2id + AES-256-GCM or `age` format).
- Plaid disconnect flow: call `/item/remove` (best-effort if network/token still valid), delete `access_token` from keychain, and give user clear choice to keep imported transaction history or delete Plaid-sourced data (see revocation notes in `PLAID_DESKTOP.md`).

---

## 8. Phased delivery roadmap (v1 includes Plaid)

Estimates assume 1 experienced engineer comfortable with Rust + React. Sequencing and exit criteria are gates, not calendar promises.

### M0 — Desktop scaffold, keychain & ADRs
- Project identifiers locked in: bundle ID `com.byokbudget.app`, MIT license (root `LICENSE` + `license = "MIT"` in Cargo manifests and `"license": "MIT"` in `package.json`), unsigned OS builds. Write `docs/ACCOUNTING.md` money/liability sign convention in this milestone.
- Scaffold pnpm + Vite + React + TS strict frontend and Tauri 2 Rust shell; `cargo clippy` / `cargo test` / `vitest` / GitHub Actions matrix builds (macOS, Windows, Linux) with artifact uploads on tags.
- SQLite (`sqlx`) migrations runner + pre-migration backup, app-data directory permissions, OS keychain wrapper (`set_secret`, `get_secret`, `delete_secret` keyed by namespace) with unit tests using mock keyring store.
- Strict Tauri CSP and minimal `capabilities/` permissions (no shell open arbitrary commands; allowlist opener only for `https://` URLs via Rust `open` crate/Tauri opener API).
- Write `docs/ACCOUNTING.md` (envelope equations, credit cards, overspending, transfers, refunds).
- **Exit criteria:** `pnpm tauri dev` runs on macOS/Windows/Linux dev environments; packaged unsigned test bundles build in CI; secret write/read/delete works via OS keychain; CI green.

### M1 — Deterministic ledger & envelope budget
- Rust domain modules + SQLite repositories for accounts, category groups/categories, payees, transactions, splits, linked transfers, reconciliation (`is_cleared`, `is_reconciled`, statement balance check), and `change_batches` Undo.
- Budget month engine with rollover, overspend policies, hold for next month, move money between envelopes, copy last month, quick-fill templates, cached month summaries.
- React UI: month switcher, keyboard-navigable budget grid (arrow keys, Enter to edit, Esc cancel, inline move-money popover), accounts sidebar, transaction ledger with split editor, reconciliation modal.
- **Exit criteria:** golden 12-month scenarios (paychecks, credit card purchases/payments/refunds, overspending, transfers between banks, duplicate cash accounts) reconcile to the cent; `proptest` invariants pass 10,000+ random sequences; Undo restores exact prior state.

### M2 — CSV import, rules & exports
- Native file picker -> Rust CSV parser (`csv` crate): encoding/BOM handling, delimiter sniff, column mapping presets per bank, date formats, single amount vs. debit/credit columns, sign convention detection, dry-run preview table, fuzzy + hash duplicate detection, atomic batch commit, full batch rollback via `change_batches`.
- Deterministic rules engine (conditions on payee/raw description/amount/account -> category/payee/tags), dry-run apply to existing transactions, one-click "save merchant mapping as rule".
- Full JSON + CSV export, encrypted backup export/import, one-click synthetic demo budget (clearly labeled and removable without touching real budgets).
- **Exit criteria:** 10+ messy bank CSV fixtures import deterministically; re-import duplicates = 0 new rows; batch rollback and Undo both restore exact balances.

### M3 — BYOK core & smart categorization
- `InferenceGateway` in Rust: OpenAI, Anthropic, and Custom OpenAI-compatible adapters; OS keychain key storage; SSRF guard; capability prober (`probe` in Settings UI showing structured-output and tool support + latency); per-task model routing; context-window sizing and batch halving; circuit breaker.
- Privacy scopes per provider, redaction functions, Data Egress Preview modal, local-only mode toggle, AI master switch (default off).
- Job queue with interactive/background lanes and local-model concurrency semaphores.
- AI categorization + merchant cleanup into review queue with confidence, batch accept/edit, accept -> optional rule creation, auto-apply opt-in above threshold with undo list.
- Usage/cost log + monthly cost cap + editable price table.
- **Exit criteria:** works end-to-end against a local mock OpenAI server in `cargo test` and manually against Ollama + at least one cloud provider; malformed JSON / hallucinated category IDs produce zero DB writes; cost cap stops background calls with clear banner; secrets never appear in webview IPC logs.

### M4 — AI budget builder & conversational assistant
- AI budget builder: deterministic trailing 3–6 month aggregates (median/mean, fixed vs. variable hints, income volatility, current cash available) -> LLM draft + rationale -> deterministic zero-sum reconciliation pass -> editable diff table -> Apply (`ai_proposals` + `change_batches`) -> Undo.
- Chat assistant with streaming via Tauri `Channel`, read-only tools, max 8 tool-call loop cap, native UI cards (tables, bar/line charts, budget summaries) and clickable transaction drill-downs, `simulate_budget_change`, and proposal cards for recategorization/rule/allocation changes requiring click-to-apply.
- **Exit criteria:** proposals always satisfy exact cent availability math; UI numeric cards render tool results directly; prompt-injection eval cases in memos cannot trigger unauthorized mutations; interactive chat does not stall behind a 1,000-item background categorization job.

### M5 — Plaid bank sync, recurring items & savings goals
- Implement `PLAID_DESKTOP.md`:
  - Plaid credentials setup UI (sandbox/production toggle, keychain storage, connection test `/institutions/get` or sandbox public token check).
  - Hosted Link connect flow (browser open + `/link/token/get` polling + `public_token` exchange + keychain `access_token` storage + account linking UI with on-budget/off-budget toggles and duplicate-account detection).
  - `/transactions/sync` cursor engine (atomic cursor+data commits, pagination restart on `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`, sign conversion, pending->posted matching via `pending_transaction_id`, `modified` preserving `user_edited_fields_json`, `removed` tombstones with review UI, Plaid PFCv2 -> user category mapping table).
  - Plaid Link Update Mode for `ITEM_LOGIN_REQUIRED` and consent expiry; `consent_expiration_time` polling via `/item/get` + 14-day warning banner; `/item/remove` disconnect flow; duplicate-Item detection.
  - Plaid Sandbox end-to-end automated test script (using `/sandbox/public_token/create` and `/sandbox/item/reset_login` / fire-webhook equivalents or status polling without webhooks).
- Deterministic recurring bill/subscription detector on local transactions + optional Plaid `/transactions/recurring/get` enrichment (check pay-as-you-go availability/pricing before enabling by default); savings goals linked to envelope categories.
- **Exit criteria:** full connect -> sync -> categorize -> AI budget -> disconnect flow passes in Plaid Sandbox; simulated `ITEM_LOGIN_REQUIRED` triggers working Hosted Link update mode without duplicating transactions; removed/modified edge cases covered by integration tests; `access_token` and Plaid `secret` absent from SQLite and logs.

### M6 — Desktop hardening, packaging & v1.0 release
- Onboarding wizard: create budget & home currency -> choose demo or real data -> optional CSV import -> optional Plaid setup (with candid privacy/billing explainer) -> optional BYOK setup with local-Ollama quickstart guide (how to run `ollama pull` + connect loopback URL).
- Cross-platform polish: keyboard shortcuts (`Ctrl/Cmd+K` command palette, `Ctrl/Cmd+N` new transaction), native menus, window state persistence, system tray minimize-to-background option for periodic sync (opt-in), OS notifications for sync errors or consent expiry (permission-gated).
- Unsigned release pipeline via GitHub Actions + Tauri bundler producing `.dmg`/`.app` (macOS arm64 + x86_64), `.msi`/NSIS (Windows), and AppImage/`.deb` (Linux). Configure Tauri's own updater signing keypair as a GitHub Actions secret (`TAURI_SIGNING_PRIVATE_KEY`) so Tauri Updater can verify update integrity even though OS code signing is skipped. Publish first-launch instructions in release notes and README. Test update + rollback path on all three OSes.
- Security pass: SSRF unit/integration tests (DNS rebinding/link-local cases), CSP review, keychain fallback tests, prompt-injection red-team run, dependency audit (`cargo audit`, `pnpm audit`).
- User docs: install guide per OS, Plaid account/pricing setup walkthrough with screenshots, BYOK provider setup & model recommendations, privacy & data-egress doc, backup/restore guide, troubleshooting matrix.
- **Exit criteria:** clean install on macOS, Windows, and Linux from release artifacts; new user with CSV can budget in <5 min and with Plaid in <15 min; restore-from-backup drill passes; v1.0.0 tagged.

### Post-1.0 backlog
- OFX/QFX/QIF file import, Google Gemini native adapter, PDF/receipt import with reconciliation checks, household multi-user profiles (separate encrypted local profiles or local network sharing — not naive concurrent file sharing), scoped local MCP server for external AI tools, optional developer-hosted Plaid token broker for non-technical users, mobile companion app.

---

## 9. Risk register & mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Plaid OAuth / Production compliance friction for individual BYO-Plaid users | Some users can't connect OAuth banks (Chase, BofA, etc.) right away | Validate Trial plan OAuth flow and Compliance Center requirements early (start M5 Plaid spike during M1, don't leave discovery to end). Document Trial (10 free Items, compliance requirements deferred per docs) vs. Pay-as-you-go setup clearly. CSV import remains full-featured fallback. |
| Plaid Hosted Link polling without webhooks misses edge cases or delayed sessions | User finishes Link in browser, app doesn't notice promptly | Poll `/link/token/get` every 2–3s with backoff while app runs + immediate poll on window focus/deep-link (`byokbudget://` via `tauri-plugin-deep-link`). Session results available 6 hours after completion, giving large recovery margin even if app is closed mid-link. |
| Duplicate Items/accounts from re-linking (Plaid creates new `item_id` and potentially new `account_id` on re-link) | Duplicate transactions and balances | Never encourage disconnect+reconnect for `ITEM_LOGIN_REQUIRED` — use Update Mode on existing `access_token`. On fresh link, match by institution + mask + type/subtype + balance and prompt user to merge/map rather than blindly creating new accounts. |
| Cursor sync bugs (lost cursor, partial pagination, modified/removed semantics) | Missing, duplicated, or wrongly deleted transactions | Persist batch updates + cursor in one SQLite transaction only after all pages fetched; restart from initial cursor on `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`; tombstone `removed` rather than hard-delete user-affected rows; extensive recorded-fixture tests. |
| Plaid `access_token` or Plaid `secret` leakage | Unauthorized read access to user's bank data | Secrets only in OS keychain and Rust memory; never in JS IPC payloads, SQLite columns, backups, or logs; Tauri capability allowlists locked down; strong CSP. |
| Rust velocity / skill bottleneck (team mostly TS) | Slower delivery vs. pure TS stack | Keep Rust modules layered with thin Tauri commands; early M0 spike to confirm team velocity; Electron + Node fallback documented in §2 if needed. |
| Local/small models fail JSON schema or tool calling | Ollama users get broken categorization/chat | Probe capabilities at setup; fallback ladder (native schema -> JSON object -> JSON extraction -> single repair retry); concurrency semaphore = 1 for local endpoints; documented model recommendations; graceful non-AI fallback. |
| LLM cost overrun on user's API key | Surprise bills | Default $5/month cap, rules-first + merchant memory caching, small batches, usage dashboard with estimated cost. |
| macOS/Windows unsigned app warnings | Gatekeeper / SmartScreen warnings on first launch | Accepted trade-off for v1. Provide exact per-OS first-launch steps (macOS: right-click app → Open, or System Settings → Privacy & Security → Open Anyway; Windows: More info → Run anyway; Linux: `chmod +x` AppImage / trust `.deb` signature hash from GitHub release page). Publish SHA-256 checksums on every release. |
| SQLite concurrent writes from UI + background AI/Plaid jobs | `database is locked` errors | Single-writer connection/mutex, `busy_timeout`, short transactions never spanning network calls, optimistic concurrency checks. |

---

## 10. Locked decisions (ready for Milestone 0)

All pre-implementation decisions are confirmed:

| Decision | Choice |
|---|---|
| **Form factor** | Local desktop app for v1 using **Tauri 2** (Rust core + React/TypeScript webview, SQLite via `sqlx`). |
| **Bank connection provider** | **Plaid** (`Transactions` product, Hosted Link in system browser + `/transactions/sync` polling, BYO Plaid credentials in OS keychain). |
| **AI inference model** | **BYOK** LLM inference called directly from the Rust core to user-configured providers (OpenAI, Anthropic, custom OpenAI-compatible/Ollama); AI off by default; user data scopes & PII redaction. |
| **Secrets storage** | OS keychain for LLM keys, Plaid `secret`, and Plaid `access_token`s (passphrase-encrypted AES-256-GCM fallback on Linux without Secret Service). |
| **Bundle identifier** | `com.byokbudget.app` (also used for keychain service namespace and `byokbudget://` deep-link registration). |
| **License** | **MIT** (see root `LICENSE`; set `"license": "MIT"` in `package.json` and `license = "MIT"` in Cargo manifests at M0). |
| **Code signing** | **Unsigned OS builds** for v1 (no Apple Developer or Windows Authenticode certs required). Tauri Updater still enabled using Tauri's own updater keypair for cryptographic update verification, with SHA-256 release checksums published. |
| **Plaid plan default in onboarding docs** | Optimize walkthrough for Plaid **Trial** (free up to 10 Production Items for eligible new US/CA teams) with **Pay-as-you-go** as upgrade path. |
| **Platform CI** | macOS (arm64 + x86_64), Windows, and Linux build in CI from M0; macOS and Windows treated as lead UX platforms. |
| **Language split** | Rust for ledger/budget/plaid/ai/secrets/db domain logic in Tauri process; TypeScript/React only for UI and IPC client types (Electron + TS fallback retained only as contingency if Rust velocity proves unworkable in M1). |
