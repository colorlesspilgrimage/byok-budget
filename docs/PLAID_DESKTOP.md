---
status: living
verified: 2026-12-29
---

# Plaid Desktop Integration Design

*Status: Implemented in M5 (December 27, 2026). This document began as the design baseline; sections 1–9 describe the design, and section 10 records what shipped, where implementation differs from early design notes, and which items remain pending live Plaid credential verification. See `docs/archive/PLAID_SPIKE.md` for exact live-test steps.*

---

## 1. Why Plaid on a local desktop app needs a specific design

Three Plaid constraints shape our architecture:

1. **Plaid `secret` cannot be shipped in a desktop binary.** Plaid authenticates API calls with `client_id` and `secret` fields in the **JSON POST body** (not HTTP headers). Anything embedded in a downloadable desktop binary can be extracted. Therefore **v1 uses Bring-Your-Own Plaid credentials**: each user creates a free Plaid developer team, enters their own `client_id` and `secret` in the app, and we store them in the OS keychain. Plaid calls go **directly from the user's machine to `production.plaid.com` or `sandbox.plaid.com`** — never through a byok-budget server.
2. **Production OAuth `redirect_uri` must be HTTPS.** Plaid's OAuth guide states:
   - Redirect URIs must use HTTPS; HTTP `localhost` redirect URIs are allowed **only in Sandbox**.
   - Custom URI schemes (e.g., `byokbudget://...`) are **not supported** as OAuth `redirect_uri` in any environment.
   - Webview integrations require **Link reinitialization at the redirect URI** after OAuth.
   - Desktop web pop-ups work without a redirect URI only when opening from a normal supported browser origin — not a reliable model inside `tauri://localhost` or `http://tauri.localhost` custom-protocol webviews.
3. **Link web SDK CSP and loading rules.** Plaid's Link web SDK must load directly from `https://cdn.plaid.com/link/v2/stable/link-initialize.js` and its documented CSP requires `'unsafe-inline'` scripts and `cdn.plaid.com` frames. Relaxing our desktop webview CSP for bank linking increases XSS risk in the same window that manages our budgets.

### Chosen solution: Plaid Hosted Link in the system browser + local polling

Use **Hosted Link** (`/link/token/create` with `hosted_link` object, returning `hosted_link_url`):
- Plaid hosts the entire Link UI — and bank OAuth redirects and reinitialization — on Plaid's own `https://secure.plaid.com/...` pages.
- Our app opens `hosted_link_url` in the **user's default system browser** (Safari/Chrome/Firefox/Edge). Browser OAuth pop-ups, bank passkeys, cookies, and MFA behave normally, and our webview CSP stays locked down.
- Our Rust core **polls `/link/token/get`** to retrieve session completion and `public_token` — no public webhook server, tunnel (ngrok), or inbound port required.
- Plaid docs explicitly note `/link/token/get` is the recommended way to obtain results when an integration does not use webhooks, and session `public_token` data remains available for **six hours** after completion.

*Trade-off noted candidly:* Plaid's docs prefer embedded SDKs over Hosted Link where SDKs are usable because embedded Link has lower friction. For a custom-protocol desktop webview, Hosted Link in the system browser is materially more reliable for bank OAuth and safer for secrets/CSP. We will revisit a loopback-hosted Link page for non-OAuth institutions or Sandbox developer convenience if desired, but Hosted Link is the single supported v1 path.

---

## 2. Plaid plans, pricing & compliance for users (document in onboarding UI)

From Plaid's billing docs and pricing support pages (re-verify before M5 release):

| Plan | Cost | Limits / notes for our users |
|---|---|---|
| **Sandbox** | Free | Unlimited test Items against fake institutions (e.g., First Platypus Bank) and `/sandbox/public_token/create`. `client_id` + Sandbox `secret`. No real bank data. |
| **Production — Trial** | Free | For new US/CA Plaid teams created on or after **April 15, 2026**: real production data for up to **10 Production Items**. Ideal default for an individual user budgeting their own household accounts (one Item = one institution login). |
| **Production — Pay-as-you-go** | Usage-based, no minimum spend or commitment | Per-item/per-product subscription billing (Transactions is typically billed per active Item per month; exact per-unit rates are shown in Plaid Dashboard during plan selection). Suitable once a user exceeds 10 Items or if Trial is unavailable to their team/region. |

### Compliance & OAuth notes to surface to users
- Users must accept Plaid's terms in the Plaid Dashboard and complete required app profile fields before Production access / OAuth for certain institutions.
- Plaid's OAuth guide states Trial plan users do **not** need to complete Compliance Center requirements until upgrading to a paid plan — and Chase/PNC Security Questionnaire / MSA gates exempt Trial plan users — **but** institution-specific rules and Production OAuth approval still apply and can change. Verify during M1/M5 spike with a real Trial team.
- App display name and company profile shown by Plaid to banks/users will be the **user's own Plaid team/app name** when using BYO Plaid credentials (e.g., their personal team name). We should give users a suggested display name ("byok-budget personal" or their own label) to enter in Plaid Dashboard.
- Certain institutions have extra behavior users should know about (from Plaid's OAuth guide):
  - **Chase:** OAuth users choose consent duration (6 months, 1 year, or "always" only if enabled); linking a new Item with different account selections can invalidate existing Chase Items. **Always use Update Mode for existing Items.**
  - **Capital One / PNC / others:** 1-year consent refresh; Capital One may redact descriptions and doesn't provide pending transactions on some setups. Show clear copy explaining why AI/rules may rely less on descriptions.
  - **Charles Schwab:** one active OAuth Item per user per app — a new link invalidates the old one. Reinforces Update Mode and duplicate-link prevention.

---

## 3. Credential & token storage model

| Secret | Where stored | Keychain account key |
|---|---|---|
| Plaid `client_id` | SQLite `plaid_settings` table (`client_id` is an identifier, not a high-value secret, though treat as private) | n/a |
| Plaid `secret` | OS keychain (`SecretStore`) | `plaid:<env>:client_secret` |
| Plaid `access_token` (one per Item) | OS keychain | `plaid:<env>:item:<item_id>:access_token` |
| `link_token` (short-lived) | Rust memory + SQLite `plaid_link_sessions` (`link_token` itself is a temporary session handle — store encrypted or only in memory if practical; it expires in ~30 min; keep out of logs) | n/a |

`plaid_items` table (non-secret metadata only):
- `item_id` TEXT PK
- `environment` TEXT (`sandbox` | `production`)
- `institution_id` TEXT, `institution_name` TEXT
- `status` TEXT (`active`, `needs_reauth`, `error`, `removed`)
- `consent_expiration_time` TEXT nullable (ISO-8601, refreshed from `/item/get`)
- `transactions_cursor` TEXT nullable (updated atomically with transaction writes)
- `last_sync_at` TEXT, `last_successful_update` TEXT, `last_error_code` TEXT nullable, `last_error_message` TEXT nullable (sanitized)

---

## 4. Connect flow (new Item)

```
User clicks "Connect a bank"
   │
   ▼
Rust: POST /link/token/create
  body: {
    client_id: <from plaid_settings>,
    secret: <from SecretStore in Rust — never logged or sent to webview>,
    client_name: <app display name from settings>,
    user: { client_user_id: <stable local UUID> },
    products: ["transactions"],
    country_codes: ["US", "CA"],
    language: "en",
    transactions: { days_requested: 365 },
    hosted_link: {
      url_lifetime_seconds: 1800,
      completion_redirect_uri: "byokbudget://plaid-linked"   // optional convenience only
    }
  }
  (Do NOT pass is_mobile_app: true; verify in M5 spike whether any Production OAuth
   institution requires top-level redirect_uri with Hosted Link non-mobile. If Plaid
   requires one, fallback is a tiny static HTTPS landing URL allowlisted in Dashboard —
   never tauri:// or http://localhost in Production.)
   │
   ▼  returns { link_token, hosted_link_url, expiration }
Rust: persist pending session (link_token, state='waiting', expires_at)
Rust: open hosted_link_url in default system browser (tauri-plugin-opener / open crate)
   │
   ▼
UI: shows "Complete sign-in in your browser" with:
    - live status indicator
    - "I've finished — check now" button (manual immediate poll)
    - "Cancel" button
   │
   ▼
Rust: tokio polling task -> POST /link/token/get { client_id, secret, link_token }
  every 2s for first 30s, then every 3s with jitter; also immediate poll on:
    - window focus event
    - optional byokbudget://plaid-linked deep-link arrival (tauri-plugin-deep-link)
  until:
    - link_sessions contains a session with finished_at != null AND
      results.item_add_results non-empty -> success
    - link session ended without item_add_results -> exited/cancelled (read events for reason)
    - token expiration (default 30 min) -> mark expired, offer "Start over"
   │
   ▼
For each public_token in item_add_results[].public_token:
  Rust: POST /item/public_token/exchange -> { access_token, item_id }
  Rust: read account metadata via /accounts/get (or from exchange/session metadata + /accounts/get)
  Rust: store access_token in OS keychain under plaid:<env>:item:<item_id>:access_token
  Rust: INSERT plaid_items row + create pending linked-account mapping rows
  NEVER send access_token or public_token to the frontend.
   │
   ▼
UI: "Select which accounts to include in this budget"
  - shows institution name, account name, mask, type/subtype, current balance
  - user toggles on-budget (budget envelope tracking) vs. off-budget tracking
  - duplicate warning if institution + mask + type matches an existing linked account
  - on confirm: insert/link local `accounts` rows (`plaid_account_id`, `plaid_item_id`) and start initial `/transactions/sync`
```

### Notes on deep-link scheme registration
In M5, `tauri-plugin-deep-link` is **not** included; `completion_redirect_uri: "byokbudget://plaid-linked"` is passed only as a convenience return hint in Hosted Link. Correctness relies entirely on timer/manual `/link/token/get` polling, which is unaffected by browsers dropping custom-scheme launches. (`completion_redirect_uri` with a custom scheme is explicitly supported by Hosted Link without Dashboard allowlisting; top-level OAuth `redirect_uri` rules are the restrictive ones.)

---

## 5. Cursor-based transaction sync (`/transactions/sync`)

Plaid checks institutions for new data roughly **1–4 times per day**. Our desktop client syncs:
- automatically on app launch (scheduler initial delay 3s, if `auto_sync_enabled` and configured),
- on a background scheduler tick every 60s that syncs due items based on `sync_interval_minutes` (default 240 minutes = 4h, configurable minimum 15 minutes, can disable via `auto_sync_enabled`),
- immediately when the user clicks **Sync now**.

`/transactions/refresh` (forces Plaid to pull fresh data from the bank, which may incur additional per-refresh billing depending on plan) is only called from an explicit **"Force refresh from bank"** button with a cost note — never on a timer.

### Atomic sync algorithm (critical correctness rule)
Plaid docs require that when paginating `has_more = true`, **if any page fails (e.g., `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION`), restart pagination from the original cursor for the first page of that update**, not from the last successful page's cursor. And we must never persist an advanced cursor without its corresponding transactions.

Per Item:
```rust
loop {
    let starting_cursor = db.get_item_cursor(item_id)?; // None on initial sync
    let mut cursor = starting_cursor.clone();
    let mut pages = Vec::new();
    let mut has_more = true;

    while has_more {
        let resp = plaid.transactions_sync(
            access_token_from_keychain,
            cursor.clone(),
            count: 250,
            options: { include_original_description: true },
        ).await?; // on retryable network/5xx: short backoff; on MUTATION_DURING_PAGINATION: break outer loop & retry

        cursor = resp.next_cursor.clone();
        has_more = resp.has_more;
        pages.push(resp);
        // HARD CAP: safety stop if >200 pages to avoid infinite loop
    }

    // Commit ALL pages + cursor in ONE SQLite write transaction:
    db.transaction(|tx| {
        for page in pages { apply_page(tx, item_id, page)?; }
        tx.update_item_cursor_and_status(item_id, cursor, resp.transactions_update_status)?;
    })?;
    break;
}
```
- If initial sync hasn't finished historical pull, `/transactions/sync` returns `transactions_update_status` (`NOT_READY`, `INITIAL_UPDATE_COMPLETE`, `HISTORICAL_UPDATE_COMPLETE`) and empty arrays initially — keep polling on normal interval and show subtle "Syncing recent/historical transactions..." progress in UI. Don't treat early empty pages as "account has no transactions".
- Store `cursor` in `plaid_items.transactions_cursor` **only** inside the commit transaction. If the app crashes mid-pagination before commit, next run re-fetches from `starting_cursor` — idempotent `INSERT ... ON CONFLICT (account_id, external_id)` makes replay safe.

### Applying `added`, `modified`, `removed`

1. **Amount & currency conversion at boundary**
   - Plaid `amount` is positive for outflow, negative for inflow. Convert `Decimal` Plaid amount -> integer minor units via `internal_minor = (-plaid_amount * 100).round_half_up()`, assert scale/exponent (`iso_currency_code` matches account currency or handle currency field explicitly). Never convert via `f64` multiplication.

2. **`added` transactions**
   - Match to local account by `plaid_account_id`. Skip accounts the user chose not to track (still update cursor — cursor stream is Item-level).
   - **Pending-to-posted match:** check `pending_transaction_id` on incoming posted transaction. If a pending row with `external_id == pending_transaction_id` exists in the same account, **update that existing row in place** (new `transaction_id` external_id, `posted_date`, amount if changed, `pending = false`) and carry over `category_id`, `memo` overrides, tags, and splits where amounts match. Do not create a second row.
   - Otherwise dedupe against `(account_id, external_id)`; also check soft collision against user-entered manual cash transactions within ±3 days and same absolute amount so bank-imported transactions don't silently duplicate manual entries — mark suspected manual/bank duplicates as `needs_review` rather than auto-deleting either.
   - Initial category assignment:
     a) Deterministic user rules first.
     b) User-approved merchant memory / Plaid PFCv2 -> category mapping (`plaid_category_mappings` table mapping `(pfc_primary, pfc_detailed)` to local `category_id` — user-editable, explicitly saved by user or learned from user's category edits when `learn_pfc_mappings` is enabled — never blind auto-applied from Plaid PFC alone).
     c) Otherwise assign the built-in **`Uncategorized`** expense category (`review_status = needs_review`) rather than leaving `category_id` NULL, so category activity sums stay aligned with cash deltas (master identity holds) for user or opt-in BYOK AI categorization. Do **not** auto-apply Plaid's PFC blindly to other budget categories without user mapping confirmation (categories rarely align 1:1 with envelopes).
   - Copy `merchant_name` as clean payee candidate when present (fallback `name`), keep `name` and `original_description` in `raw_payee`/memo fields so user can see raw bank text.
   - `is_cleared`: posted (`pending == false`) can default to cleared unless user disables auto-clear; never auto-mark `is_reconciled` (reconciliation is user's explicit statement check).

3. **`modified` transactions**
   - Look up by `(account_id, external_id)`.
   - Update Plaid-owned fields (date, pending status, raw description, PFC hints, amount only if user hasn't manually overridden amount or split the transaction).
   - **Never overwrite** fields listed in `transactions.user_edited_fields_json` (user-chosen category, custom memo/payee rename, manual split). If Plaid changed amount and user has splits, flag `needs_review` with a "Splits no longer sum to bank amount" warning.
   - If user manually reconciled (`is_reconciled = 1`), never change date/amount silently — surface a review flag.

4. **`removed` transactions**
   - Plaid returns `removed: [{ transaction_id }]` for pending transactions that posted under a new ID (usually handled by `added` too) or bank-deleted entries.
   - **Do not hard-delete** rows with user edits, splits, category assignment, or `is_reconciled = 1`.
   - For plain auto-imported pending rows that also have a posted successor, reconcile/remove cleanly and record in sync summary ("Merged 3 posted pending transactions").
   - Otherwise set `source_deleted_at` tombstone and show in a dismissible "Bank removed 2 transactions" review banner so user can confirm deletion (via `change_batches` for Undo) or keep it manually.

---

## 6. Item health, re-auth, consent expiry & disconnect

Because a local desktop app has no public webhook URL, it will not receive `SYNC_UPDATES_AVAILABLE`, `ERROR`, `PENDING_DISCONNECT`, `CONSENT_UPDATED`, or `USER_PERMISSION_REVOKED` webhooks. Instead:

- Poll `/item/get` alongside sync (once per sync session per Item, cached) to read:
  - `item.error` (`error_code`, `display_message`)
  - `item.status.transactions.last_successful_update`
  - `item.consent_expiration_time`
  - `item.update_type` (`background` vs. `user_present_required`)
- Error mapping:
  - `ITEM_LOGIN_REQUIRED` (with `error_code_reason` like `OAUTH_CONSENT_EXPIRED` or `OAUTH_USER_REVOKED`) -> set `status = 'needs_reauth'`, show non-destructive banner on accounts & settings with **Reconnect bank (Update Mode)** button. Keep showing last known balances and transactions.
  - `INSTITUTION_ERROR` / `INSTITUTION_NOT_RESPONDING` / `PRODUCT_NOT_READY` -> transient state, backoff and retry later; never mark item broken on first transient failure (3 consecutive failures before warning banner).
  - `RATE_LIMIT_EXCEEDED` -> honor `Retry-After` header or exponential backoff with jitter.
  - `ACCESS_NOT_GRANTED` -> scoped consent was reduced; offer Update Mode to re-grant missing permissions, and exclude unshared accounts until re-granted.
- **14-day consent expiration warning:** if `consent_expiration_time` is within 14 days, show banner "Your consent at <Institution> expires on <date> — refresh in 1 minute" launching Update Mode. This replaces `PENDING_DISCONNECT` webhooks.

### Update Mode via Hosted Link
- Call `/link/token/create` with `access_token` (read from keychain in Rust), `products` omitted (per Plaid update mode rules — do not re-specify products on update mode unless intentionally requesting new ones; verify field rules in M5), and `hosted_link: {}` (plus `completion_redirect_uri` convenience).
- Open `hosted_link_url` in system browser, poll `/link/token/get` same as initial link.
- After completion, do **not** exchange a `public_token` (Update Mode does not issue a new `access_token` by default) — clear item error status, call `/item/get`, and run `/transactions/sync` from existing cursor.

### Disconnect & revocation
- User clicks **Disconnect institution**:
  1. Explain choice clearly: *Keep existing transactions and convert accounts to manual* (default for budget history continuity) vs. *Also delete imported transactions from this institution* (shows count; runs via reversible `change_batches` where feasible).
  2. Call `/item/remove` with `access_token` (best-effort if token already invalid; still proceed with local removal).
  3. Delete `access_token` keychain entry, mark `plaid_items` removed, clear `plaid_account_id` links (keep local accounts with history if user chose keep).
- Note on Plaid's OAuth guide / §1033 revocation guidance: Plaid recommends deleting Plaid-derived data upon revocation where retention isn't reasonably necessary to provide the user's requested service. Because the user explicitly requests to keep their personal budget ledger in our app, keeping user-curated transaction records with Plaid tokens destroyed satisfies the user's requested local budgeting function; still provide the one-click "Also delete imported data" option and explain the choice transparently.

---

## 7. Duplicate Item & account-change prevention

- Same bank credentials linked twice produce **two different `item_id`s**. Deleting an `access_token` and re-linking can also change Plaid `account_id`s.
- Guardrails:
  - On `ITEM_LOGIN_REQUIRED`, UI's primary action is **Reconnect (Update Mode)** — only offer "Start a fresh link" under an advanced menu with a warning about duplicates.
  - After fresh Link completes, before creating new local accounts, query existing accounts for same `(institution_id or institution_name, mask, type, subtype)` or matching balance. Show a merge wizard: *"We found an existing account that looks like this one — link bank to existing account and merge history?"* Re-linking `plaid_account_id`/`plaid_item_id` on the existing local account avoids duplicate transaction streams; cursor starts fresh (`null`) for that Item and dedupe by `external_id`/date/amount protects history.

---

## 8. Testing strategy for Plaid integration

- **Rust unit tests with recorded HTTP fixtures (`wiremock` crate):**
  - Hosted Link create -> `/link/token/get` sequence: pending -> still pending -> `finished_at` with `item_add_results` -> exchange -> keychain write (mock keyring).
  - `/transactions/sync` multi-page (`has_more=true` x3), failure on page 2 -> verify **no cursor advance and no partial DB writes**, next attempt restarts from original cursor.
  - `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION` mid-run -> full restart from starting cursor.
  - Sign conversion matrix (`10.00` outflow, `-25.50` deposit/refund, 0.01 rounding).
  - Pending -> posted transition with user-set category preserved; `modified` preserving `user_edited_fields_json`; `removed` on reconciled row tombstoned rather than deleted.
- **Live Sandbox integration tests (ignored by default, run via `cargo test -- --ignored` with Sandbox credentials in env):**
  - `/sandbox/public_token/create` (`ins_109508` etc.) -> exchange -> sync until `HISTORICAL_UPDATE_COMPLETE`.
  - `/sandbox/transactions/create` to add synthetic transactions -> `/transactions/sync` sees `added` -> `/sandbox/item/reset_login` forces `ITEM_LOGIN_REQUIRED` -> Update Mode flow (via Hosted Link or Sandbox update path) -> recovers without duplicates.
  - `/item/remove` cleanup in test teardown so no test Items linger.
- **Plaid plan verification spike (schedule early in M1):** create a Trial Plaid team and test Hosted Link against a real OAuth institution or Sandbox OAuth institution (`First Platypus Bank - OAuth`, `ins_132238` etc. — confirm current OAuth sandbox `institution_id` in Dashboard/docs) to confirm exact `/link/token/create` parameters (`redirect_uri` presence/absence for non-mobile Hosted Link) and compliance gates.

---

## 9. Sources

- Plaid OAuth guide (HTTPS redirect URIs required except HTTP localhost in Sandbox; custom schemes unsupported; webview Link reinitialization; Compliance Center & Trial notes; Chase/CapOne/Schwab/BofA institution behaviors; consent expiration & revocation): https://plaid.com/docs/link/oauth/
- Plaid Hosted Link guide (`hosted_link` parameter, `hosted_link_url`, `SESSION_FINISHED` vs. `/link/token/get` polling, 6-hour public_token availability, `completion_redirect_uri` custom scheme, update mode support, no account-manager enablement needed): https://plaid.com/docs/link/hosted-link/
- Plaid Items API (`/item/public_token/exchange`, `/item/get`, `consent_expiration_time`, `error_code_reason` values, `/item/remove`, `PENDING_DISCONNECT` webhook context): https://plaid.com/docs/api/items/
- Plaid Transactions API (`/transactions/sync` cursor semantics, `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION` full-loop restart rule, `count` max 500, `transactions_update_status`, `days_requested` default 90 / max 730, PFCv2 default after Dec 3, 2025, refresh 1–4x/day): https://plaid.com/docs/api/products/transactions/
- Plaid Link Web SDK guide (`cdn.plaid.com` direct script load requirement and CSP `'unsafe-inline'` guidance): https://plaid.com/docs/link/web/
- Plaid billing docs (Trial free with 10 Production Items, Pay-as-you-go no minimum): https://plaid.com/docs/account/billing/ and https://plaid.com/pricing/ and https://support.plaid.com/hc/en-us/articles/16110502116887-What-are-Plaid-s-prices-and-pricing-plans-and-how-do-they-differ


---

## 10. M5 implementation & verification status (as of December 27, 2026)

### What shipped
- **Backend (`src-tauri/src/plaid/`, migration `0006_plaid.sql`):** 33 Tauri IPC commands registered in `lib.rs` covering config/secret, Hosted Link & Update Mode sessions, account mapping, sync & force refresh, disconnect (`keep_history` / `delete_imported_history`), tombstone review (`keep` / `confirm_remove` with `Recorder` Undo batches), Sandbox tools (`create_test_item`, `reset_login` with a pre-HTTP sandbox guard), PFC mappings + auto-learn, read-only Plaid recurring preview (gated on `use_plaid_recurring`), local recurring bills (`get_recurring_bills`), savings goals CRUD/archive/progress, and allowlisted `open_external_https_url` (`https://` on `plaid.com` or `*.plaid.com` only).
- **Sync & concurrency:** single-flight cursor sync per Item; `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION` restarts from the original starting cursor; all pages + cursor commit in one SQLite transaction. Routine cursor syncs bump budget revision without writing `change_batches`; Confirm Remove and Disconnect-delete-history write undoable `change_batches` via `Recorder`.
- **Secrets:** `SecretStore` keys `plaid:<env>:client_secret` and `plaid:<env>:item:<item_id>:access_token`. Plaintext `client_id` lives in `plaid_settings`; `secret` and `access_token` never touch SQLite. Auth is `client_id` + `secret` in JSON POST bodies. Fixed base URLs `https://sandbox.plaid.com` / `https://production.plaid.com` in production builds.
- **Frontend:** **Banks & Sync** modal (`BanksPage`, `AccountMappingModal`) and **Goals & Bills** modal (`GoalsBillsPage`) opened from the header / More tools menu, shared `PlaidCredentialsCard` in both Banks and Settings (per-env `client_id` memory, secret input cleared after save, days 30–730, country codes, auto-sync, learn-PFC, **AI categorization on new Plaid rows automatic as a core AI behavior**, Plaid recurring opt-in off by default, Test credentials, Dashboard link). Transactions view has source filter (`plaid` / `manual` / `csv`) and a **Bank** badge on Plaid rows. Full `MockIpc` parity (`mockPlaid.ts`, `mockGoals.ts`).

### Verified without live credentials
- Rust: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` all pass. `src-tauri/tests/cases/connectors/plaid_m5.rs` (run via `cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite plaid_m5::`) exercises wiremock HTTP flows for auth, retries, Hosted Link, Update Mode, cursor atomicity/mutation restart, category priority, user-edit protection, tombstones + Undo, re-auth/transient/consent states, disconnect modes, and goals/recurring bills.
- Frontend: `pnpm lint`, `pnpm typecheck`, `pnpm test:run`, and `pnpm build` pass.

### Pending live Plaid credentials (NOT verified here)
- Live Sandbox `/link/token/create` acceptance of exact Hosted Link parameters and browser OAuth flow.
- Live `/link/token/get` response variations and `consent_expiration_time` values from real institutions.
- Live `/sandbox/item/reset_login` → Hosted Link Update Mode round-trip against a real Sandbox Item (the wiremock Update Mode test is verified).
- Production Trial plan limits, Compliance Center / OAuth gates, and per-plan Force Refresh / recurring enrichment pricing. Re-check in your Plaid Dashboard before entering Production secrets.

Exact live-test instructions are in `docs/archive/PLAID_SPIKE.md` §5.
