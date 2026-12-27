# byok-budget

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Local-first desktop envelope budgeting with Plaid bank sync and Bring-Your-Own-Key (BYOK) AI.**

Version **1.0.0** · Bundle ID `com.byokbudget.app` · MIT license

byok-budget runs on **macOS (Apple Silicon & Intel), Windows, and Linux** as a native Tauri 2 desktop app backed by a local SQLite database. Your ledger, envelope math, CSV import, and rules all run offline on your machine — AI and bank sync are optional, off/unconnected until you opt in, and never routed through a byok-budget middleman server.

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
- **BYOK AI — off by default:**
  - **OpenAI, Anthropic, Ollama, LM Studio, OpenRouter**, or any custom **OpenAI-compatible** endpoint; keys stored in the OS keychain, SSRF guard, capability Probe (reachable / structured output / tools / latency), and per-task model routing (`categorize`, `merchant_clean`, `budget_plan`, `chat`, `csv_map`).
  - Local-only mode, per-provider privacy scopes (exclude accounts, `include_real_merchants` off by default with `MERCHANT_…` pseudonymization, memo & amount-rounding toggles), Rust redaction of emails/phones/9+ digit sequences and `Account A` aliases, and a **Data Egress Preview** modal.
  - Default **$5/month** cloud cost cap (`monthlyCostCapMicros`, loopback local models exempt) with an editable token price table and usage log.
- **AI Review, AI Budget Plan & AI Chat:**
  - Confidence-scored review queue with accept/reject, opt-in auto-apply above threshold (default `0.90`), and batch Undo.
  - Deterministic trailing 3–6 month aggregates + LLM rationale + zero-sum pass in the **AI Budget Plan**, and streaming **AI Chat** with read-only tools (`get_budget_summary`, `get_category_spending`, `search_transactions`, `get_upcoming_bills`, `simulate_budget_change`).
  - **AI proposes, you approve:** mutations arrive only as Apply/Reject proposal diff cards guarded by a revision check and recorded for Undo — never auto-applied.
- **Goals, recurring bills & reports:** savings goals linked to envelope Available, local recurring bill detection (optional Plaid recurring enrichment off by default), Cash flow and Spending by category reports, and a removable six-month synthetic demo budget (`DEMO DATA` badge).
- **Encrypted backups & full JSON round-trip:** Argon2id + AES-256-GCM `.bbkp` backups (`BBKP0001`, minimum 12-character passphrase) covering all budgets with automatic pre-restore snapshots in `backups/`; full JSON export/import into new budgets with remapped IDs and CSV exports. Backups and exports **never include keychain secrets or Plaid `access_token`s**.
- **Desktop polish (M6):** 5-step onboarding wizard (reopenable from Settings), `Ctrl/Cmd+K` Command Palette, `Ctrl/Cmd+N` New Transaction modal, native menus, `F1` / `Ctrl/Cmd+/` Help modal, dark mode, window-state persistence, **opt-in** minimize-to-tray background sync (`Show byok-budget` / `Sync banks now` / `Quit` tray menu), and **opt-in** OS notifications for Plaid re-auth and 14-day consent expiry (deduped at most once per item per day per issue).
- **Signed updater bundles on unsigned OS builds:** Tauri Updater with **minisign signature verification** against a pinned public key (separate from Apple/Microsoft OS code signing), explicit **Download and restart** click with a progress bar, opt-in `auto_check_updates` startup check that shows only a dismissible header pill (never auto-downloads), and `SHA256SUMS.txt` on every release. Stable-only update channel via `releases/latest/download/latest.json` (prereleases use `--prerelease --latest=false`). **Linux auto-update applies to AppImage only** — `.deb` users install new `.deb` packages manually.

## Privacy & security model

- **Local data ownership:** ledger lives in local SQLite (`budget.db`, `0600` on Unix) under app data — macOS `~/Library/Application Support/com.byokbudget.app/`, Windows `%APPDATA%\com.byokbudget.app\`, Linux `~/.local/share/com.byokbudget.app/`.
- **Secrets stay out of SQLite and the webview:** Plaid `secret`, Plaid `access_token`s, and AI API keys are held in macOS Keychain, Windows Credential Manager, or Linux Secret Service under service namespace `com.byokbudget.app` (only `last4` returned to the UI). On Linux without a Secret Service, the fallback is an Argon2id + AES-256-GCM encrypted file vault (`secrets.enc`) unlocked with a passphrase — never plaintext, and a forgotten passphrase cannot be recovered. Full-disk encryption (FileVault / BitLocker / LUKS) is recommended because the live `budget.db` itself is not SQLCipher-encrypted in v1.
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

# Optional: browser-only dev with the in-memory mock IPC bridge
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

## Documentation

- **[User Guide](docs/USER_GUIDE.md)** (`USER_GUIDE.md`) — complete user documentation for v1.
- **[Release & Signing Guide](docs/RELEASE.md)** (`RELEASE.md`) — maintainer key management, unsigned build policy, CI pipeline, cutting releases, verification checklist.
- **[Security Audit](docs/SECURITY_AUDIT.md)** (`SECURITY_AUDIT.md`) — dependency audit results, reachability justifications for ignored transitive advisories, and static CSP/IPC capability checks.
- **[Accounting specification](docs/ACCOUNTING.md)** (`ACCOUNTING.md`) — locked sign conventions, RTA/Available/CC equations, overspending policies, transfers, refunds, reconciliation, golden scenarios.
- **[Plaid desktop integration design](docs/PLAID_DESKTOP.md)** (`PLAID_DESKTOP.md`) — Hosted Link + polling architecture, cursor sync algorithm, sign conventions, OAuth consent & re-auth, billing notes.
- **[Plaid Hosted Link spike notes](docs/PLAID_SPIKE.md)** (`PLAID_SPIKE.md`) — request shapes, Sandbox institution IDs, automated test coverage, and live-test steps.
- **[Implementation plan](docs/IMPLEMENTATION_PLAN.md)** (`IMPLEMENTATION_PLAN.md`) — architecture, milestones M0–M6, security threat model, risk register, locked decisions.
- **[Feature research](docs/FEATURE_RESEARCH.md)** (`FEATURE_RESEARCH.md`) — competitive landscape, feature catalog, and priorities.

## License

Released under the **[MIT License](LICENSE)**. See `LICENSE` at the repository root.
