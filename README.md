# byok-budget

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Local-first desktop envelope budgeting with an always-on AI budget manager, Plaid bank sync, and Bring-Your-Own-Key (BYOK) AI.**

Version **1.0.0** · Bundle ID `com.byokbudget.app` · MIT license

byok-budget runs on **macOS (Apple Silicon & Intel), Windows, and Linux** as a native Tauri 2 desktop app backed by a local SQLite database. Your ledger, envelope math, CSV import, and rules all live on your machine in SQLite. **AI is a required, core part of the app** — you connect an API key, a subscription OAuth token, or a local model (Ollama / LM Studio) once at activation, and an AI budget manager lives alongside your transaction feed. AI calls never pass through a byok-budget middleman server. Plaid bank sync remains optional.

- **[Download the latest stable release](https://github.com/colorlesspilgrimage/byok-budget/releases/latest)** (all releases and prereleases on the [Releases page](https://github.com/colorlesspilgrimage/byok-budget/releases))
- **[User Guide](docs/USER_GUIDE.md)** — installation, unsigned first-launch steps, budgeting equations, Plaid & AI setup, backups, troubleshooting
- **[Release & Signing Guide](docs/RELEASE.md)** — maintainer guide for updater keys and CI releases

## Features

- **Local-first envelope budgeting (deterministic, integer cents in Rust/SQLite):**
  - Ready to Assign (To Budget), Available, Budgeted, Activity, Move Money, Hold for next month, and copy/templates across monthly budget views.
  - Credit-card payment envelopes with automatic funding from card spending and exact payment-transfer tracking, pre-existing card debt handling, and refunds.
  - Two overspending policies (`subtract-from-next-month-to-budget` default, or `rollover-negative`) applied prospectively at month rollover.
  - Linked on-budget/off-budget transfers, transaction splits with exact sum invariants, statement reconciliation with reconciled-row locks, and full `change_batches` Undo.
- **CSV import, rules & exports:**
  - Four-step Import wizard with bank presets (Chase checking/credit card, Amex, Bank of America, Capital One, Wells Fargo, Discover, YNAB/SimpleFIN, Generic), debit/credit columns, credit-card sign orientation, exact-hash and possible (±3-day fuzzy) duplicate detection, and undoable batch rollback.
  - Prioritized deterministic rules with dry-run preview before applying, merchant memory, and explicit Plaid PFC → category mappings.
- **Plaid bank sync without a middleman server:**
  - **BYO Plaid `client_id` / `secret`** stored in the OS keychain (or encrypted Linux fallback vault), calling Plaid directly from Rust.
  - **Plaid Hosted Link in your system browser** (`/link/token/get` polling — no embedded Link SDK CSP relaxation, no public webhook server or tunnel).
  - Atomic cursor-based `/transactions/sync` pagination, pending-to-posted merging, protection of user-edited fields, and `removed` tombstone review with Undo.
  - **Update Mode** for `ITEM_LOGIN_REQUIRED` (`needs_reauth`) and **14-day OAuth consent expiry** banners to avoid duplicate Items and institution Item-limit invalidation; safe Disconnect options (`keep_history` vs. undoable `delete_imported_history`).
- **SimpleFIN bank sync without a developer account:** connect your own [SimpleFIN Bridge](https://beta-bridge.simplefin.org/) subscription with a setup token — no Plaid `client_id`/`secret` needed. The setup token is claimed in Rust, the Access URL lives only in the OS keychain, and the daily-by-default sync supports account mapping (`link_existing` / `create_new` / `ignore`), opt-in pending transactions, re-auth via a fresh token, and safe disconnect (`keep_history` vs. undoable `delete_imported_history`). See [docs/SIMPLEFIN.md](docs/SIMPLEFIN.md).
- **AI is core and always on — API key or subscription required:**
  - A non-dismissible **AI Activation Gate** verifies an API key, a subscription OAuth token (`authMode: oauth`, sent as `Authorization: Bearer` with Anthropic OAuth headers, plus inference fallback when subscription tokens cannot list `/models`), or a local Ollama/LM Studio endpoint (local placeholder credential auto-supplied) before the workspace opens.
  - **In-app browser subscription sign-in:** connect a Claude Pro/Max or ChatGPT Plus/Pro subscription directly through a secure, isolated sign-in window inside the app (OAuth Authorization Code + PKCE S256). Loopback redirects are intercepted before any local network request is made, `state` is verified, and the code exchange runs in Rust — tokens go straight into the OS secret store without ever entering webview JavaScript. Available in the Activation Gate, AI Settings, and Onboarding step 4.
  - One-click **subscription import** from local Claude Code (macOS Keychain `Claude Code-credentials` or `~/.claude/.credentials.json`) and Codex CLI (`~/.codex/auth.json`, honoring `CLAUDE_CONFIG_DIR` and `CODEX_HOME`) logins: tokens move straight into the OS secret store in Rust without ever being exposed to the webview.
  - **ChatGPT/Codex subscription inference:** OpenAI OAuth providers automatically target `https://chatgpt.com/backend-api/codex` and use a native Codex Responses adapter (`POST .../codex/responses` with SSE streaming, `store: false`, `ChatGPT-Account-ID`, `originator: codex_cli_rs`, and current Codex `version` headers, plus native `json_schema` structured output with a function-tool fallback and full tool-loop support). Default Codex model is `gpt-6-luna` (models are listed live from `/codex/models` where available). Claude subscriptions use the Anthropic Messages endpoint with OAuth headers and Claude Code's required system identity prefix.
  - **Subscription OAuth auto-refresh:** imported subscriptions (or tokens linked via CLI import) store their refresh token only in the OS secret store and rotate access tokens automatically — before expiry (5-minute skew), during readiness checks, and on a background timer — using the official public client token endpoints (`platform.claude.com/v1/oauth/token` for Claude Code, `auth.openai.com/oauth/token` for Codex CLI). Rotated refresh tokens are persisted immediately, and byok-budget never writes to the official CLIs' credential files. Automatic refreshes atomically update the activation credential fingerprint so you stay unlocked, while external key edits still lock the workspace. Terminal failures (`invalid_grant`, revoked/expired/reused refresh token) mark the session dead and lock the workspace until you re-import or paste a fresh token; transient network/429/5xx errors never lock you out or discard a still-valid token. Manually saving a key or clearing it unlinks auto-refresh.. Note: ChatGPT/Codex OAuth access tokens are accepted only on OpenAI's Codex Responses backend (`chatgpt.com/backend-api/codex/responses`), which byok-budget routes to automatically for OpenAI OAuth providers.
  - **Subscription Terms of Service disclaimer:** every subscription import and OAuth token connection surface (Activation Gate, AI Settings cards, Onboarding step 4) displays a clear disclaimer that you are responsible for understanding and complying with your subscription's Terms of Service, that byok-budget is not affiliated with Anthropic or OpenAI, and that byok-budget is **not responsible for any negative effects** (including account restrictions or suspension). An explicit acknowledgment checkbox is required before browser sign-in, importing a CLI login, or activating a subscription. Anthropic restricts Claude Pro/Max OAuth tokens to official Claude surfaces under its terms — using them in third-party apps may carry enforcement risk, which the disclaimer highlights.
  - Activation runs a live inference probe and checks structured-output support, stores a SHA-256 credential fingerprint locally (so transient network outages do **not** lock you out of your local budget), and locks the workspace only if the credential is removed, replaced, or the secret vault is locked. SQLite triggers and settings validation prevent AI or categorization from being switched off (`ai_disabled` no longer exists).
  - **OpenAI, Anthropic, Ollama, LM Studio, OpenRouter**, or any custom **OpenAI-compatible** endpoint; keys stored in the OS keychain, SSRF guard, capability Probe, and per-task model routing (activated provider/model fills all routing tasks by default, editable afterwards).
  - Local-only mode, per-provider privacy scopes (exclude accounts, `include_real_merchants` off by default with `MERCHANT_…` pseudonymization, memo & amount-rounding toggles), Rust redaction of emails/phones/9+ digit sequences and `Account A` aliases, and a **Data Egress Preview** modal.
  - Default **$5/month** cloud cost cap (`monthlyCostCapMicros`, loopback local models exempt) with an editable token price table and usage log.
- **Single-page AI-managed transaction feed + persistent Budget Agent (no sidebar pages):**
  - The main window is a single transaction feed with inline category dropdowns, inline **Accept / Dismiss** on AI suggestions, search & filter chips (`All activity`, `Uncategorized`, `AI suggestions`), month summary cards, and an **Agent-tracked goals** strip. Plaid sync and CSV import automatically enqueue AI categorization for new uncategorized rows (proposals/suggestions are still reviewed before applying).
  - The persistent right-hand **Budget Agent** panel combines deterministic **proactive insights** (uncategorized backlog, overspent envelopes, unassigned Ready to Assign, savings-goal progress/overdue, bills due, spending spikes — computed locally with zero tokens), quick-prompt chips, and streaming chat with read-only tools (including `get_savings_goals`).
  - Budget grid, full ledger, accounts, banks, goals & bills, CSV import, rules, reports, AI Review, AI Settings, and Settings open as contextual modals from the header, **More tools** menu, native **Navigate** menu, or `Ctrl/Cmd+K` palette.
  - **AI proposes, you approve:** envelope allocation and budget changes arrive only as Apply/Reject proposal diff cards guarded by a revision check and recorded for Undo — never auto-applied (auto-apply above a confidence threshold for categorization remains opt-in).
- **Goals, recurring bills & reports:** savings goals linked to envelope Available (tracked both in the feed goal strip and by the agent via `get_savings_goals`), deterministic **AI Budget Plan** with zero-sum reconciliation, local recurring bill detection (optional Plaid recurring enrichment off by default), Cash flow and Spending by category reports, and a removable six-month synthetic demo budget (`DEMO DATA` badge).
- **Encrypted backups & full JSON round-trip:** Argon2id + AES-256-GCM `.bbkp` backups (`BBKP0001`, minimum 12-character passphrase) covering all budgets with automatic pre-restore snapshots in `backups/`; full JSON export/import into new budgets with remapped IDs and CSV exports. Backups and exports **never include keychain secrets or Plaid `access_token`s**.
- **Desktop polish (M6):** 5-step onboarding wizard with mandatory verified AI activation on step 4 (reopenable from Settings), `Ctrl/Cmd+K` Command Palette, `Ctrl/Cmd+N` New Transaction modal, native menus, `F1` / `Ctrl/Cmd+/` Help modal, dark mode, window-state persistence, **opt-in** minimize-to-tray background sync (`Show byok-budget` / `Sync banks now` / `Quit` tray menu), and **opt-in** OS notifications for Plaid re-auth and 14-day consent expiry (deduped at most once per item per day per issue).
- **Signed updater bundles on unsigned OS builds:** Tauri Updater with **minisign signature verification** against a pinned public key (separate from Apple/Microsoft OS code signing), explicit **Download and restart** click with a progress bar, opt-in `auto_check_updates` startup check that shows only a dismissible header pill (never auto-downloads), and `SHA256SUMS.txt` on every release. Stable-only update channel via `releases/latest/download/latest.json` (prereleases use `--prerelease --latest=false`). **Linux auto-update applies to AppImage only** — `.deb` users install new `.deb` packages manually.

## Privacy & security model

- **Local data ownership:** ledger lives in local SQLite (`budget.db`, `0600` on Unix) under app data — macOS `~/Library/Application Support/com.byokbudget.app/`, Windows `%APPDATA%\com.byokbudget.app\`, Linux `~/.local/share/com.byokbudget.app/`.
- **Secrets stay out of SQLite and the webview:** Plaid `secret`, Plaid `access_token`s, and AI API keys / OAuth tokens are held in macOS Keychain, Windows Credential Manager, or Linux Secret Service under service namespace `com.byokbudget.app` (only `last4` returned to the UI). On Linux without a Secret Service, the fallback is an Argon2id + AES-256-GCM encrypted file vault (`secrets.enc`) unlocked with a passphrase — never plaintext, and a forgotten passphrase cannot be recovered. Full-disk encryption (FileVault / BitLocker / LUKS) is recommended because the live `budget.db` itself is not SQLCipher-encrypted in v1.
- **Direct connections only:** Plaid calls go straight from Rust to `sandbox.plaid.com` / `production.plaid.com`; AI calls go directly to your configured endpoints; network update checks only contact GitHub Releases (and never download without your click unless you click Download).
- **Strict webview boundary:** strict CSP with no remote or `unsafe-inline` scripts, React escaping, narrow validated Tauri IPC surface, and allowlisted HTTPS external links.

## Tech stack

- **Desktop & core:** Tauri 2, Rust (tokio, sqlx + SQLite, `rust_decimal`, `keyring`, `csv`, `jsonschema`, `argon2` + `aes-gcm`), Tauri Updater (minisign) + process/opener/notification plugins.
- **Frontend:** React 19, TypeScript (strict), Tailwind CSS v4, Vite 6, Lucide icons.
- **Testing & CI:** Vitest + Testing Library (jsdom), Rust unit/integration/property tests (`proptest`, `wiremock`), ESLint, GitHub Actions CI and 4-target release matrix (`scripts/collect_bundles.py`, `scripts/generate_release_manifest.py`).

## Download & first launch (unsigned builds)

Installers on the [latest release](https://github.com/colorlesspilgrimage/byok-budget/releases/latest) are **unsigned by Apple and Microsoft** (no Apple Developer ID or Windows Authenticode certificates), but updater bundles carry Tauri minisign signatures and every release includes `SHA256SUMS.txt`. Verify checksums with `shasum -a 256 -c --ignore-missing SHA256SUMS.txt` (macOS) or `sha256sum -c --ignore-missing SHA256SUMS.txt` (Linux) in the download folder (drop `--ignore-missing` to verify all release assets including `latest.json`).

- **macOS:** copy `byok-budget.app` to `/Applications`, then **right-click → Open** (or **System Settings → Privacy & Security → Open Anyway**). If Gatekeeper re-blocks after an update, quit and run `xattr -cr /Applications/byok-budget.app`.
- **Windows:** run the NSIS `-setup.exe` (or `.msi`); on SmartScreen click **More info → Run anyway**.
- **Linux:** `chmod +x byok-budget*.AppImage` and run it (or `./byok-budget*.AppImage --appimage-extract-and-run` if FUSE is unavailable). For `.deb`: `sudo apt install ./byok-budget*.deb`.

Full details and a 20-scenario troubleshooting matrix are in **[`docs/USER_GUIDE.md`](docs/USER_GUIDE.md)**.

## Build from source

Prerequisites:

- **Node.js 22+** and **pnpm** (`packageManager` in `package.json`)
- **Rust stable** (see `rust-version` in `src-tauri/Cargo.toml`) and Tauri 2 system libraries. On Debian/Ubuntu:
  ```bash
  sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev \
    librsvg2-dev libssl-dev libdbus-1-dev patchelf
  ```

Run:

```bash
pnpm install --frozen-lockfile
pnpm tauri dev          # native desktop dev window (Vite dev server on :1420)
pnpm tauri build        # production frontend + native release build + OS bundles

# Optional: browser-only dev with the in-memory mock IPC bridge.
# Note: AI activation is required here too — enter any non-empty test key on the activation screen.
pnpm dev
```

## Tests & checks

```bash
# Frontend
pnpm lint
pnpm typecheck
pnpm test:run           # Vitest unit/component tests
pnpm build              # tsc --noEmit + vite build

# Rust core
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml

# Release staging & updater manifest scripts
python3 scripts/test_release_scripts.py
```

Optional live Plaid Sandbox smoke test (ignored by default; skips cleanly without credentials):

```bash
PLAID_CLIENT_ID="your_sandbox_client_id" PLAID_SECRET="your_sandbox_secret" \
  cargo test --manifest-path src-tauri/Cargo.toml --test plaid_live_sandbox -- --ignored --nocapture
```

Optional live SimpleFIN Bridge smoke test (ignored by default; skips cleanly without credentials). SimpleFIN credentials are never logged, and the live test is opt-in:

```bash
# preferred repeatable form uses an already-claimed Access URL:
SIMPLEFIN_ACCESS_URL="https://user:pass@bridge.example/simplefin" \
  cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite simplefin_live -- --ignored --nocapture
# or claim a fresh single-use setup token:
SIMPLEFIN_SETUP_TOKEN="<base64 setup token>" \
  cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite simplefin_live -- --ignored --nocapture
```

## Documentation

See **[docs/README.md](docs/README.md)** for the full documentation index with status and last-verified dates.

Living guides:
- **[User Guide](docs/USER_GUIDE.md)** (`USER_GUIDE.md`) — complete user documentation for v1.
- **[Release & Signing Guide](docs/RELEASE.md)** (`RELEASE.md`) — maintainer key management, unsigned build policy, CI pipeline, cutting releases, verification checklist.
- **[Accounting specification](docs/ACCOUNTING.md)** (`ACCOUNTING.md`) — locked sign conventions, RTA/Available/CC equations, overspending policies, transfers, refunds, reconciliation, golden scenarios.
- **[Plaid desktop integration design](docs/PLAID_DESKTOP.md)** (`PLAID_DESKTOP.md`) — Hosted Link + polling architecture, cursor sync algorithm, sign conventions, OAuth consent & re-auth, billing notes.
- **[SimpleFIN bank sync](docs/SIMPLEFIN.md)** (`SIMPLEFIN.md`) — setup-token claim flow, secret storage, account mapping, rate limits, re-auth/disconnect behavior, limitations.

Project policies:
- **[Contributing](CONTRIBUTING.md)** — development setup, tests & checks, and repository conventions.
- **[Security Policy](SECURITY.md)** — supported versions, in-scope areas, and private vulnerability reporting.

Archived design history & records — **[docs/archive/](docs/archive/)**:
- [Security Audit v1.0.0](docs/archive/SECURITY_AUDIT.md) — dependency audit results, reachability justifications for ignored transitive advisories, and static CSP/IPC capability checks at v1.0.0.
- [Plaid Hosted Link spike notes](docs/archive/PLAID_SPIKE.md) — request shapes, Sandbox institution IDs, automated test coverage, and live-test steps.
- [Implementation plan](docs/archive/IMPLEMENTATION_PLAN.md) — original architecture, milestones M0–M6, security threat model, risk register, locked decisions.
- [Feature research](docs/archive/FEATURE_RESEARCH.md) — competitive landscape, feature catalog, and early priorities.

## License

Released under the **[MIT License](LICENSE)**. See `LICENSE` at the repository root.
