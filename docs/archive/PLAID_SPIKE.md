---
status: historical
verified: 2026-12-29
---

# Plaid Hosted Link Spike & Verification Notes

**Status (M5 implementation complete, December 27, 2026):** The M5 Plaid bank sync, recurring bills, and savings goals feature is implemented and verified against recorded HTTP fixtures (`wiremock`) and an in-memory mock IPC bridge. **Live Plaid Sandbox / Production credential verification is still pending** because no Plaid developer `client_id` / `secret` were available in the build environment.

Related design: `docs/PLAID_DESKTOP.md` (Hosted Link in the user's system browser + Rust `/link/token/get` polling; no Link SDK in our webview, CSP stays locked down).

## 1. Authentication & `/link/token/create` request shape (corrected)

**Correction to earlier drafts:** Plaid's API endpoints authenticate by `client_id` and `secret` fields in the **JSON POST body** — **not** `PLAID-CLIENT-ID` / `PLAID-SECRET` HTTP headers. Earlier versions of this note and `PLAID_DESKTOP.md` incorrectly showed headers. Implementation (`src-tauri/src/plaid/client.rs`) sends `client_id` and `secret` inside every JSON body (`link_token/create`, `link/token/get`, `item/public_token/exchange`, `accounts/get`, `item/get`, `transactions/sync`, `transactions/refresh`, `item/remove`, `sandbox/public_token/create`, `sandbox/item/reset_login`, `institutions/get`). The `secret` is read from `SecretStore` (`plaid:<env>:client_secret`) inside Rust immediately before building the body and is never logged or returned over IPC.

Base URLs are fixed constants:
- Sandbox: `https://sandbox.plaid.com`
- Production: `https://production.plaid.com`

(`with_base_url_for_tests` exists only for `wiremock` integration tests.)

Rust calls `POST https://sandbox.plaid.com/link/token/create` with a JSON body shaped like:

```json
{
  "client_id": "<from plaid_settings>",
  "secret": "<from SecretStore>",
  "client_name": "byok-budget",
  "user": { "client_user_id": "<stable local UUID>" },
  "products": ["transactions"],
  "country_codes": ["US"],
  "language": "en",
  "transactions": { "days_requested": 365 },
  "hosted_link": {
    "url_lifetime_seconds": 1800,
    "completion_redirect_uri": "byokbudget://plaid-linked"
  }
}
```

Key parameter rules:

1. **`hosted_link` object is present** and the flow uses the returned `hosted_link_url` (opened in the system browser via the `BrowserOpener` abstraction — `tauri-plugin-opener` in production, `RecordingBrowserOpener` in tests so tests never pop a browser). `url_lifetime_seconds` is `1800` (~30-minute link token lifetime).
2. **Omit top-level `redirect_uri` for non-mobile Hosted Link.** Top-level `redirect_uri` is for Link web SDK OAuth redirects / mobile redirect configuration. For non-mobile Hosted Link, Plaid hosts OAuth redirects on `https://secure.plaid.com/...` itself. *Do not* pass `redirect_uri: "tauri://localhost"` or `http://localhost:1420`.
3. **Do NOT pass `is_mobile_app: true`.**
4. **`hosted_link.completion_redirect_uri: "byokbudget://plaid-linked"`** is a convenience custom scheme supported by Hosted Link without Dashboard allowlisting. Note: `tauri-plugin-deep-link` is **not** wired in M5 (outbound URL opening uses `tauri-plugin-opener` only); even if deep-link delivery were added later, **correctness never depends on it**.
5. **Polling `/link/token/get`** is the source of truth. The frontend polls `plaid_get_link_session` every 2 seconds (after an initial 600 ms tick) plus a **Check now** button for manual immediate polling. Rust also runs a background link-session poller and resumes `waiting` sessions from `plaid_link_sessions` on app startup (`startup_recovery`). Completed `public_token` values are exchanged server-side (in Rust) via `/item/public_token/exchange` and never cross IPC.
6. **Update Mode:** `/link/token/create` with `access_token` (read from SecretStore in Rust) and `hosted_link` — `products` and `transactions` are omitted (`None` serialized skipped) per Plaid update-mode rules. On completion Rust does **not** exchange any new public token; it marks the Item `active`, refreshes `/item/get` metadata, and runs `/transactions/sync` from the saved cursor.
7. **Secrets boundary:** `secret` is stored under `plaid:<env>:client_secret` and each Item's `access_token` under `plaid:<env>:item:<item_id>:access_token` in `SecretStore`. Neither is ever written to SQLite, IPC responses, or logs. `access_token` is **never** accepted as a Tauri IPC argument. The Settings/Banks UI clears the secret `<input>` immediately after `plaid_save_secret` resolves. External links opened from the webview go through `open_external_https_url`, which allowlists only `https://` URLs on `plaid.com` or `*.plaid.com`.

## 2. Sandbox institutions

| Institution ID | Name / kind | Purpose & caveats |
|---|---|---|
| `ins_109508` | **First Platypus Bank** (non-OAuth, username/password credentials flow) | Default institution for `/sandbox/public_token/create` sandbox test items (`user_good` / `pass_good` style fixture tokens), cursor sync tests, and `sandbox/item/reset_login` re-auth simulation. Also used by "Create sandbox test item" in `BanksPage` and by the ignored live Sandbox test. |
| `ins_132238` | **First Platypus Bank OAuth** (OAuth sandbox institution) | Can be selected manually inside Hosted Link when testing OAuth consent flows in a browser. Availability/renumbering must still be confirmed in your own Plaid team. |

## 3. Verified by automated tests (no live Plaid credentials required)

### Rust `wiremock` / unit tests — `src-tauri/tests/plaid_m5.rs` (16 tests, all passing)
- **Auth & HTTP client:** `client_id` + `secret` present in JSON body and absent from headers; 429 / 5xx retry with injected 0–1 ms `RetryPolicy` delays and `Retry-After` handling; sanitized error strings (secret/access_token redacted); `cursor: None` omitted from `/transactions/sync` body; sandbox-only endpoints blocked **before** any HTTP request when environment is production.
- **Decimal money math:** Plaid positive outflow → negative internal minor (`4.50` → `-450`), Plaid negative inflow → positive internal minor (`-1250.00` → `+125000`), midpoint rounding away from zero, credit-card liability sign handling. Proptest property checks run at ≤64–256 cases.
- **Hosted Link lifecycle:** `/link/token/create` → poll waiting → completed → `/item/public_token/exchange` → `access_token` stored in mock `SecretStore` only (asserted absent from SQLite dumps, IPC status JSON, and logs); legacy `public_token` response field and explicit `exited` session handling; cancel and startup recovery of `waiting` sessions.
- **Update Mode:** `needs_reauth` item → `access_token` link token (no `products`) → completion without public-token exchange → item `active` and cursor sync run with **no duplicate `plaid_items` rows**.
- **Cursor sync atomicity:** multi-page pagination with `has_more=true`; `TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION` on a later page discards uncommitted pages and restarts from the **original starting cursor**; failure mid-pagination advances neither cursor nor transactions.
- **Transaction semantics:** category priority (rules → user PFC mapping → `NULL` category with `review_status = needs_review`, never blind auto-PFC assignment); PFC mapping learning when user sets a category (respecting `learn_pfc_mappings`); currency mismatch skip; `modified` respecting `user_edited_fields_json` and never overwriting manual category/splits silently; manual-duplicate suspicion flagging; pending-to-posted merge; `removed` tombstones → Keep vs Confirm Remove (Confirm Remove writes an undoable `change_batches` row via `Recorder` so Undo restores rows before splits).
- **Item health & disconnect:** `ITEM_LOGIN_REQUIRED` → `needs_reauth` (sync returns summary with `NEEDS_REAUTH` status rather than throwing); transient errors bump `consecutive_errors` without immediately breaking items; 14-day consent expiry warning; Force Refresh only called on explicit opt-in; `keep_history` vs `delete_imported_history` disconnect (latter undoable, unlinks accounts, deletes access token).
- **Savings goals & recurring bills:** goal CRUD/archive, funded = envelope Available, remaining, percent, same-month/overdue monthly-needed math, and reuse of the local recurring-bills detector (`get_recurring_bills`).

### Frontend Vitest — `src/__tests__/plaidM5.test.tsx` (14 tests, all passing)
- Mock secret last4-only storage (secret string never in config JSON), per-environment `client_id` memory, plaid.com-only external URL allowlist.
- Hosted Link poll #1 `waiting` / poll #2 `completed`, mock accounts `pa_mock_check` (`0000`) and `pa_mock_cc` (`1111`) at `First Platypus Bank (Mock)`, sign conversion, `source: 'plaid'` filter and Bank badge.
- Update mode creates no duplicate items; tombstone keep/remove with undo batch id; PFC auto-learn on categorization; disconnect keep/delete modes.
- Goal progress/monthly math and recurring bill detection; UI smoke tests for `Banks & Sync`, `Goals & Bills`, Settings Plaid card (secret input cleared after save), Hosted Link → mapping modal → item active.

## 4. NOT yet verified — pending live Plaid credentials

The following require a real Plaid developer team's credentials and have **not** been run in this environment:

- [ ] Actual acceptance by Plaid Sandbox of non-mobile `/link/token/create` with `hosted_link.completion_redirect_uri: "byokbudget://plaid-linked"`, no top-level `redirect_uri`, and no `is_mobile_app`.
- [ ] End-to-end Hosted Link browser session against real Plaid Sandbox (`ins_109508` credentials flow and/or OAuth sandbox institution), including OAuth consent expiry (`consent_expiration_time`) values from real `/item/get` responses.
- [ ] `/link/token/get` `link_sessions` shape variations across real Sandbox completion / exit events (our parser handles both `results.item_add_results` and legacy `public_tokens`, tested only against fixtures).
- [ ] Live cursor sync over multiple real historical-update rounds (`NOT_READY` → `INITIAL_UPDATE_COMPLETE` → `HISTORICAL_UPDATE_COMPLETE`) and real pending→posted merges.
- [ ] Real Sandbox Update Mode via browser after `/sandbox/item/reset_login` (note: Sandbox `reset_login` on non-OAuth items can sometimes recover on next sync or require specific error simulation depending on Plaid's current Sandbox behavior — verify interactively).
- [ ] Plaid Trial plan terms / OAuth institution gates (`ins_132238` availability, Compliance Center requirements) for your specific developer team. Trial eligibility and pricing terms in `PLAID_DESKTOP.md` §2 must be re-checked in Plaid Dashboard.

## 5. Exact steps for a user to live-test M5

### A. In-app Plaid Sandbox (no real bank needed)
1. Create a free Plaid developer team at https://dashboard.plaid.com (you can open it from the Plaid card's **Open Plaid Dashboard** button, which uses the system browser).
2. In Plaid Dashboard, switch environment dropdown to **Sandbox** and copy your **`client_id`** and **Sandbox `secret`** (Keys page).
3. In `byok-budget`, open **Banks & Sync** (or **Settings**):
   - Environment: select **Sandbox (test banks)**.
   - Enter `client_id` and Sandbox `secret` → **Save credentials**. Confirm the password field clears and only `Secret stored · last4 XXXX` is shown.
   - Click **Test credentials** → expect a green success message with institution sample count.
4. On **Banks & Sync** under **Plaid Sandbox tools**, click **Create sandbox test item**:
   - The account mapping modal opens with First Platypus accounts. Choose *Create new local account* (or *Link to existing account*) and tracking mode, then **Confirm mapping & start sync**.
   - Verify imported transactions appear on **Transactions** with the **Bank** badge and uncategorized (`needs_review`) unless a PFC mapping or rule matched.
5. Test Hosted Link browser flow:
   - Click **Connect a bank** → browser opens `https://secure.plaid.com/...`.
   - Pick First Platypus Bank in Hosted Link, complete sandbox sign-in, return to `byok-budget`. Use **Check now** or wait for the 2s auto-poll. Confirm mapping modal appears on completion.
6. Test re-auth / Update Mode:
   - On the Sandbox item row, click **Sandbox simulate re-auth** → item shows `needs_reauth` banner.
   - Click **Reconnect (Update Mode)** → complete Hosted Link → banner clears, item becomes `active`, and account count / Item count do not double.
7. Test Force Refresh fee modal and Disconnect (`Keep local transaction history` vs `Also delete imported Plaid transactions`), then **Undo** from the Undo History panel after a delete-imported-history disconnect.
8. Test **Goals & Bills**: create a savings goal on a spending category, budget money into that envelope on the Budget page, and verify Funded/Available, progress %, and monthly needed update; toggle **Next 30 days / Next 60 days** recurring bills.

### B. Live Plaid Sandbox Rust integration test (`#[ignore]` by default)
Export credentials from a Plaid team (do not commit them):

```bash
export PLAID_CLIENT_ID="your_sandbox_client_id"
export PLAID_SECRET="your_sandbox_secret"
CARGO_TARGET_DIR="$HOME/.cache/byok-budget-target" \
  cargo test --manifest-path src-tauri/Cargo.toml --test plaid_live_sandbox -- --ignored --nocapture
```

When `PLAID_CLIENT_ID` or `PLAID_SECRET` is unset, this test prints a skip message and returns `Ok(())` without making network calls (so running all `--ignored` tests without credentials is safe). When set, it checks `/institutions/get` sample results, creates a Sandbox public token for `ins_109508` via `/sandbox/public_token/create`, exchanges it, calls `/item/get` and `/accounts/get`, runs an initial `/transactions/sync`, and cleans up the test Item via `/item/remove` (exercising the HTTP client directly, not SQLite persistence).
