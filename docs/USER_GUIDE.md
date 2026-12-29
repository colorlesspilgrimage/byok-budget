---
status: living
verified: 2026-12-29
---

# byok-budget User Guide (v1.0)

**byok-budget** is a local-first desktop envelope budgeting app managed by an **always-on AI budget agent** using your own API key, AI subscription OAuth token, or local model (**BYOK** — OpenAI, Anthropic, Ollama, LM Studio, or any OpenAI-compatible endpoint). AI is a **required core feature**; **Plaid** bank sync (using your own Plaid developer credentials) is optional. It is licensed under the [MIT license](../LICENSE), uses bundle identifier `com.byokbudget.app`, and its product/binary name is `byok-budget`.

Every budget number is computed by deterministic Rust code over a local SQLite database in integer cents. The full app works offline with AI turned off and without Plaid.

---

## Contents

1. [Download, verify & install (unsigned builds)](#1-download-verify--install-unsigned-builds)
2. [Where your data and secrets live](#2-where-your-data-and-secrets-live)
3. [First launch: the onboarding wizard](#3-first-launch-the-onboarding-wizard)
4. [Pages, keyboard shortcuts, menus & command palette](#4-pages-keyboard-shortcuts-menus--command-palette)
5. [Envelope accounting essentials](#5-envelope-accounting-essentials)
6. [CSV import, rules & merchant memory](#6-csv-import-rules--merchant-memory)
7. [Plaid bank sync (Bring Your Own Plaid credentials)](#7-plaid-bank-sync-bring-your-own-plaid-credentials)
8. [AI / BYOK setup, privacy & features](#8-ai--byok-setup-privacy--features)
9. [Goals, bills & reports](#9-goals-bills--reports)
10. [Backups, exports, moving computers & demo data](#10-backups-exports-moving-computers--demo-data)
11. [System tray, background sync, notifications & updates](#11-system-tray-background-sync-notifications--updates)
12. [Privacy & security model (and honest limits)](#12-privacy--security-model-and-honest-limits)
13. [Troubleshooting matrix](#13-troubleshooting-matrix)

---

## 1. Download, verify & install (unsigned builds)

Download the latest **stable** release from GitHub:

- **Latest stable release:** <https://github.com/colorlesspilgrimage/byok-budget/releases/latest>
- All releases (including release candidates such as `v1.0.0-rc.1`): <https://github.com/colorlesspilgrimage/byok-budget/releases>

Release candidates (tags containing `-`, like `v1.0.0-rc.1`) are published as GitHub prereleases with `--latest=false`, so `/releases/latest` and the app's built-in updater only offer stable releases.

### Release artifacts

Each release includes:

- **macOS**: `.dmg` installer (and `.app.tar.gz` bundle; separate Apple Silicon `aarch64` and Intel `x86_64` builds, with macOS filenames prefixed `aarch64-` or `x86_64-` in the release)
- **Windows** NSIS `.exe` (`-setup.exe`) and `.msi` installers (NSIS uses passive install mode for in-app updates)
- **Linux** `.AppImage` and `.deb` packages
- `latest.json` (Tauri updater manifest — used by the app, and hashed in `SHA256SUMS.txt`)
- `SHA256SUMS.txt` (SHA-256 checksums for release files)

### Verify checksums (recommended)

Download `SHA256SUMS.txt` (and `latest.json` if checking everything) into the same folder as your downloaded installer, then run:

```bash
# macOS — check only files you downloaded (--ignore-missing skips other platforms):
shasum -a 256 -c --ignore-missing SHA256SUMS.txt
# Or verify every asset in a folder containing all release files:
shasum -a 256 -c SHA256SUMS.txt

# Linux — check only files you downloaded:
sha256sum -c --ignore-missing SHA256SUMS.txt
# Or verify every asset in a folder containing all release files:
sha256sum -c SHA256SUMS.txt
```

On Windows PowerShell, compare `Get-FileHash .\byok-budget_1.0.0_x64-setup.exe -Algorithm SHA256` against the matching entry in `SHA256SUMS.txt`.

### Why OS warnings appear (and why updates are still cryptographically verified)

v1 builds are **unsigned by Apple and Microsoft**: the project does not pay for an Apple Developer ID certificate or a Windows Authenticode (EV/OV) certificate. That means Gatekeeper and SmartScreen warn on first launch.

**In-app updates use a separate cryptographic signature.** The project maintains a Tauri Updater (minisign) keypair. Every updater bundle is signed with the private key (`TAURI_SIGNING_PRIVATE_KEY` GitHub secret), and the app embeds the matching public key (`plugins.updater.pubkey` in `tauri.conf.json`) and refuses any update whose `.sig` signature does not verify. OS code signing and Tauri updater signing solve different problems: the former silences OS publisher warnings, the latter guarantees end-to-end integrity of downloaded updates.

#### macOS (Apple Silicon & Intel)

1. Download the macOS build for your chip (Apple Silicon = arm64/aarch64, Intel = x86_64), open the `.dmg`, and drag `byok-budget.app` into **Applications**. Do not run it directly from the mounted DMG (in-app updates need a writable install location).
2. First launch: **right-click `byok-budget.app` → Open**, then click **Open** in the dialog.
   - Alternative: **System Settings → Privacy & Security → Open Anyway**.
3. After an in-app update or re-copy, macOS may quarantine the app again. If it refuses to open, quit the app and run:
   ```bash
   xattr -cr /Applications/byok-budget.app
   ```
   then right-click → **Open** again.

#### Windows

1. Run the NSIS `-setup.exe` installer (or the `.msi` installer if you prefer; NSIS is the standard in-app-update path).
2. On the blue **"Windows protected your PC"** SmartScreen screen, click **More info** → **Run anyway** (after checking the SHA-256 hash).

#### Linux

- **AppImage** (supports in-app auto-updates):
  ```bash
  chmod +x byok-budget*.AppImage
  ./byok-budget*.AppImage
  ```
  If FUSE is unavailable on your system, run it with `--appimage-extract-and-run` (or `APPIMAGE_EXTRACT_AND_RUN=1 ./byok-budget*.AppImage`) — see the troubleshooting matrix.
- **`.deb` (Debian/Ubuntu):**
  ```bash
  sudo apt install ./byok-budget*.deb
  ```
  **Note:** the built-in updater **only updates AppImage installs on Linux**. `.deb` users must download and install each new `.deb` manually from GitHub Releases.

---

## 2. Where your data and secrets live

### Database and config files

The ledger lives in a single local SQLite file, `budget.db` (all database writes and migrations happen inside Rust):

| OS | SQLite database (`budget.db`) | App config directory (`.window-state.json`) |
|---|---|---|
| macOS | `~/Library/Application Support/com.byokbudget.app/budget.db` | `~/Library/Application Support/com.byokbudget.app/` |
| Windows | `%APPDATA%\com.byokbudget.app\budget.db` | `%APPDATA%\com.byokbudget.app\` |
| Linux | `~/.local/share/com.byokbudget.app/budget.db` | `~/.config/com.byokbudget.app/` |

- **Exact SQLite path** is also shown live in **Settings → System health** (`SQLite path`, with `Database: Ready` and `Migrations applied`).
- **Pre-migration backups** are taken automatically before schema migrations run; encrypted-backup restore writes a pre-restore snapshot into a `backups/` folder next to the database (`backups/pre-restore-<timestamp>.sqlite`).
- **Window state** (size and position) persists in `.window-state.json` in the app config directory. If the window ever opens off-screen after disconnecting a monitor, close the app and delete `.window-state.json`.
- Database files are written with `0600` permissions on Unix-like systems.

### Secrets: OS keychain first, encrypted file fallback

Service namespace: **`com.byokbudget.app`**.

- **macOS Keychain, Windows Credential Manager, Linux Secret Service:** Plaid `secret` and Plaid `access_token`s, plus AI provider API keys, are stored in the OS keychain (`keyring` crate). Raw secret values are **never** written to SQLite, logs, or `localStorage`, and are **never returned to the webview** — the UI only sees metadata such as `last4`.
- **Linux without a running Secret Service:** on startup the app probes the OS keychain. If it is unavailable (for example on a minimal window-manager setup without GNOME Keyring or KWallet D-Bus service), it falls back to an **encrypted file vault**, `secrets.enc` in the app data/config directory (`0600` permissions):
  - Key derivation: **Argon2id** from your vault passphrase + random salt.
  - Encryption: **AES-256-GCM** with random nonces; entries bound to their key names. Plaintext secrets are never written to disk.
  - Unlock: on launch while locked, use the **Unlock secret vault** card right inside the AI Activation Gate (or **Settings → Unlock encrypted secret vault** once unlocked) ("OS keychain is unavailable. Enter your vault passphrase to unlock secrets.enc."), enter your `Vault passphrase`, and click **Unlock**. Secret-dependent actions stay disabled while locked.
- **Forgotten vault passphrase cannot be recovered.** There is no backdoor or reset key. Resetting the vault (see the [troubleshooting matrix](#13-troubleshooting-matrix)) permanently loses the API keys and Plaid `access_token`s inside `secrets.enc` — you must re-enter AI API keys, re-enter Plaid `secret`, and **re-link Plaid banks** (which creates new Plaid Items). Your SQLite budget data itself is unaffected.
- Settings → **Secret Vault test** lets you verify storage under an isolated `vault:` label (max 64 chars, `[A-Za-z0-9_.-]`). Reserved namespaces such as `plaid:` and `ai:` cannot be overwritten from that test card.

---

## 3. First launch: the onboarding wizard

On a fresh database, `app_settings` has `onboarding_completed = false` by default, so the **onboarding wizard** opens automatically. Clicking **Skip** (available on steps 1–3) sets `onboarding_completed` to `"true"` and closes the wizard — **but it does not bypass the AI Activation Gate**: the workspace stays locked until an AI credential is verified. Step 4 (AI) itself cannot be skipped. You can reopen onboarding anytime from **Settings → Reopen onboarding guide**.

### Step 1 — Welcome & budget

- Short local-first privacy summary (data stays on your device; AI is a core always-on feature that you activate with your own key or subscription on step 4).
- **Budget name** (default `"My Budget"`) and **Home currency**: `USD`, `CAD`, `EUR`, `GBP`, or `AUD`. **v1 tracks one home currency per budget** — multi-currency conversion is not part of v1.
- Radio choice: **`Use current budget`** (if a budget already exists, e.g. when reopened from Settings) or **`Create a new budget`**.

### Step 2 — Starting point (4 cards)

Choose one of four cards:

1. **`Explore a synthetic demo`** — creates and opens a synthetic six-month demo budget (labeled `DEMO DATA`), safe to experiment with.
2. **`Import bank CSV`** — finishes onboarding and lands on **Import** so you can run the CSV wizard.
3. **`Connect banks with Plaid`** — continues to the Plaid setup step.
4. **`Start clean`** — creates an empty real budget with default categories and continues.

### Step 3 — Plaid setup (optional)

- Embeds the Plaid credentials card: environment toggle (**Sandbox** / **Production**), `client_id`, `secret`, **`Save credentials`**, **`Test credentials`**.
- Explains Plaid billing candidly:
  - **Trial:** free Production access for up to **10 Production Items** for eligible new US/CA teams created on or after **April 15, 2026**.
  - **Pay-as-you-go:** per-item/product usage billing — check current rates in Plaid Dashboard.
- Notes that **Hosted Link** opens in your system browser.
- **`Continue without Plaid`** is always available — CSV import and manual entry are first-class, permanent workflows.

### Step 4 — AI / BYOK setup (required)

- **AI is required and always on.** There is no master-switch checkbox and no `Skip AI for now` button.
- Provider preset cards:
  - **`Ollama (local, free)`** — includes the Linux install snippet `curl -fsSL https://ollama.com/install.sh | sh`, model pull command `ollama pull llama3.1:8b` with a copy button, and default base URL `http://127.0.0.1:11434/v1`. If you leave the key field blank, a local placeholder token (`local-llm`) is stored automatically.
  - **`LM Studio (local)`** — base URL `http://127.0.0.1:1234/v1`.
  - **`OpenAI`** — base URL `https://api.openai.com/v1`, model `gpt-4o-mini` for API keys. Use **Sign in with ChatGPT (browser)** or **Import Codex login** for a ChatGPT Plus/Pro subscription: OAuth providers are pointed automatically at `https://chatgpt.com/backend-api/codex` (Codex Responses API) with default model `gpt-6-luna` and your ChatGPT account ID extracted from the JWT.
  - **`Anthropic`** — base URL `https://api.anthropic.com`. Supports **API key** or **Subscription OAuth token** (`Bearer` + `anthropic-beta: oauth-2025-04-20` + Claude Code identity prefix), **Sign in with Claude (browser)**, and **Import Claude Code login** from the macOS Keychain (`Claude Code-credentials`) or `~/.claude/.credentials.json`.
- Buttons:
  - **`Save credential`** — creates/updates the provider configuration and stores the API key or OAuth token in the OS keychain (never in SQLite, and never exposed raw back to the UI).
  - **`Test connection (Probe)`** — runs a probe against the endpoint/model and displays capability badges plus **latency** in ms.
  - **`Verify & activate AI`** — saves the current credential, runs a live inference probe requiring structured output, configures default provider/model and all routing tasks, records the credential fingerprint, and advances to step 5 only on success. An invalid or missing credential shows an inline error and keeps you on step 4.

### Step 5 — Ready summary + Finish

Reviews your choices (budget, currency, data source, Plaid and AI status — `Verified & active (...)`). Clicking **Finish** re-checks AI readiness (returning you to step 4 if not ready), sets `onboarding_completed = true`, and returns to the **single-page transaction feed + Budget Agent** (opening the **Import** or **Banks** modal automatically if you chose CSV import or Plaid).

---

## 4. Single-page workspace, AI activation, keyboard shortcuts, menus & command palette

### AI Activation Gate (workspace lock)

Before you can use the workspace, byok-budget requires a verified AI credential:

- If no provider credential has been verified — or the saved credential is cleared, changed, or locked inside an encrypted fallback vault — a **non-dismissible full-screen AI activation dialog** appears. It has no close button and `Esc` does not dismiss it.
- You can pick a preset (**OpenAI**, **Anthropic**, **Local Ollama / LM Studio**), choose **Credential type** (`API key` or `Subscription OAuth token`), paste a token, click **Sign in with Claude (browser)** / **Sign in with ChatGPT (browser)** to sign in inside a secure in-app browser window (PKCE S256, tokens captured in Rust), or click **Use Claude Code login** / **Use Codex login** to import an existing local CLI subscription token directly into the secret store.
- **Subscription Terms of Service disclaimer:** before browser sign-in, importing a CLI login, or activating in `Subscription OAuth token` mode, you must read and check the acknowledgment box on the **Subscription Terms of Service disclaimer**. It states that you are solely responsible for reading, understanding, and complying with your subscription provider's Terms of Service; that byok-budget is an independent project not affiliated with or endorsed by Anthropic or OpenAI; and that byok-budget is **not responsible or liable for any negative effects** (such as rate-limit changes, account restrictions, suspension, or termination).
- Clicking **Verify & activate AI** runs a real model inference check and verifies structured-output support. For OAuth subscription tokens that cannot list `/models` (HTTP 401/403 on `/models`), the probe falls back to an inference ping.
- **Lockout model:** once activated, byok-budget stores a SHA-256 hash of the verified credential in `app_settings`. Day-to-day readiness checks are local — a temporary internet outage after activation does **not** lock you out of your local budget. Removing/replacing the credential (or locking the secret vault) immediately makes readiness `false` and brings back the gate. Automatic OAuth token refreshes performed by byok-budget itself atomically re-bind this fingerprint, so auto-refresh never causes a false lockout. Global onboarding **Skip** also lands on this gate if AI is not yet activated.

### Single-page layout: transaction feed + Budget Agent

There is **no sidebar menu of pages**. The main screen is a single two-column workspace:

**Left — AI-managed transaction feed (`FeedView`):**
- **Envelope summary cards:** Ready to Assign, Assigned this month, Spent this month — clicking opens the **Envelope budget** modal (or AI Budget Plan).
- **Agent-tracked goals strip:** savings goal progress bars linked to envelope Available. Click a goal card to ask your agent how it is tracking; `New goal` creates a goal inline, and `Manage goals & bills` opens the full Goals & Bills modal.
- **Filter chips & search:** `All activity`, `Uncategorized`, `AI suggestions (N)`, payee/memo search box, and month selector, plus a **Categorize with AI** button.
- **Date-grouped transactions:** change a row's category inline from its category `<select>` (saved immediately with Undo support), click the row to open the full `TransactionModal` (splits, rules, reconciliation), or click **Accept** / **Dismiss** right on an inline `AI suggests: …` chip. AI categorization runs automatically on new Plaid sync and CSV import rows (suggestions still require approval unless opt-in auto-apply is enabled).

**Right — persistent Budget Agent (`AgentPanel`):**
- Streaming chat with read-only tools and Apply/Reject proposal cards, conversation switcher, and **New** chat button. Quick-prompt chips send common questions with one click.
- **Proactive insights** cards are computed deterministically in Rust with **zero model tokens** (uncategorized backlog with a one-click `Categorize now` action, overspent envelopes, unassigned Ready to Assign cash, savings-goal progress/overdue status, bills due within 7 days, and spending spikes vs. 3-month average). Clicking **Ask agent →** on an insight sends its question straight into chat.
- The agent tracks goals via the `get_savings_goals` tool and can draft allocation proposals toward them.

**Contextual modals from the header, More tools menu, Navigate menu, or Command Palette:**

| Surface (open via) | Purpose |
|---|---|
| **Budget** (header `Budget` or summary cards) | Month-by-month envelope grid: Ready to Assign, Budgeted, Activity, Available, Move Money, Hold, CC envelopes, AI Budget Plan, Undo History |
| **Full transaction ledger** (`More tools` → `Full transaction ledger`) | Advanced filters (source `plaid`/`manual`/`csv`, account, clearing, review status), splits, Undo History |
| **Accounts** (`More tools` → `Accounts`) | Accounts, balances, reconciliation, Plaid balance comparison |
| **Banks** (header `Banks` or `Banks & Sync` navigation) | Plaid credentials, Hosted Link connect, Update Mode, mapping, Sync now, tombstones, PFC mappings |
| **Goals & Bills** (`More tools` → `Goals & Bills` or `Goals & Bills` navigation) | Savings goals and recurring bill detection |
| **Import** (header `Import`) | Four-step CSV import wizard and batch rollback history |
| **Rules** (`More tools` → `Rules & merchant memory`) | Categorization rules, dry run & apply, merchant memory |
| **Reports** (header `Reports`) | Cash flow and Spending by category reports |
| **AI Review** (`More tools` → `AI Review`) | Batch review queue (confidence badges, accept/reject, opt-in auto-apply, Undo last AI batch) |
| **AI Settings** (agent panel `AI Settings` or `More tools` → `AI Settings`) | Always-on status badges, Local-only mode, monthly cost cap, providers & credentials (API key or OAuth token, Test Connection, Verify & activate AI, CLI login import), model routing, privacy scopes, Data Egress Preview, pricing & usage |
| **Settings** (header `⚙`) | System health, vault unlock, Secret Vault test, Export/JSON, Backup & restore, Demo data, Appearance, Updates, tray/notifications, Reopen onboarding guide |

### Keyboard shortcuts

| Shortcut (macOS / Windows & Linux) | Action |
|---|---|
| `Cmd+K` / `Ctrl+K` | Open **Command Palette** (also via header **`Search / Cmd K`** button) |
| `Cmd+N` / `Ctrl+N` | **New Transaction** global modal from any page (File → New Transaction). If no accounts exist yet, you are prompted/directed to create an account first (Accounts or Import) |
| `Cmd+I` / `Ctrl+I` | **Import CSV…** (File menu — opens the Import wizard) |
| `Cmd+E` / `Ctrl+E` | **Export Data…** (File menu — opens Settings export controls) |
| `Cmd+,` | Open **Settings** (macOS App menu) |
| `Cmd+Shift+Z` / `Ctrl+Shift+Z` | **Undo Last Budget Change** (`undoChangeBatch`; also File → **Undo Last Budget Change** or the command palette's Undo last change) |
| `Cmd+Z` / `Ctrl+Z` | **Native text Undo** inside input fields (Edit menu). Budget undo never hijacks `Ctrl/Cmd+Z` inside `input`, `textarea`, or `contenteditable` elements |
| `F1` or `Cmd+/` / `Ctrl+/` | **Keyboard shortcuts & Help** modal: full shortcut table and link to the GitHub documentation |

### Native menus

- **macOS App menu:** About, **Settings…** (`Cmd+,`), Quit.
- **File:** **New Transaction** (`CmdOrCtrl+N`), **Import CSV…** (`CmdOrCtrl+I`), **Export Data…** (`CmdOrCtrl+E`), **Undo Last Budget Change** (`CmdOrCtrl+Shift+Z`), Close Window.
- **Edit:** native text editing **Undo**, Redo, Cut, Copy, Paste, SelectAll (standard shortcuts inside text fields are preserved).
- **View:** Toggle Fullscreen, Zoom In, Zoom Out, Reset Zoom, Toggle Dark Mode.
- **Navigate:** Budget, Transactions (feed), Accounts, Banks, Goals & Bills, Import, Rules, Reports, AI Review, AI Chat (opens the Agent panel/modal), AI Settings, Settings — mapped to feed focus or contextual modals in the single-page shell.
- **Help:**
  - **Keyboard shortcuts & Help** (`F1` menu accelerator; `Cmd+/` / `Ctrl+/` handled by the in-app shortcut listener) — opens the in-app Help modal.
  - **Check for Updates…** — opens **Settings**' Updates card and triggers an update check.

### Command Palette (`Ctrl/Cmd+K`)

- Placeholder: **`Type a command or page...`**. Uses case-insensitive substring filtering over command labels and keywords.
- **ArrowUp / ArrowDown** move selection (wrapping at ends), **Enter** runs the highlighted command, **Esc** closes.

Available palette commands:

- Go to Budget, Transactions (feed), Accounts, Banks & Sync, Goals & Bills, Import, Rules, Reports, AI Review, AI Chat (agent), AI Settings, or Settings (each maps to the feed or its contextual modal).
- **New transaction** — global transaction modal.
- **Sync Plaid banks now** — runs Plaid cursor sync for connected Items.
- **Run AI categorization** — queues AI categorization (subject to cost cap and provider routing; AI itself cannot be switched off).
- **Open AI Budget Plan** — opens the AI Budget Plan modal for the active budget (also available via the `byok:open-budget-plan` window event).
- **Export transactions CSV** — navigates to the Settings export card.
- **Undo last change** — runs the budget undo batch.
- **Theme & accent (Appearance)** — open **Settings → Appearance** to choose **Light** or **Dark** mode, pick one of 10 curated accent presets (Teal default, Cyan, Blue, Indigo, Violet, Fuchsia, Rose, Orange, Amber, Emerald), or choose any **Custom hex color** with the color picker. Accent choices immediately recolor primary buttons, active chips/tabs, links, focus rings, and badges across the whole app (Reports income series stays teal for semantic consistency). Both theme and accent are saved on the device (`byok-theme`, `byok-accent`), applied before first paint by `/theme-init.js` so there is no light-mode flash on launch, and respected by OS **reduce motion** settings.
- **Motion & transitions** — feed content fades/slides in on load, modals and the command palette pop in with spring-like easing, buttons lift/press subtly, and toasts animate in. All animations are disabled automatically when `prefers-reduced-motion: reduce` is enabled.
- **Toggle theme** — light/dark mode via the header moon/sun button (synced with Settings → Appearance) or `Cmd/Ctrl+K` → Toggle Dark Mode.
- **Open Plaid connect** — navigates to Banks & Sync to start the Plaid bank connection flow.
- **Check for updates** — opens Settings Updates card and checks.
- **Keyboard shortcuts help** — opens the Help modal.

---

## 5. Envelope accounting essentials

This section summarizes `docs/ACCOUNTING.md` (the locked accounting specification). All calculations run in Rust using integer minor units (`i64` cents for USD/CAD/EUR/GBP/AUD) — never floating point.

### Money and sign conventions

- Every transaction leg's `amount_minor` is the **change to its own account's balance**: **positive increases balance, negative decreases balance**.
- **Cash accounts** (`checking`, `savings`, `cash`, `other_asset`): positive balance = money in the account; negative = overdrawn.
- **Credit cards (`credit_card`)**: balances are **negative when you owe money** and positive if overpaid:
  - `CC_Debt = max(0, -AccountBalance)` (dollars owed)
  - Credit-card purchase: `amount_minor < 0` (debt grows); card refund: `amount_minor > 0` (debt shrinks); payment into card: positive transfer leg on the card paired with a negative leg on checking.
- **Plaid sign boundary:** Plaid reports `amount > 0` for money *leaving* and `amount < 0` for money *entering*. The Rust adapter converts `internal_minor = -(plaid_amount * 100)` rounded half-away-from-zero (`10.00` checking debit → `-1000`; `10.00` credit-card purchase → `-1000`).

### Accounts and `include_in_budget`

- **On-budget** (`include_in_budget = 1`): cash accounts (`checking`, `savings`, `cash`, `other_asset`) sum into **`Cash`**. On-budget `credit_card` accounts each get exactly one system-managed **credit-card payment category**.
- **Off-budget** (`include_in_budget = 0`): never counted in `Cash` or envelope activity. In v1 all **`loan` accounts are off-budget**, and you can also exclude any asset/credit account from envelope tracking.

### Categories

- **Income category** (`is_income = 1`): only allowed on cash account legs (never on credit cards or CC splits). Income inflows enter **Ready to Assign** via `CashIn`.
- **Expense category** (`is_income = 0`): normal spending envelopes. Every budget has a built-in **`Uncategorized`** expense category — Rust normalizes uncategorized non-transfer on-budget rows to it rather than leaving them outside the equations.
- **Credit-card payment category** (`is_credit_card_payment = 1`): system-managed, one per on-budget credit card. It cannot be assigned by hand to non-transfer transactions or splits; its activity comes from card spending and payment transfers.

### The core equations

For month `M` (`"YYYY-MM"`), a non-income category `c` (expense **and** credit-card payment categories), and category `activity`:

- Expense category activity combines cash and credit-card attributions:
  `activity(M, c) = A(M, cash, c) + A(M, cc, c)`
  (A purchase on a credit card immediately reduces that envelope's Available even before you pay the card.)
- Credit-card payment category activity (`p_k` for card `k`):
  `activity(M, p_k) = -CCSpend(M, k) - CCPayOut(M, k)`
  where `CCSpend` is net expense attributions on card `k` (negative for net spending) and `CCPayOut` is payments transferred from on-budget cash to the card in month `M`. Charging $60 to a card adds `+$60` funding to `p_k`; paying $60 to the card subtracts `-$60` from `p_k`.
- **Available:**
  ```
  Available(M, c) = carry_in(M, c) + budgeted(M, c) + activity(M, c)
  ```
- **Ready to Assign (RTA, also called To Budget):**
  ```
  RTA(M) = RTA(M-1) + CashIn(M) - TotalBudgeted(M) - prior_overspend_deduction(M) + (Held(M-1) - Held(M))
  ```
  - `CashIn(M)` = income-category attributions on on-budget cash accounts in month `M`.
  - `TotalBudgeted(M)` = sum of `budgeted(M, c)` over non-income categories.
  - `Held(M)` = running reserve held for next month (set **Hold for next month** on the Budget page; releasing hold increases current month RTA via `Held(M-1) - Held(M)`).
- **Master conservation identity (holds in every month and policy):**
  ```
  RTA(M) + Σ_c Available(M, c) + Held(M) == Cash(M)
  ```
  Every cent in your on-budget cash accounts is either unassigned (RTA), assigned to an envelope (Available), or held for next month (Held). Moving money between envelopes (`Move Money`) changes neither `TotalBudgeted` nor `RTA`.

### Overspending policies (prospective changes)

Stored in `budgets.settings_json` as `"overspendingPolicy"`:

| Policy value | Behavior at month rollover |
|---|---|
| **`subtract-from-next-month-to-budget`** (default) | Positive `Available` carries over (`carry_in = max(0, Available(M-1, c))`). Negative balances do **not** carry in the envelope — their sum is `prior_overspend_deduction(M)` and is subtracted from **next month's RTA**. During month `M` an overspent envelope shows red/negative `Available`. |
| **`rollover-negative`** | Signed `Available` carries over (negative envelopes stay negative into next month, reducing that envelope's own Available), and `prior_overspend_deduction` is `0` (nothing deducted from RTA automatically). |

**Prospective policy changes:** changing the overspending policy takes effect **prospectively on the first day of next month** (`pendingOverspendingPolicy` applied on month rollover). Closed months never change under your feet.

**Write-time floor checks:** budgeted edits and Move Money cannot push `RTA` negative, cannot push a positive `Available` negative, and cannot deepen an already-negative `Available`. Move Money conserves `TotalBudgeted` to the cent. The only way RTA can temporarily appear negative is a rare income reversal (clawback), which shows a banner prompting you to unassign budgeted funds.

### Credit cards and pre-existing card debt

- When card debt exists and is fully funded (`opening debt = 0`, or its entire opening debt was budgeted into `p_k` and `p_k` has never been overspent negative), the invariant is:
  ```
  Available(M, p_k) == Debt(M, k)
  ```
- **Pre-existing credit card debt (opening balance):** if you add a card with a `-50000` (-$500.00) opening balance, Rust writes an opening transaction with `is_opening_balance = 1` and `category_id = NULL` — it is excluded from `CCSpend` and does **not** auto-fund the payment envelope. **You must budget money from Ready to Assign into the credit card payment envelope (`p_k`)** to reserve cash for that old statement balance.
- **Overpayment / credit balance on a card:** paying more than `Available(p_k)` is allowed and makes `p_k` negative (handled by the active overspending policy) while `CCBal` becomes positive and `Debt` becomes `0`.

### Ledger list pagination and search

- The Transactions list loads **100 rows per page** (Previous / Next page controls with `"Showing X–Y of N transactions"`), rather than pulling thousands of rows at once. Changing account, month, source, uncategorized, or search filters resets to page 1.
- The search box debounces input by **300 ms** before querying the database so keystrokes stay instant without firing a query per character.

### Transfers (linked two-leg pairs)

Transfers have two linked legs sharing `transfer_pair_id`, equal magnitude and opposite signs, `category_id = NULL` on ordinary on-budget legs, and no splits:

| Transfer type | Budget effect |
|---|---|
| **On-budget cash ↔ on-budget cash** (e.g. Checking → Savings) | Moves balances between accounts; `Cash`, `CashIn`, `RTA`, and category `Available` are **unchanged**. |
| **On-budget cash → on-budget credit card** (credit card payment) | Checking leg `-P`, card leg `+P`, both `category_id = NULL`. Reduces `Cash` and reduces `p_k` `Available` by `P` via `CCPayOut`. Not income and not expense activity; `RTA` unchanged. |
| **On-budget cash ↔ off-budget account** | Requires a category on the **on-budget cash leg** (off-budget leg stays uncategorized). Income category → inflow adds to `CashIn` (new budgetable money); expense category → amount enters that envelope's activity (sending money out reduces envelope Available and Cash; money returned restores it). |

**Disallowed in v1:** **credit card → any account transfers** (cash advances / balance transfers out of a card) and **CC ↔ CC transfers**. Model a cash advance as a negative CC expense transaction (expense category) plus a separate positive deposit on the receiving cash account as appropriate.

### Pending rows, refunds & reimbursements

- Plaid `pending = 1` authorizations are displayed as Pending but **excluded** from `AccountBalance`, `Available`, and `CashIn` until they post. Non-tombstoned (`source_deleted_at IS NULL`), non-pending rows are counted.
- **Merchant refunds** categorized to the original expense category (e.g. Groceries) add positive `activity` back into that envelope — a refund on a credit card also increases `CCSpend` and therefore reduces `p_k` funding by the refund amount (the cash stays earmarked in the expense envelope rather than `p_k` because you no longer owe it on the card). Refunds do **not** increase `CashIn`/`RTA`. If you prefer a specific refund to be fresh budgetable money, manually recategorize it to an income category on a cash leg.
- **Reimbursements:** use a dedicated expense category such as `"Reimbursable"` for both the outlay and the reimbursement deposit (categorized to the same expense category, **not** income) so both cancel to zero net in that envelope. Under Policy A, a category left negative at month end is settled from next month's RTA and later reimbursements restore Available in their month.

### Reconciliation and locks

- Flags: `is_cleared` and `is_reconciled` (`is_reconciled = 1` requires `is_cleared = 1`). Budget month math includes all posted non-tombstoned rows (cleared or not); reconciliation compares against **cleared balance**:
  `ClearedBalance(a, D) = Σ amount_minor` for non-pending, non-tombstoned rows on account `a` with `posted_date <= D` and `is_cleared = 1`.
- **Statement balance sign:** enter statement balance in the account's balance convention. For a credit card statement showing "Amount Due $450.00", `S = -45000` — the UI prompts clearly and converts owed-positive input into a negative balance.
- **Discrepancy & adjustment:** `Δ = S - ClearedBalance(a, D)`. Finishing with `Δ != 0` inserts one `Reconciliation Adjustment` transaction on date `D` (`amount_minor = Δ`, `is_cleared = 1`, `is_reconciled = 1`), categorized to the `Uncategorized` expense category if `Δ < 0` or the default income category if `Δ > 0` (you can recategorize afterward, with Undo).
- **Lock:** finishing reconciliation marks all posted rows through `D` `is_cleared = 1, is_reconciled = 1` in the same transaction. Reconciled rows **reject edits to amount, posted date, or account, and reject deletion**, unless you explicitly run `unreconcile` (which is logged in `change_batches` and undoable).
- Plaid's last reported bank balance (`plaid_balance_current_minor`) only drives an **informational comparison banner** — it never forces or overwrites your local balance.

---

## 6. CSV import, rules & merchant memory

### Import CSV wizard (`Import` page)

Four steps, also reachable via **File → Import CSV…** (`Ctrl/Cmd+I`):

#### Step 1 · Source & account

- **Target account**: pick an open account in the active budget.
- **Bank preset**: built-in presets include **Chase Checking**, **Chase Credit Card**, **American Express**, **Bank of America**, **Capital One**, **Wells Fargo**, **Discover**, **YNAB / SimpleFIN** (`Date, Payee, Outflow, Inflow` debit/credit mapping), and **Generic CSV** (auto-detect headers, delimiter, date format, signs). Presets pre-fill mappings that you can still edit in Step 2.
- **Choose CSV file…** (native file picker) or paste CSV into **Or paste CSV text (UTF-8)** and click **Preview pasted CSV**. Encoding/BOM and delimiter (comma, semicolon, tab, etc.) are sniffed automatically. CSV files are capped at **64 MB** and **200,000 rows**; file reading and parsing run outside database transactions.

#### Step 2 · Map & preview

- Map **Date column**, **Payee / description column** (optional), and **Memo column** (optional).
- Choose **Amount column** or check **Separate Debit and Credit columns** to map **Debit (money out)** and **Credit (money in)**.
- **Date format**: `auto`, `YYYY-MM-DD`, `MM/DD/YYYY`, `DD/MM/YYYY`, `MMM D, YYYY`.
- **Sign convention** — the single most important setting for credit cards:
  - `Positive = inflow (+ balance)` (`positive_is_inflow`) — typical checking/savings exports where negative numbers are withdrawals.
  - `Positive = outflow (credit card charges)` (`positive_is_outflow`) — typical credit card CSVs where positive numbers are purchases (Chase Credit Card, Amex, Discover presets use this).
- Click **Re-run preview** after changing mappings. The table shows the computed **Balance impact** per row alongside status badges:
  - `New`
  - `Duplicate (skip)` (exact duplicate)
  - `Possible dup` (possible duplicate)
  - row error message (invalid date/amount — not imported)
- Summary pills show **New rows**, **Exact duplicates**, **Possible duplicates**, **Rows with errors**.

#### Step 3 · Duplicates & commit

- **Exact duplicates** (same date, amount, and normalized payee) are **always skipped** automatically — re-importing the same statement is safe and produces 0 duplicate rows.
- Optional checkbox: **`Import N possible duplicate(s) anyway (matches within ±3 days with similar payee)`** — leave unchecked to skip likely manual/bank overlaps.
- **`Apply categorization rules and merchant memory to imported transactions`** (checked by default).
- **Import batch label** (e.g. `Chase Checking June 2025`) → **Commit import**.

#### Step 4 · Result & batch rollback

- Shows imported count, skipped exact/possible duplicate counts, and error row count, and records the import as a single change batch.
- **Import history** card lists past batches. **Roll back** deletes the batch's imported rows — **reconciled or user-edited rows are protected and skipped with reasons** (reported in the status message). You can also undo via budget Undo.

### Rules (`Rules` page)

- **Rule priority:** "Top rules win first. Use arrows to change order." Use **↑ / ↓** to reorder (`Priority` badge and `hitCount` shown), toggle `Enabled`, **Edit**, or delete. Rules apply before merchant memory and Plaid PFC mappings.
- **New rule** / **Edit rule** dialog:
  - **Rule name**, **Match mode**: `ALL conditions must match` or `ANY condition can match`, `Enabled` checkbox.
  - Conditions on fields `payee`, `raw payee`, `memo`, `amount`, `account` with operators such as `contains`, equals/starts/ends, and `between` for amounts (with value2), plus actions (assign category, rename payee, etc.).
- **Dry run & apply rules** (always preview before mass-applying):
  - Choose scope: **Uncategorized transactions** (`all_uncategorized`, default-safe) or **All non-transfer transactions** (`all`).
  - Click **Dry run** to see how many transactions would change and a preview table (Date, Payee, Amount, Category change, Rule) **before** writing any changes. Then apply with Undo support.
- **Merchant memory & categorization priority:**
  1. Enabled deterministic **user rules** in priority order.
  2. User-approved **merchant memory** and **explicitly saved/learned Plaid PFC mappings** (`Plaid category (PFC) → budget category mappings` on Banks & Sync — Plaid's PFCv2 is never blindly applied without your mapping, and auto-learn only learns from your own category edits when `learn_pfc_mappings` is enabled).
  3. Otherwise left **`Uncategorized` (`needs_review`)** for manual categorization or review **AI suggestions** inline in the feed / AI Review.

---

## 7. Plaid bank sync (Bring Your Own Plaid credentials)

### Why you supply your own Plaid `client_id` and `secret`

- Plaid's API authenticates requests with `client_id` and `secret` inside the **JSON POST body** (not HTTP headers). A Plaid secret embedded in a downloadable desktop binary could be extracted from the executable by anyone, so a single shared project secret cannot safely ship in the app.
- byok-budget runs **no middleman server** and holds no bank credentials on a server. Your Rust core calls Plaid **directly** over HTTPS to fixed base URLs:
  - Sandbox: `https://sandbox.plaid.com`
  - Production: `https://production.plaid.com`
- **Where credentials live:**
  - Plaid `client_id` is an identifier stored in SQLite (`plaid_settings`).
  - Plaid `secret` is stored in `SecretStore` under `plaid:<env>:client_secret` (OS keychain or encrypted `secrets.enc`).
  - Each Plaid Item's `access_token` is stored under `plaid:<env>:item:<item_id>:access_token`.
  - `secret` and `access_token` are **separate per environment** (`sandbox` vs `production`), never sent to the webview (the password input clears immediately on save and only `Secret stored · last4 XXXX` is shown), and never written to SQLite, backups, or logs.

### Creating a Plaid developer team and getting keys

1. Open **<https://dashboard.plaid.com>** (or use **Open Plaid Dashboard** in the Plaid card — opens your system browser) and create a free developer team. You can name it something personal such as `byok-budget personal` — **Plaid shows your Plaid team/app name to you (and banks) during Hosted Link consent**, not a shared byok-budget name.
2. Accept Plaid's terms and fill out required app profile fields in the Dashboard.
3. Go to **Developers → Keys** (Keys page). Use the environment dropdown to copy:
   - `client_id` (shared identifier)
   - **Sandbox `secret`** for test banks, or **Production `secret`** for real banks.
4. In byok-budget (**Banks & Sync** or **Settings**, Plaid card):
   - Set **Environment** to `Sandbox (test banks)` or Production.
   - Enter `client_id` and `secret` → click **`Save credentials`**.
   - Click **`Test credentials`** → expect a green success message with institution sample count.

### Plans, pricing & compliance (read this before Production)

Re-verify plan terms in your own Plaid Dashboard — Plaid terms can change. Reference: <https://plaid.com/docs/account/billing/>.

| Plan | Cost | What it means for you |
|---|---|---|
| **Sandbox** | Free | Unlimited fake Items (`First Platypus Bank` `ins_109508`, or OAuth sandbox `ins_132238`). No real bank data. |
| **Production — Trial** | Free | For eligible new US/CA teams created on or after **April 15, 2026**: up to **10 Production Items** with real production data. One Item ≈ one institution login (all accounts shared under that login are in the same Item), which covers a typical household. |
| **Production — Pay-as-you-go** | Usage-based, **no minimum commitment** | Billed **per active Item / product per month** (Transactions subscription model). Exact per-unit and per-refresh rates are shown in Plaid Dashboard — check them before adding Items or using refresh features. |

**Production OAuth & Compliance Center:**

- Institutions that use **OAuth** (e.g. **Chase**, **Bank of America**, and others) generally require Plaid's **Production OAuth approval** and configuration in Plaid's **Compliance Center**.
- Plaid's documentation states that **Trial users' Compliance Center requirements are deferred until upgrading to a paid plan** (and notes Trial exemptions for certain Chase Security Questionnaire / MSA gates) — **but institution-specific rules, Production OAuth approval requirements, and Plaid's policies still apply and can change**.
- Read Plaid's OAuth guide: <https://plaid.com/docs/link/oauth/> and billing docs: <https://plaid.com/docs/account/billing/>.
- Institution-specific quirks to know:
  - **Chase:** OAuth users choose a consent duration (6 months, 1 year, or "always" only if enabled); linking a **new** Item with different account selections can invalidate existing Chase Items. Always use Update Mode for existing Items.
  - **Charles Schwab:** **one active OAuth Item per user per app** — a new link invalidates the old one.
  - **Capital One / PNC:** 1-year consent refresh; Capital One may redact transaction descriptions and omit pending transactions on some setups (deterministic rules and manual review matter more than raw descriptions there).
- **Recommendation:** start in **Sandbox** first. On **Banks & Sync**, the **Plaid Sandbox tools** card (badge `ins_109508`) provides **`Create sandbox test item`** — creating a **Sandbox test bank** (First Platypus Bank, `ins_109508`) without any bank login — and the Hosted Link browser flow also lets you pick `First Platypus Bank` (or `First Platypus Bank OAuth` `ins_132238` when available). On connected Sandbox Items, **`Sandbox simulate re-auth`** simulates `ITEM_LOGIN_REQUIRED` so you can practice Update Mode re-authentication without touching a real bank. (Plaid live HTTP flows are covered by automated fixture tests; run a real Sandbox browser round-trip on your own Plaid team before linking Production banks — see `docs/archive/PLAID_SPIKE.md` §5.)

### Connecting a bank with Hosted Link (system browser)

1. On **Banks & Sync**, click **`Connect a bank`**.
2. Rust calls `/link/token/create` with a `hosted_link` object (`url_lifetime_seconds: 1800` ≈ 30 minutes), `products: ["transactions"]`, country codes (default `["US", "CA"]`), and `transactions.days_requested` (default **365 days** of history requested, configurable 30–730). **`is_mobile_app` is not set, and no top-level `redirect_uri` is sent.**
3. Plaid returns a `hosted_link_url` on **`https://secure.plaid.com/...`**, which the app opens in your **default system browser**.
   - Why a browser instead of an embedded Plaid SDK popup? Plaid's Link web SDK requires relaxing our webview's strict Content Security Policy (`cdn.plaid.com` frames and `'unsafe-inline'` scripts), and desktop custom-protocol webviews handle OAuth popups poorly. Plaid's own pages host OAuth redirects, passkeys, cookies, and MFA cleanly in a normal browser.
4. The Banks & Sync page shows a **`Hosted Link in your browser`** session card with live `Status: waiting` and buttons:
   - **`Open link again`** — re-opens `hosted_link_url` in the browser.
   - **`Copy link`** (shows `Copied`) — copies the URL to your clipboard to paste into any browser/profile.
   - **`Check now`** — immediately polls session status (frontend also auto-polls every 2 seconds after an initial 600 ms tick, and Rust polls in the background).
   - **`Cancel session`** — cancels the local session.
5. **What happens in the background when you finish in the browser:**
   - Rust polls `/link/token/get` until the session has completed `link_sessions` and `results.item_add_results` (or exited/expired). `public_token` results stay available for **six hours** after completion, and waiting sessions resume polling on app startup — closing the app mid-link does not lose a completed session.
   - Rust exchanges `public_token` via `/item/public_token/exchange` **inside Rust**, writes `access_token` directly to `SecretStore`, and records the Item. Tokens never cross the IPC boundary to JavaScript.
   - The `byokbudget://plaid-linked` value passed as `hosted_link.completion_redirect_uri` is only a convenience return hint. Correctness never depends on custom-scheme deep links (no deep-link plugin is needed).
6. **Account Mapping modal** (`Select which accounts to include in this budget`) opens for each newly linked Item. For each Plaid account (name, mask `••0000`, type, balance) choose:
   - Action: **`Create new local account`**, **`Link to existing account`** (link this bank feed to an account already in your budget — **use this to avoid duplicate accounts** when mapping onto existing history), or **`Ignore (skip transactions)`**.
   - Account type (for new accounts): `Checking`, `Savings`, `Cash`, `Credit card`, `Other asset`, `Loan` (`Loan` accounts are off-budget in v1).
   - Tracking mode: **`On-budget (envelope tracked)`** (`budget`), **`Off-budget tracking`** (`off_budget`), or **`Ignored`** (`ignored`).
   - Duplicate warnings appear when `(institution, mask, type/subtype)` or balance matches an existing account. Click **Confirm mapping & start sync** to create the links and start initial `/transactions/sync`.
7. **Initial historical sync takes time.** Plaid fetches recent and historical transactions from the bank asynchronously. Until `transactions_update_status` reaches `HISTORICAL_UPDATE_COMPLETE`, early `/transactions/sync` pages may return empty arrays with `NOT_READY` — the UI shows a subtle syncing indicator. Don't panic at an empty first pull; later scheduled or manual syncs continue pulling.

### Sync cadence: app polling vs. bank refresh

Two different clocks are involved:

1. **How often Plaid pulls from your bank:** Plaid checks institutions for new data roughly **1–4 times per day** (institution-dependent). No setting in byok-budget can make a bank post intraday transactions faster.
2. **How often byok-budget syncs from Plaid (`/transactions/sync`):**
   - On app launch (scheduler initial delay ~3 seconds) when `auto_sync_enabled` is on.
   - On a background scheduler tick every 60 seconds that syncs Items whose last sync is older than **`sync_interval_minutes`** (configurable in the Plaid card, **minimum 15 minutes**). Fresh databases default to **60 minutes** in the initial schema migration (some early design docs mention 240 minutes — check and adjust the interval field in the Plaid card to your preference, e.g. 60–240 minutes). Disable `auto_sync_enabled` to turn scheduled auto-sync off.
   - Whenever you click **`Sync all now`** or **`Sync`** on a specific Item (or the tray menu / command palette sync command).

**`Sync` / `Sync now` vs. `Force refresh from bank`:**

- **Sync / Sync now** calls **`/transactions/sync`** using the Item's saved cursor — this only downloads changes Plaid has already fetched. It is cheap/normal and never triggers bank pulls or per-refresh charges.
- **`Force refresh from bank`** calls **`/transactions/refresh`**, asking Plaid to pull directly from your bank outside its normal 1–4×/day schedule. It is **never called on a timer**: clicking the button opens a fee warning modal, and only clicking **`Force refresh (I understand fees)`** executes it. Depending on your Plaid plan, forced refreshes may incur additional per-refresh fees.

**Cursor safety:** all pages of a `/transactions/sync` batch and the new cursor are committed in **one SQLite transaction**. If a multi-page pull fails or Plaid returns `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`, uncommitted pages are discarded and the next run restarts from the **original starting cursor** — a cursor is never advanced without its transactions.

### How bank changes reach your ledger

- **Added transactions:** converted to integer cents with Plaid's sign flipped; matched to your local account via `plaid_account_id` (accounts mapped to `Ignore` or left unmapped have their cursor advanced without inserting budget rows). Pending rows are matched to their posted successors via `pending_transaction_id` and **updated in place**, carrying over your category, custom memo, tags, and splits. Soft collisions with manual cash entries (same amount within ±3 days) are flagged `needs_review` rather than auto-deleted. Clean `merchant_name` is preferred for payee, while raw bank text is retained.
- **Modified transactions:** Plaid updates bank-owned fields (date, amount, raw description, PFC hints) **only if you haven't manually edited them** (`user_edited_fields_json` protects your chosen category, custom payee/memo, and manual splits). If Plaid changes the amount of a split transaction or touches a reconciled row, it flags `needs_review` rather than silently corrupting your data. Plaid never marks anything `is_reconciled = 1` — statement reconciliation is always yours.
- **`removed` transactions (tombstones):** Plaid sometimes reports `removed` for pending rows that posted under a new ID or for bank-deleted entries. Rows with user edits, splits, or reconciliation are never hard-deleted silently. Other bank-removed rows are tombstoned (`source_deleted_at` set) and listed in a dismissible banner on **Banks & Sync**:
  - Title: **`Bank removed N transaction(s) — review required`** (hidden from budget math until decided).
  - Per row: **`Keep`** (restores to ledger) or **`Confirm remove`**; bulk buttons **`Keep all`** / **`Remove all`**.
  - `Confirm remove` runs inside a `change_batches` batch so **Undo** restores removed rows.

### `needs_reauth`, Update Mode and consent expiry

Because byok-budget is a desktop app with no public webhook server, it detects problems by polling `/item/get` during sync:

- **`ITEM_LOGIN_REQUIRED` → status `needs_reauth`** (including `OAUTH_CONSENT_EXPIRED` and `OAUTH_USER_REVOKED`):
  - An amber banner appears on **Banks & Sync**: `<Institution> needs re-authentication`, with the primary button **`Reconnect (Update Mode)`** (and `Reconnect <Institution>` in the banner).
  - Your last known balances and transactions remain visible and usable in your budget.
- **Why Update Mode matters — never Disconnect and fresh-link for re-auth:**
  - A fresh link creates a **brand-new Plaid `item_id`** and new Plaid `account_id`s, duplicating bank links and risking duplicate transaction streams. Worse, **Chase limits concurrent Items / can invalidate existing Items** on fresh link with different account selections, and **Charles Schwab allows only one active OAuth Item per user per app** (a fresh link invalidates the old one).
  - **Update Mode** creates a Hosted Link token using the **existing `access_token`** read from the keychain (`products` omitted per Plaid Update Mode rules), opens it in your browser, and polls `/link/token/get` the same way.
  - On completion, Rust does **not** exchange a new `public_token` — it marks the Item `active`, refreshes `/item/get`, and runs `/transactions/sync` from its **existing saved cursor**. You get a message: "Bank re-authenticated. Item is active and syncing from its saved cursor." (Even if you lose the stored `access_token`, e.g. after restoring a backup onto a new machine and never fresh-linking, Update Mode requires a token in the keychain — on a machine that lacks the token, use the guided fresh-link flow below.)
- **14-day OAuth consent expiry:** when `consent_expiration_time` is within **14 days** (and the Item is not already `needs_reauth`), an amber banner shows `<Institution>: bank consent expires in N day(s). Reconnect soon to avoid interruption.` with **`Renew consent`**, which runs Update Mode. If you enable OS notifications, consent expiry within 14 days also triggers a notification.
- **Other errors:** `ACCESS_NOT_GRANTED` (reduced consent scope) offers Update Mode to re-grant permissions; `INSTITUTION_ERROR` / `INSTITUTION_NOT_RESPONDING` / `PRODUCT_NOT_READY` are treated as transient with backoff and only warn after **3 consecutive errors**; `RATE_LIMIT_EXCEEDED` honors `Retry-After` / exponential backoff.

### Disconnecting an Item cleanly

Click **`Disconnect`** on the Item card to open `Disconnect <Institution>?`. Choose one of two radio options:

- **`Keep local transaction history`** (`keep_history`, default) — accounts stay in your budget with all imported and manual transactions intact; bank link is unlinked.
- **`Also delete imported Plaid transactions`** (`delete_imported_history`) — deletes rows with `source = Plaid` from this Item (manual entries are kept). **Recorded as an undoable batch** — use Undo in budget/transaction history to restore them.

Both options call **`/item/remove`** on Plaid on a best-effort basis (still proceeds locally even if the token was already revoked offline), **delete the `access_token` from the keychain**, and mark the Item removed locally.

> **Clean exit tip:** before decommissioning an old computer or moving your setup to a new machine, either keep syncing on one machine only or Disconnect Plaid Items cleanly and Quit the app so the old installation does not keep running background syncs with a still-valid keychain token.

### SimpleFIN bank sync (no developer account needed)

If you do not want to create a Plaid developer team, **Banks → SimpleFIN Bank Sync** offers an alternative read-only sync path over the open SimpleFIN protocol:

- Subscribe to [SimpleFIN Bridge](https://beta-bridge.simplefin.org/) yourself, connect your banks there, and generate a **setup token** (single-use).
- Paste the setup token into the SimpleFIN card and click **`Connect with SimpleFIN`**. Rust claims the token, receives the Access URL, and stores it only in the OS keychain / encrypted vault — never in SQLite or the webview. Use the mapping modal to **link** each SimpleFIN account to an existing local account, **create** a new one, or **ignore** it.
- Sync runs on a scheduler (default every **24 hours**, minimum **60 minutes**; pending transactions are off by default) or manually with **`Sync`**. The connection card shows `needs_reauth` if the Access URL stops working; paste a fresh setup token to **Reconnect**. **`Disconnect`** offers the same `keep_history` vs. undoable `delete_imported_history` choices as Plaid, but SimpleFIN has no remote-revoke API — revoke in the SimpleFIN Bridge dashboard too.
- Full details (security model, config defaults, rate limits, limitations): **[SimpleFIN bank sync](SIMPLEFIN.md)**.

---

## 8. AI / BYOK setup, privacy & features

AI is **a required, core, always-on feature**. You must activate a working API key, subscription OAuth token, or local model endpoint to unlock the app, and neither the AI master switch nor categorization can be turned off. Database migrations and SQLite triggers force `enabled = 1` and `categorize_enabled = 1`, `aiUpdateSettings` rejects `enabled: false` / `categorizeEnabled: false` patches with a `validation_error`, and `ai_disabled` is no longer emitted. Local deterministic accounting still runs offline if your provider's network is unreachable after activation.

### AI Settings status and cost cap

In **AI Settings → Core AI and budget cap**:

- **`AI always on` / `Categorization active` badges** (replacing the old master/categorization checkboxes) — AI and AI categorization are permanently enabled.
- **`Local-only mode`** (`localOnlyMode`, default **off**) — restricts AI calls to loopback/local endpoints so no transaction data can be sent to cloud LLM providers. (With Local-only mode on, route all tasks to local providers — unrouted or cloud-routed AI Review runs remain blocked with an explanation.)
- **Monthly cost cap:** **`Monthly cost cap (USD)`** defaults to **$5.00/month** (`monthlyCostCapMicros = 5_000_000`) for **non-local** providers. Click **Save monthly cost cap** after editing; leaving the field **empty** explicitly clears the cap (`"Monthly cost cap cleared (no cap)."`), so only do that intentionally. **Loopback/local models are exempt** from the cost cap. A progress bar shows **Month non-local spend** against the cap, and a **`Model pricing`** table lets you edit USD input/output prices per 1M tokens (used for estimates and cap accounting). **Recent AI usage** lists the last 50 calls with model, task, tokens, estimated cost, duration, and status. When the cap is reached, cloud AI calls stop with a clear banner until you raise/clear the cap, switch to local models, or wait for next month.

### Provider setup and recommended settings

In **AI Settings → Providers**, choose kind **`OpenAI`**, **`Anthropic`**, or **`OpenAI-compatible (local/custom)`**, give it a name and base URL, pick **Credential type** (`API key` or `Subscription OAuth token`), enter the Context window and secret (stored in the OS keychain; only `last4` returned after saving), check **`Allow private network (LAN endpoints)`** only if connecting to a non-loopback machine on your LAN, and click **Add provider** (`Save provider` when editing). Each provider card has:
- **Test Connection** — probes reachability, structured output, tools, and latency without changing activation.
- **Verify & activate AI** — saves a typed key/token if entered, runs the live inference + structured-output check, and sets the verified credential fingerprint for workspace access.
- **Subscription Terms of Service disclaimer & checkbox** — required before browser sign-in, importing a CLI subscription login, or activating a `Subscription OAuth` provider. You are responsible for your subscription's TOS; byok-budget accepts no liability for negative effects (account restrictions, suspension, etc.).
- **Sign in with Claude (browser)** / **Sign in with ChatGPT (browser)** — opens an isolated Tauri sign-in window (`on_navigation` interception, PKCE S256) and completes OAuth Authorization Code flow inside Rust:
  - **Claude Pro/Max:** `https://claude.ai/oauth/authorize` (client `9d1c250a-e61b-44d9-88ed-5944d1962f5e`, scope `org:create_api_key user:profile user:inference user:sessions:claude_code user:mcp_servers user:file_upload`, `redirect_uri` `http://localhost:<port>/callback`) → JSON code exchange at `https://platform.claude.com/v1/oauth/token` including `state`.
  - **ChatGPT Plus/Pro:** `https://auth.openai.com/oauth/authorize` (client `app_EMoamEEZ73f0CkXaXp7hrann`, redirect `http://localhost:1455/auth/callback`, scopes `openid profile email offline_access api.connectors.read api.connectors.invoke`, `id_token_add_organizations=true`) → form-urlencoded code exchange at `https://auth.openai.com/oauth/token`. `chatgpt_account_id` is read from the `id_token`/`access_token` JWT claims and stored in `oauth_account_id` for the `ChatGPT-Account-ID` header.
  - Access and refresh tokens are written straight to the secret store and linked to auto-refresh; raw tokens never cross into JavaScript/webview IPC.
- **Import Claude Code login** / **Import Codex login** — imports an existing CLI login directly in Rust and saves the OAuth tokens straight into the secret store (they never cross into JavaScript/webview memory). Claude Code is read from macOS Keychain service `Claude Code-credentials` via `/usr/bin/security find-generic-password -w` on macOS (handles both plain UTF-8 and `0x`-hex output, with file fallback), or `$CLAUDE_CONFIG_DIR/.credentials.json` / `~/.claude/.credentials.json` on all platforms. Codex is read from `$CODEX_HOME/auth.json` or `~/.codex/auth.json` (`tokens.access_token`, `refresh_token`, `account_id`, JWT `exp`). Refresh tokens are stored under a separate keychain entry (`ai:<provider>:oauth_refresh`); byok-budget never modifies the CLI files themselves.
- **Auto-refresh status** — linked OAuth providers show an `Auto-refresh on` badge and renew their access token automatically via `POST https://platform.claude.com/v1/oauth/token` (client ID `9d1c250a-e61b-44d9-88ed-5944d1962f5e`, JSON body, `anthropic-beta: oauth-2025-04-20` header) or `POST https://auth.openai.com/oauth/token` (client ID `app_EMoamEEZ73f0CkXaXp7hrann`, JSON body). Refreshes run proactively within 5 minutes of expiry (plus a background check every 60s), serialize refresh-token rotations, persist new refresh tokens first, and update the activation fingerprint automatically. Expired tokens imported with a valid refresh token refresh immediately on import. Terminal `invalid_grant`/revoked errors show `Session expired — re-import login` and lock AI until re-imported and verified; transient errors (network, 429, 5xx) are ignored without discarding your token. Claude OAuth tokens run inference on the Anthropic Messages endpoint (`https://api.anthropic.com/v1/messages`) with Claude Code's required identity block and OAuth beta headers. ChatGPT/Codex OAuth tokens run inference on OpenAI's Codex Responses backend (`POST https://chatgpt.com/backend-api/codex/responses`, SSE streaming, `store: false`, `originator: codex_cli_rs`, `version: 0.180.0` header — not `api.openai.com/v1/chat/completions`), which byok-budget's gateway selects automatically whenever `kind === 'openai'` and `authMode === 'oauth'`. Codex model slugs are gated on account catalog and client `version` (default `gpt-6-luna`); models are listed from `GET .../codex/models?client_version=...` on probe.
- **Clear API key** — removes the stored credential and its refresh token/auto-refresh metadata; doing so immediately revokes AI readiness and locks the workspace behind the Activation Gate. Manually saving a new API key also unlinks auto-refresh so an old session cannot overwrite your key.

OAuth (`authMode: 'oauth'`) requests send `Authorization: Bearer <token>` (with Anthropic sending `anthropic-version: 2023-06-01` and `anthropic-beta: oauth-2025-04-20` instead of `x-api-key`). Note that subscription OAuth tokens are intended for your own subscription access — check your provider's terms of service, and note they can expire sooner than API keys.

| Provider | Base URL | Model & API key | Notes |
|---|---|---|---|
| **Ollama** (local, free) | `http://127.0.0.1:11434/v1` (OpenAI-compatible) | Pull `llama3.1:8b` (also good: `qwen2.5:7b` or larger like `14b` — larger models follow JSON schemas and tool calls more reliably). No API key needed for local Ollama. | Linux install: `curl -fsSL https://ollama.com/install.sh \| sh`. macOS/Windows download: <https://ollama.com/download>. Run `ollama serve` (or start the Ollama desktop app). |
| **LM Studio** (local) | `http://127.0.0.1:1234/v1` | Load a chat/instruct model in LM Studio that supports JSON/tool use. | In LM Studio open the **Developer / Local Server** tab and **Start Server** on port `1234`. |
| **OpenAI** | `https://api.openai.com/v1` | API key from platform.openai.com; model `gpt-4o-mini` (or `gpt-4.1-mini` — both in default price table). | Fast, reliable structured output and tools. |
| **Anthropic** | `https://api.anthropic.com` | API key from console.anthropic.com; enter a current Claude model ID supported by your account (use Test Connection / probe to verify or discover models). | Native Anthropic adapter (not `/v1` OpenAI path). |
| **OpenRouter / custom OpenAI-compatible** | `https://openrouter.ai/api/v1` (for OpenRouter) | OpenRouter API key + a model ID such as an OpenAI/Anthropic/Qwen model slug. | Provider kind: `OpenAI-compatible (local/custom)`. For LAN servers check `Allow private network (LAN endpoints)`. |

**Ollama context window tip (important for local reliability):**
Ollama's default context length may be smaller than your model supports and can **silently truncate long prompts**, causing malformed JSON or missed schema fields. Set `OLLAMA_CONTEXT_LENGTH` explicitly before starting Ollama — e.g. `OLLAMA_CONTEXT_LENGTH=8192` (or `32768` if you have RAM/VRAM headroom):

```bash
OLLAMA_CONTEXT_LENGTH=8192 ollama serve
# or after installing the service on Linux:
# sudo systemctl edit ollama  ->  Environment="OLLAMA_CONTEXT_LENGTH=8192"
```

Set the provider's **Context window** field in AI Settings to match (`8192` or `32768`). Larger context + an 8B+ model greatly improves structured-output and tool reliability.

**Structured output resilience:** the Rust inference gateway runs a fallback ladder (native JSON schema → JSON object mode → JSON extraction → a single repair retry) and caps local-model concurrency with a semaphore so interactive chat doesn't queue behind heavy jobs.

### Model routing

**AI Settings → Model routing** sets a default provider and model, with optional per-task overrides for the five routing tasks:

- `categorize` (categorization suggestions)
- `merchant_clean` (merchant/payee cleanup)
- `budget_plan` (AI Budget Plan drafting)
- `chat` (AI Chat assistant)
- `csv_map` (CSV column mapping assistance)

Activating a provider in the gate (or via **Verify & activate AI**) sets that provider/model as the default for all five tasks so everything works out of the box. You can then customize per-task overrides — for example a local Ollama model (or `gpt-4o-mini`) for `categorize` / `merchant_clean` and a stronger cloud model for `chat` / `budget_plan`.

### Privacy scopes and data egress

Configure per provider in **AI Settings → Privacy scopes & data egress**:

- **`Exclude accounts from AI context`**: check specific accounts whose transactions should never be included in AI context for that provider.
- **`Include real merchants`** (`include_real_merchants`, **default `false`**): when off, merchant names are pseudonymized into deterministic tokens such as `MERCHANT_017` (opaque hex-based `MERCHANT_…` identifiers in Rust) before leaving the process. Turn on only if you accept sending real merchant names to that provider.
- **`Include memos in categorization`** (`includeMemosCategorize`) and **`Include memos in AI Chat`** (`includeMemosChat`): independently control whether memo text is included in background categorization vs. chat (default for chat memos is off).
- **`Round amounts`** (`roundAmounts`): rounds amounts sent in prompts to reduce exact-figure fingerprinting.

**Automatic Rust redaction (runs in the Rust core, not the model):**
- Email addresses → `[REDACTED_EMAIL]`
- Phone numbers (10+ digits with separators) → `[REDACTED_PHONE]`
- Runs of **9 or more digits** (account/card numbers) → stripped/redacted
- Real account names replaced with generic aliases like **`Account A`**, **`Account B`** in structured contexts.

Click **`Data Egress Preview`** (opens the **Data Egress Preview** modal) to inspect an exact preview of the prompt/payload structure and what would be sent to the selected provider **before** you trust it with data. Security safeguards also wrap bank memos in untrusted-data delimiters, give background categorization **zero tools**, and require human clicks on all mutations.

### Inline feed suggestions and AI Review queue

Suggestions appear **directly in the transaction feed** as `AI suggests: <Category>` chips with **Accept** and **Dismiss** buttons, and in the **AI Review** modal (for bulk selection and auto-apply). Categorization is always enabled and runs automatically on new Plaid syncs and CSV imports once a credential is activated:

1. Ensure a provider with a saved credential is routed for `categorize` (automatic after activation). If `categorize` is unrouted, missing a credential, or blocked by Local-only mode, the Run button explains why (`ai-unrouted`, `ai-missing-credential`, or `ai-local-only-blocked`) — never because a master switch is off.
2. Run categorization from the feed **Categorize with AI** button, AI Review, or the command palette **Run AI categorization**. The gateway validates structured JSON against schemas and rejects hallucinated category IDs — invalid output produces **zero** ledger writes.
3. Review suggestions on **AI Review**:
   - Each row shows a **confidence** badge and suggested category, with an option to override the category per row.
   - Click **Accept** / **Reject** per row, or select multiple and click **Accept selected (N)** / **Reject selected** (rejected items are dismissed and excluded from future runs). Accepting can also optionally create a rule.
   - Header button **Undo last AI batch** reverts the last applied batch. Applied changes also appear in budget **Undo History** (AI-applied suggestions can be undone within the 7-day undo window — revert promptly after large runs).
4. **Opt-in auto-apply:** `Auto-apply high-confidence suggestions` is **off by default**. Enabling it auto-applies only suggestions at or above the **Auto-apply threshold** (default **`0.90`** = 90%). Suggestions below threshold still go to manual review.

### AI Budget Plan and AI Chat (propose, never auto-apply)

- **Budget Agent (chat panel)** (persistent right column on desktop, or the `Agent` modal on narrow screens / `AI Chat` palette item):
  - Streams responses via Tauri's `Channel` with a cap of **8 tool-call iterations** per turn and renders native UI cards (tables, bar/line charts, budget summaries) with clickable transaction drill-downs. A single user chat message is limited to **32,000 characters**. If a call fails with an auth/credential/routing error, the error alert includes an **Open AI Settings** button to fix your key/token.
  - The assistant has **read-only tools** only:
    `get_budget_summary`, `get_category_spending`, `search_transactions`, `get_upcoming_bills`, `get_savings_goals`, and `simulate_budget_change` (dry-run what-if calculations).
  - Any change it wants to make to your budget (recategorization, new rules, budget allocation changes) is emitted as a **proposal** rendered in an **Apply / Reject proposal card** (or diff table). Nothing writes to the ledger until you click **Apply**.
- **AI Budget Plan** (opened from the Budget modal, envelope summary card, or command palette **Open AI Budget Plan**):
  - Rust computes deterministic trailing **3–6 month aggregates** (median/mean, fixed vs. variable hints, income volatility, current cash available) → the LLM drafts target allocations with a written rationale → Rust runs a **deterministic zero-sum reconciliation pass** → you see an **editable diff table** → click **Apply**.
  - **Safety guarantees:** `ai_proposals` apply only if the budget's data revision hasn't changed since the proposal was generated (a stale revision check stops applying against outdated balances), Apply runs inside a `Recorder` `change_batches` transaction (so every AI mutation is **undoable** from budget Undo History), and all allocation floor checks (`RTA` and `Available` rules) still apply.

---

## 9. Goals, bills & reports

- **Goals & Bills** (feed goal strip, agent tracking, and `Goals & Bills` modal):
  - **Savings goals** are linked to envelope categories: **Funded = that envelope's Available**, with remaining amount, progress %, and monthly-needed math (same-month / overdue aware). Budget money into the envelope to fund the goal. Your **AI agent tracks goals** via `get_savings_goals` and proactive goal insight cards (overdue goals surface as warnings); you can also create, edit, and archive goals in the Goals & Bills modal.
  - **Recurring bills**: deterministic local recurring bill/subscription detector on your local transactions (`get_recurring_bills`), switchable between **Next 30 days** and **Next 60 days**. Optional Plaid `/transactions/recurring/get` enrichment (`use_plaid_recurring`) is **off by default** — check pay-as-you-go Plaid pricing before enabling it.
- **Reports** (`Reports` header button modal): **Cash flow** and **Spending by category** summaries computed from your local ledger.

---

## 10. Backups, exports, moving computers & demo data

All controls are in **Settings**:

### `Export & full JSON round-trip`

Exports the **active** budget to paths you type or pick via **Browse…**:

| Row | Button | What it exports |
|---|---|---|
| Transactions CSV (splits on one row with Split + details) | **Export transactions** | Human-readable transactions CSV |
| Budget allocations CSV | **Export allocations** | Monthly envelope allocations |
| Categories CSV | **Export categories** | Category list |
| Full budget JSON (format_version 1, no secrets) | **Export full JSON** | Complete machine-readable snapshot of one budget |

CSV exports neutralize spreadsheet formula injection on text columns (payee, memo, account, category, notes, etc.): cells beginning with `=`, `+`, `-`, `@`, tab, or CR (or whitespace followed by those characters) are prefixed with `'` so spreadsheet apps open them as literal text. Numeric amount cells are never prefixed.

**Importing full JSON (`Import full JSON as a new budget`):**
1. Enter the `.json` path → click **Preview**.
2. Review the summary (budget name, currency, account/category/transaction/split/rule counts), edit **New budget name** (defaults to `<source name> (Restored)`), and click **Import as new budget**.
3. Import **always creates a brand-new budget with remapped internal IDs** — it never merges into or overwrites an existing budget.
4. **Secrets are never in JSON exports.** OS keychain secrets and Plaid `access_token`s are excluded, so imported Plaid account links have no local tokens and require re-linking before syncing. JSON backup files are limited to **128 MiB** on import.

### `Backup & restore` (encrypted whole-database backups)

- Format: **`BBKP0001`**, encrypted with **Argon2id + AES-256-GCM**. Backups include **every budget** in the database and **never contain keyring secrets** (no Plaid `access_token`s, Plaid `secret`, or AI API keys). Files are written atomically with `0600` permissions. Encrypted backup files are capped at **512 MiB** (create, inspect, and restore).

**Create an encrypted backup:**
1. Choose a **Backup file path (.bbkp)** (default filename `byok-budget-backup.bbkp`).
2. Enter a **Passphrase (at least 12 characters)** — the counter shows `N/12 minimum characters`.
3. Click **Create encrypted backup**.
4. **Store the passphrase safely — it cannot be recovered.** Without it the `.bbkp` file is unrecoverable ciphertext.

**Restore from an encrypted backup:**
1. Choose the `.bbkp` file (**Browse…**) and enter its **Backup passphrase**.
2. Click **Inspect backup** — verifies decryption and displays budget count/names, `Schema v…` badge, accounts/transactions/categories counts, earliest and latest transaction dates, and creation date. (Inspecting first without modifying anything is great for testing backup integrity!)
3. Read the amber warning: **restore replaces the entire current database** (all budgets on disk are replaced by the backup's contents).
4. Check **"I understand and want to replace the current database with this backup"** and click **Restore backup (replace current database)**.
5. Before replacing anything, Rust writes a **pre-restore safety snapshot** to the `backups/` folder next to the database (`pre-restore-<timestamp>.sqlite`, `0600` permissions) and reports its path in the success message. If a restore wasn't what you meant, you can restore that snapshot or restore your latest `.bbkp` backup.

### `Demo data (synthetic)`

- **Load demo budget** — creates a six-month synthetic budget with checking, savings, a linked credit card, transfers, Costco splits, and seeded overspending. It appears with a **`DEMO DATA`** badge in the header.
- **Remove demo budgets** — deletes **only** budgets flagged as demo data. Personal and other budgets are never touched.

### Moving to a new computer (read the Plaid Item warnings!)

**Recommended steps:**
1. On the old computer, create a **`.bbkp` encrypted backup** (Settings → Backup & restore), and/or export **Full budget JSON** per budget. Save the passphrase separately.
2. Install byok-budget on the new computer (verify checksums and follow first-launch steps).
3. On the new computer, restore the `.bbkp` backup (or import JSON files, remembering each JSON import creates a separate new budget).
4. **Re-enter secrets:** go to **AI Settings** and re-save AI provider API keys; go to **Settings / Banks & Sync** and re-enter Plaid `client_id` + `secret` and click **Save credentials**. None of these secrets travel in backups.
5. **Plaid banks must be re-linked (fresh Items) on the new computer** because `access_token`s did not move in the backup.

**Candid Plaid re-linking warnings (important!):**
- Re-linking via **Connect a bank** exchanges a new `public_token` and creates **new Plaid `item_id`s**. This is **different** from reconnecting on the *same* computer where `access_token`s are still in the keychain (which uses Update Mode and creates no new Items).
- **Institution Item limits and multiple-Item invalidation:**
  - **Charles Schwab** allows **one active OAuth Item per user per app** — creating a new Plaid Item on the new computer **invalidates the old Item** on your old computer.
  - **Chase** can invalidate existing Items if a new link is made with a different account selection, and institutions enforce concurrent-Item / rate limits that repeated fresh linking can trip.
- **Avoid duplicate accounts and transactions:** when the fresh link completes and the **Account Mapping modal** opens, choose **`Link to existing account`** and point each bank account at the account already restored from your backup (not `Create new local account`). The first cursor sync of the new Item dedupes against existing external IDs/date/amount checks, and your local history is preserved. Review any `needs_review` possible-duplicate flags.
- **Safer alternatives to re-linking immediately:**
  - **Keep the old machine running** as the Plaid-connected budget machine (or keep working on the machine where Items are already linked), or
  - On the **old computer**, click **Disconnect** (choose **Keep local transaction history** if you want clean unlinked accounts, then restore a fresh backup after disconnecting, or restore and map carefully) and **Quit** the app completely so it stops syncing with the old `access_token`. Plaid `/item/remove` revokes the old Item on Plaid's side (for OAuth institutions that revoke on `/item/remove`), reducing the risk of two live tokens fighting over OAuth consent.
  - CSV import always remains a zero-Item, zero-billing alternative on a new machine.

---

## 11. System tray, background sync, notifications & updates

### Opt-in system tray and background sync

By default **closing the window quits the app**, and scheduled sync stops.

In **Settings**, enable **`Keep syncing in background (close button minimizes to system tray)`** (flag `minimize_to_tray_on_close`, **default OFF**):

- With the toggle ON, clicking the window's close button hides the main window to the **system tray** instead of quitting.
- Tray menu items:
  - **`Show byok-budget`** — restores and focuses the main window.
  - **`Sync banks now`** — runs Plaid sync immediately from the tray.
  - **`Quit`** — exits the application completely.
- **Scheduled Plaid sync runs while the app or its minimized tray is running.** It is **not** an OS background daemon/service: after you click **Quit** (or log out / shut down), background sync stops until you open byok-budget again.
- On bare Linux desktop sessions without a StatusNotifier/system-tray host, tray creation can fail. The app **logs a warning and keeps running normally** — it does not crash.

### Opt-in OS notifications

In **Settings**, enable the **notifications toggle** (`notifications_enabled`, **default OFF**):

- Enabling calls Rust `request_notification_permission()` and displays **`Permission granted`** or **`Permission denied — check OS notification settings`** (if denied, grant notification access to `byok-budget` in your OS settings and toggle again).
- Rust sends OS notifications for:
  1. A Plaid Item transitioning to **`needs_reauth`** (bank login/re-auth required).
  2. Plaid OAuth consent expiring within **14 days**.
- Notifications are **deduplicated to at most once per Item per day per issue** — a bank needing re-auth won't spam you on every scheduler tick. Routine syncs and categorization do not send OS notifications.

### Updates and About card (Settings)

In **Settings → Updates** (About card):

- Shows the running app version (**`1.0.0`**).
- Click **`Check for updates`**:
  - If none is available: shows **`You're up to date`**.
  - If an update exists: shows **`Version X available`** with release notes and a **`Download and restart`** button.
- Clicking **`Download and restart`** downloads the update bundle from GitHub Releases, **verifies its minisign `.sig` signature against the pinned public key in the app**, shows a **progress bar** (fed by `updater-progress` events reporting `downloaded` and `contentLength` / `content_length` bytes), and restarts into the new version.
- **Updates never download or install automatically.** Explicit user click on `Download and restart` is always required.
- **Opt-in update checking (`auto_check_updates` checkbox):** when enabled, byok-budget runs one **silent check once after startup**. If an update is found, it shows only a small dismissible **`Update available`** pill in the header that links to Settings — it **never downloads or installs** without your click. Default behavior when unchecked: checks happen only when you click `Check for updates` (or Help → Check for Updates…).
- **Endpoint & release channel:** the updater checks `https://github.com/colorlesspilgrimage/byok-budget/releases/latest/download/latest.json`. Because release candidates (`-` in tag, e.g. `v1.0.0-rc.1`) are published with `--prerelease --latest=false`, the automatic updater serves **stable releases only**. If you are testing a release candidate and want updates, download the next build manually from the GitHub Releases page.
- **Windows:** NSIS updates use `installMode: "passive"` (a small progress dialog rather than an interactive wizard).
- **Linux AppImage only:** on Linux the updater updates **AppImage** installs only. **`.deb` installs are not auto-updated** — when you see `Version X available` (or on a schedule) download and install the new `.deb` with `sudo apt install ./byok-budget_*.deb`.
- **Unsigned build caveat:** even after a signature-verified update, macOS Gatekeeper may still show a first-launch warning for the new version because the bundle is not signed with an Apple Developer ID certificate. Follow the macOS right-click → Open (or `xattr -cr`) steps above. The updater's minisign signature proves the update bytes came from the holder of the project's Tauri signing key.

---

## 12. Privacy & security model (and honest limits)

What byok-budget protects against:

- **Casual inspection of disk files:** API keys, Plaid `secret`, and `access_token`s live in the OS keychain (or Argon2id/AES-256-GCM `secrets.enc`), never in `budget.db` or plain config files. Backups and JSON exports omit secrets.
- **Network middlemen and telemetry:** byok-budget has **no middleman server, no analytics/telemetry backend, and no Plaid token broker**. Outbound connections are only to services you configure or invoke:
  - Plaid API endpoints (`sandbox.plaid.com` / `production.plaid.com`) when you use Plaid features.
  - Your configured AI provider endpoints when AI is enabled and used (local loopback when using Ollama/LM Studio).
  - GitHub Releases when checking for or downloading updates (only on explicit check unless you opt in to `auto_check_updates`, and only download when you click).
- **Webview XSS / CSP:** strict Tauri Content Security Policy with no remote scripts and no `unsafe-inline` scripts; React escaping; narrow allowlisted IPC command surface with validation; no generic SQL/HTTP bridge; external URL opening restricted to allowlisted `https://` URLs (`plaid.com` / `*.plaid.com` for Plaid links).
- **Prompt injection and AI data leakage:** local-only mode; monthly cost caps; credential-fingerprinted activation gate; per-provider account exclusions, merchant pseudonymization, memo/amount scopes; Rust PII redaction and Data Egress Preview; untrusted-data delimiters in prompts; zero tools on background categorization; read-only tools in chat; human click + revision check on every mutation.

**Honest limitations in v1:**

- **The live SQLite database is not SQLCipher-encrypted at rest.** It is protected by OS user permissions (`0600` on Unix) and your operating system's account isolation and full-disk encryption (FileVault on macOS, BitLocker/Device Encryption on Windows, LUKS on Linux). Encrypted `.bbkp` backups **are** passphrase-encrypted — keep your DB in a disk-encrypted user account.
- **Same-user malware can reach unlocked secrets.** Malware already running under your OS user account could call the unlocked OS keychain or read process memory. v1 relies on OS account isolation; there is no separate app-lock passphrase in v1. Keep your OS patched and full-disk encryption enabled.

---

## 13. Troubleshooting matrix

| # | Scenario / symptom | Why it happens | Exact fix |
|---|---|---|---|
| 1 | **Linux: Settings says Secret backend = "Encrypted file" and `Unlock encrypted secret vault` keeps appearing** | No Secret Service provider (GNOME Keyring / KWallet) is running on D-Bus, so the keychain probe failed and the app switched to `secrets.enc`. | Enter your vault passphrase in **Settings → Unlock encrypted secret vault** (`Vault passphrase` → **Unlock**). To use the OS keychain instead, install and start a Secret Service daemon (e.g. `gnome-keyring-daemon --start --components=secrets` in your session autostart) and restart byok-budget — entries stored in `secrets.enc` remain in `secrets.enc` and must be re-entered into the keychain. |
| 2 | **Linux: forgot `secrets.enc` vault passphrase** | Argon2id-derived keys with AES-256-GCM have no recovery mechanism — the passphrase cannot be retrieved or brute-forced realistically. | Resetting loses **all secrets stored in that vault** (`secrets.enc`) unrecoverably (AI keys, Plaid `secret`, Plaid `access_token`s). Your SQLite budgets stay intact. Close byok-budget completely, move/delete `secrets.enc` from the app data/config directory (back it up first if you want to keep trying passphrases), restart the app, and set a new passphrase in the unlock prompt. Then re-enter AI API keys and Plaid `secret`, and **re-link Plaid banks** (or map carefully as new Items). |
| 3 | **Plaid shows `ITEM_LOGIN_REQUIRED` / `needs_reauth` banner (`<Bank> needs re-authentication`)** | Bank session expired or OAuth consent was revoked/expired. | Click **`Reconnect (Update Mode)`** (or `Reconnect <Bank>` in the banner) and finish sign-in in the browser. **Do not click Disconnect and re-link with Connect a bank** — Update Mode reuses the existing `access_token` and cursor and keeps the same Plaid Item; fresh-linking creates a duplicate Item and can trip Chase/Schwab limits. |
| 4 | **Hosted Link browser window didn't open, or I closed the tab by accident** | OS didn't launch default browser, popup/tab closed, or browser opened in another profile. | On the **`Hosted Link in your browser`** card click **`Open link again`**, or click **`Copy link`** and paste the URL manually into your preferred browser. Then click **`Check now`** or wait ~2 seconds for auto-poll. Hosted Link URLs expire after ~30 minutes (`url_lifetime_seconds: 1800`); if expired, click `Cancel session` and click `Connect a bank` to start a fresh link session. |
| 5 | **Confused about Plaid Dashboard `redirect_uri` allowlist / OAuth redirect settings (or think you must allowlist `byokbudget://` or `http://localhost`)** | Standard embedded Link SDK OAuth instructions mention `redirect_uri` allowlisting — **not applicable here**. | byok-budget uses **Hosted Link** in your system browser with **session polling (`/link/token/get`)**, not Link web SDK redirects. The app **does not send a top-level OAuth `redirect_uri`** and **does not require any URL allowlisted in Plaid Dashboard** for OAuth. Plaid hosts OAuth redirects itself on `https://secure.plaid.com`. Do **not** set `tauri://localhost` or `http://localhost` as a redirect URI (custom schemes are unsupported as OAuth `redirect_uri` and HTTP localhost is Sandbox-only). The `byokbudget://plaid-linked` `completion_redirect_uri` is an optional convenience hint only; you never need deep-link registration for sync to complete. |
| 6 | **Duplicate Plaid Items / duplicate bank accounts, or Schwab/Chase connection suddenly stopped after linking elsewhere** | Same bank credentials linked via `Connect a bank` more than once creates separate `item_id`s; Schwab allows one OAuth Item per user per app (new link invalidates old), and Chase can invalidate existing Items on fresh link with different account selections. | Keep **one Item per institution**. Use **`Reconnect (Update Mode)`** for future re-auth. If duplicates already exist on **Banks & Sync**: verify which Item is `active` and linked to your desired accounts (use `Map accounts` → **`Link to existing account`** to consolidate onto one set of local accounts), then **`Disconnect`** the redundant Item choosing `Keep local transaction history` (or `Also delete imported Plaid transactions` on the *newly duplicated* stream only after confirming which rows it imported — deletion is undoable). Check institution masks/types so you never run two Plaid Items into the same budget category stream. |
| 7 | **AI categorization fails with schema / JSON parse / invalid category errors on Ollama or LM Studio** | Small local model or prompt truncation (default Ollama context window too small) breaks structured output. | 1) Start Ollama with an explicit larger context: `OLLAMA_CONTEXT_LENGTH=8192 ollama serve` (or `32768`) and set the provider **Context window** to match (`8192`/`32768`). 2) Switch to `llama3.1:8b` or `qwen2.5:7b` (or a larger `14b` model — bigger models follow JSON schemas and tools much more reliably). 3) In AI Settings click **Test Connection** on the provider and check the **Reachable**, structured output, and tools badges — pick a model that reports structured output support. 4) Keep batches small and disable auto-apply while reviewing in AI Review. |
| 8 | **Local AI provider "unreachable" / connection refused on Probe** | Ollama server not running, LM Studio Local Server not started, wrong port, or non-loopback LAN address blocked by SSRF guard. | For Ollama: run `ollama serve` (or open the Ollama app) and verify `ollama list` shows your model (pull with `ollama pull llama3.1:8b`); base URL must be `http://127.0.0.1:11434/v1` (with `/v1` for OpenAI-compatible kind). For LM Studio: open Developer / Local Server and **Start Server** on port `1234`; base URL `http://127.0.0.1:1234/v1`. If connecting to another machine on your LAN instead of loopback, check **`Allow private network (LAN endpoints)`** on the provider and verify firewall rules. |
| 9 | **AI cost cap banner appears / background cloud AI calls stop running** | Estimated non-local monthly spend reached the monthly cost cap (default **$5/month**). Loopback models are exempt. | In **AI Settings → Core AI and budget cap**, raise **`Monthly cost cap (USD)`** and save (or switch **Model routing** for `categorize` / `merchant_clean` to a local Ollama or LM Studio model, which does not count against the cap). You can also leave the cap field empty and save to remove the cap entirely (only if you accept uncapped billing on your API key). Otherwise wait for the next calendar month's reset or switch routing to a local model — AI cannot be switched off. AI Settings card title is now **Core AI and budget cap**. Verify **Recent AI usage** and edit **`Model pricing`** rates if a custom provider's pricing was overestimated. |
| 10 | **"Budget out of balance" feeling / imported bank rows sit in Uncategorized / bank balance differs from budget** | Imported Plaid/CSV rows are **not** given budgeted money automatically — budgeting assigns *your cash* from Ready to Assign, it doesn't come from bank transactions. Uncategorized non-transfer on-budget rows are normalized into the built-in **`Uncategorized`** expense category so every dollar stays inside the equations. | 1) Categorize Uncategorized rows (Rules dry run/apply, bulk category edit, or AI Review). 2) Look at **Ready to Assign** and budget that cash into your envelopes (and into credit-card payment envelopes for statement/card balances — pre-existing CC opening debt needs explicit budgeting into the CC payment envelope). 3) If envelopes are overspent (negative Available), use Move Money to cover them or let your overspending policy handle month rollover (`subtract-from-next-month-to-budget` deducts from next month's RTA). 4) If local account balance ≠ bank balance, run **Reconcile** on Accounts against the statement ending balance to find uncleared/missing rows — Plaid's `plaid_balance_current_minor` is informational only. Master identity `RTA + Σ Available + Held = Cash` always holds. |
| 11 | **macOS Gatekeeper blocks app ("cannot be opened" / "damaged") or re-blocks after an in-app update** | No Apple Developer ID signature; macOS re-applies quarantine (`com.apple.quarantine`) to updated/replaced app bundles. | Verify SHA-256 checksum first. Right-click `byok-budget.app` → **Open** → **Open**, or **System Settings → Privacy & Security → Open Anyway**. If macOS still refuses (especially after an update), quit the app completely and run `xattr -cr /Applications/byok-budget.app` (adjust path if not in `/Applications`), then right-click → **Open**. Always install by copying the `.app` from the DMG into `/Applications` before running/updating. |
| 12 | **Windows SmartScreen blocks the installer or app ("Windows protected your PC")** | Installer is unsigned with an Authenticode certificate. | Verify SHA-256 hash against `SHA256SUMS.txt`, then click **More info** → **Run anyway**. Note that updates are still protected by Tauri minisign signatures; SmartScreen reputation warnings are separate from update integrity. |
| 13 | **App seems closed but sync still runs / clicking the icon doesn't show a window / can't find where it went** | **`Keep syncing in background (close button minimizes to system tray)`** is enabled, so closing the window hid it to the tray. | Look at the system tray / menu bar overflow and click the byok-budget icon → **`Show byok-budget`**. To exit completely (and stop scheduled sync), use tray **`Quit`** (or Help/File Quit / app menu Quit). To restore normal close-to-quit behavior, turn the Settings toggle off. Also note on bare Linux sessions without a tray host, the app logs a warning and keeps running in the background task list — close via taskbar or process manager. |
| 14 | **Linux AppImage fails to start (FUSE errors like `AppImages require FUSE to run` or `fuse: device not found`, or exits silently on minimal distros)** | AppImage runtime expects FUSE (`libfuse2`) which isn't mounted/installed, or file isn't executable. | Run `chmod +x` on the file, then start with extraction fallback: `./byok-budget*.AppImage --appimage-extract-and-run` or `APPIMAGE_EXTRACT_AND_RUN=1 ./byok-budget*.AppImage`. Alternatively install `libfuse2` (`libfuse2t64` on newer Ubuntu) or install the `.deb` package instead (`sudo apt install ./byok-budget*.deb` — remember `.deb` must be updated manually). |
| 15 | **Updater says "You're up to date" when you know an RC or newer release exists, or update check 404s** | Updater checks `/releases/latest/download/latest.json`, which intentionally ignores prerelease tags (`-` in tag) and is 404 before the first stable release has `latest.json` published. | RCs (`v1.0.0-rc.N`) never push to stable auto-update users by design. Download prerelease builds manually from <https://github.com/colorlesspilgrimage/byok-budget/releases>. After the first stable `v1.0.0` release, stable `latest.json` resolves normally. |
| 16 | **Linux AppImage works, but automatic update says up to date / never updates `.deb` install** | Tauri updater on Linux updates AppImage bundles only; `.deb` packages are outside updater scope. | Check **Settings → System health / installation** or run path: if you installed via `.deb` (`dpkg -l byok-budget`), download the new `.deb` from GitHub Releases and run `sudo apt install ./byok-budget_*.deb`. Switch to the AppImage if you want in-app updates. |
| 17 | **Plaid `Sync now` reports 0 added transactions right after linking a bank, or balance seems behind the bank's website** | Plaid's historical pull from the bank is still in progress (`NOT_READY` / initial update not complete), or Plaid only refreshes from the bank 1–4× per day. | Wait a few minutes and run **Sync** again (cursor sync is idempotent and resumes pagination from the saved cursor). Check that the account isn't set to `Ignore` in **Map accounts**. For urgent verification, click **`Force refresh from bank`** and confirm the fee warning (`Force refresh (I understand fees)`) to trigger `/transactions/refresh` on demand. |
| 18 | **Restored a backup or imported JSON and Plaid banks won't sync / AI providers have "No API key"** | By design, `.bbkp` backups and full JSON exports **exclude OS keychain secrets and Plaid `access_token`s** so backup files never leak credentials. | Re-enter AI API keys in **AI Settings** and re-save Plaid `client_id` + `secret` in **Settings / Banks & Sync**. On the *same* machine where keychain tokens still exist, Items resume once `secrets.enc`/keychain is unlocked. On a new machine without keychain tokens, re-link Plaid banks via Hosted Link and use **`Link to existing account`** in the mapping modal — read the [Moving to a new computer](#moving-to-a-new-computer-read-the-plaid-item-warnings) Item-limit warnings first. |
| 19 | **Window opens off-screen after unplugging a monitor, or wants wrong size on startup** | Saved geometry in `.window-state.json` references a monitor arrangement that no longer exists. | Fully **Quit** byok-budget (including tray Quit), delete `.window-state.json` from the app config directory (`%APPDATA%\com.byokbudget.app\` on Windows, `~/.config/com.byokbudget.app/` on Linux, `~/Library/Application Support/com.byokbudget.app/` on macOS), and relaunch. |
| 20 | **Can't edit or delete a transaction / "reconciled" error after a month-end check** | Finishing reconciliation locks all non-pending rows through the statement date (`is_reconciled = 1`) against amount/date/account edits and deletion. | If the edit is legitimate, run **`unreconcile`** on that account (logged as an undoable change batch), make the correction, and reconcile the statement again. For bank-imported modifications Plaid won't overwrite reconciled rows either — it flags them for your review. |

---

*For accounting proofs and golden test vectors see `docs/ACCOUNTING.md`. For Plaid protocol details see `docs/PLAID_DESKTOP.md` and `docs/archive/PLAID_SPIKE.md`. For maintainers building and signing releases, see `docs/RELEASE.md`.*
