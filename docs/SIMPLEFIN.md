---
status: living
verified: 2026-12-29
---

# SimpleFIN bank sync

SimpleFIN is an optional, read-only bank sync path built into byok-budget alongside [Plaid](PLAID_DESKTOP.md). It speaks the open [SimpleFIN Bridge](https://beta-bridge.simplefin.org/) protocol directly from the Rust core and stores its credential only in the OS secret store.

## Why SimpleFIN is friendlier for open-source users

- **No developer account, `client_id`, or `secret`.** Plaid requires every user to create a Plaid developer team and manage Plaid API credentials (or run a shared secret, which cannot ship in an open-source desktop binary). SimpleFIN only needs a personal Bridge subscription and a short-lived setup token.
- **No middleman server.** The app claims the setup token and calls the Access URL directly over HTTPS from Rust, just like the Plaid path.
- **Simple billing.** You pay SimpleFIN Bridge directly (about $15/year at the time of writing); there is no per-Item Plaid usage billing inside the app.
- **Same local-first security posture.** Only the non-secret server origin is written to SQLite; imported transactions are ordinary local rows you can edit, split, reconcile, or delete.

## User flow

1. **Subscribe to SimpleFIN Bridge** at <https://beta-bridge.simplefin.org/> and connect your banks there. (`Open SimpleFIN Bridge` in the app opens this URL in your system browser; the app itself never takes a user-supplied URL over IPC.)
2. **Create a setup token** in the Bridge UI and paste it into **Banks → SimpleFIN Bank Sync → SimpleFIN setup token**.
3. **Claim in Rust.** The app base64-decodes the setup token, POSTs it to the claim URL, and receives the long-lived **Access URL** (`https://user:pass@bridge.../simplefin`). The claim is done by the Rust core; the token is not logged or persisted.
4. **Store the Access URL in SecretStore.** The Access URL is password-equivalent and is written ONLY to the OS secret store / encrypted vault under `simplefin:connection:<connection_id>:access_url`. SQLite stores only `server_origin` (scheme + host + port), never the credentials.
5. **Account mapping.** After connecting (and after later re-auths), the mapping modal lists each SimpleFIN account with a suggested action:
   - **`link_existing`** — link to an existing local account in the budget (suggested when the names/types plausibly match),
   - **`create_new`** — create a local account (`checking`, `savings`, `credit_card`, `loan`, etc.),
   - **`ignore`** — keep the account listed but import nothing for it.
   - Tracking mode can be `budget`, `off_budget`, or `ignored`. A local account can only be linked to one SimpleFIN account.
6. **Sync** — confirming the mapping runs an initial sync. Later syncs run on the scheduler when enabled, or from **`Sync`** on a connection card.

## Security model

- **No Plaid `client_id` / `secret` required.** SimpleFIN uses a per-user setup token → Access URL exchange instead.
- **Access URL lives in the OS keychain / encrypted vault only.** It is never written to SQLite, backups, exports, logs, or any IPC payload, and it is never passed from JavaScript to Rust. Only the short-lived setup token is sent from the webview during connect/reconnect.
- **URL validation before any HTTP:** production requests require `https` and a public host (private/loopback/link-local/multicast IP literals and IPv4-mapped equivalents are rejected). Claim URLs must not contain embedded credentials. Validation applies to the setup token's decoded claim URL, the returned Access URL, and subsequent API calls.
- **No redirects:** the HTTP client uses `redirect::Policy::none`, bounded response sizes (64 MiB cap), 10 s connect / 30 s request timeouts, and a fixed user agent.
- **Sanitized errors:** error messages are scrubbed of the Access URL and any secret before reaching logs or the UI; returned connection/account views never contain secret fields.
- **Unauthenticated bridge open:** `simplefin_open_bridge` always opens the hardcoded `https://beta-bridge.simplefin.org/` through the system `BrowserOpener`; no URL is accepted over IPC.

## Config defaults and rate limits

| Setting | Default | Range / notes |
|---|---|---|
| `historyDays` | `90` | 1–90. SimpleFIN Bridge caps request windows at 90 days; the initial/backfill request sends `start-date = now − historyDays`. |
| `includePending` | `false` | Opt-in. Pending rows are skipped by default because SimpleFIN Bridge refreshes roughly once a day; when enabled, pending rows are imported and later merged into their posted counterparts. |
| `autoSyncEnabled` | `true` | Disables only the scheduled background pass; manual **Sync** still works. |
| `syncIntervalMinutes` | `1440` (24 h) | Minimum **60** minutes, enforced on save. |

SimpleFIN Bridge asks clients to keep requests to roughly **24 per day**. The default 24-hour interval is well inside that budget; a 60-minute minimum leaves headroom for manual syncs, reconnect, and mapping. The scheduler ticks every 60 seconds and only syncs connections whose `last_sync_at` is older than `syncIntervalMinutes` (with a ~5 second startup catch-up pass). Transient HTTP 408/429/5xx responses are retried with backoff (honoring `Retry-After`, capped at 30 s).

## Errors, re-auth, and disconnect

- **Re-auth required (`needs_reauth`):** HTTP 403 from the data endpoint, or an `errlist`/`errors` entry with a `con.auth*` / `inst.auth*` code, marks the connection `needs_reauth` and records a sanitized error code/message. The connection card shows a re-auth banner and a **Reconnect** input: paste a fresh setup token, the app claims it, replaces the stored Access URL, resets status to `active`, and syncs. If the claim or DB update fails, the previous working secret is restored.
- **Payment required (HTTP 402):** surfaces as `simplefin_payment_required`; renew the SimpleFIN Bridge subscription.
- **Rate limited (HTTP 429):** retried/honored, then surfaces as `simplefin_rate_limited` with a persisted error message.
- **Transient errors (other HTTP 5xx / network):** increment `consecutive_errors` and keep the connection `active`; the next successful sync resets the counter and clears the error fields.
- **Missing secret:** if the Access URL is missing from the secret store, the connection is marked `needs_reauth` (`missing_access_url`) and must be reconnected.
- **Disconnect (`mode`):**
  - `keep_history` (default) — unlinks the connection, removes its account mappings, and deletes the stored Access URL; imported transactions and local accounts remain.
  - `delete_imported_history` — also deletes `source = 'simplefin'` transactions belonging to accounts linked through this connection, recorded as an undoable change batch (manual/CSV/Plaid rows are untouched).
  - The SimpleFIN protocol has **no remote-revoke endpoint**, so disconnecting locally does not cancel the credential on the server. To revoke access fully, delete the app/token in the **SimpleFIN Bridge dashboard** as well.

## Limitations

- **Roughly daily refresh.** SimpleFIN Bridge (which aggregates underlying bank connections via MX) typically updates once a day; byok-budget does not force bank refreshes. Treat sync as a daily batch, not intraday.
- **No PFC categories or tombstones.** SimpleFIN transactions arrive with a description, amount, dates, and pending flag only. There is no Plaid-style personal finance category mapping and no `removed` tombstone stream, so bank-deleted transactions are not detected or soft-deleted.
- **Sign/date normalization is local.** Amounts are converted to integer cents; SimpleFIN's `posted`/`transacted_at` epoch timestamps and pending rows are mapped to local `posted_date` values. Soft collisions with manual entries (same amount within ±3 days) are counted as `possibleManualDuplicates` rather than auto-merged, and non-matching currencies / unlinked accounts are skipped and reported in the sync summary.
- **Mapping is per connection, account types are heuristics.** Suggested account types come from account names (`credit`/`card` → `credit_card`, `saving` → `savings`, `loan`/`mortgage` → `loan`, otherwise `checking`) and can be overridden in the mapping modal.
- **Local fixtures vs. live Bridge.** Automated tests run offline against local wiremock fixtures for the claim endpoint and the `/accounts` payload (`src-tauri/tests/cases/connectors/simplefin_m7.rs`, run via the `connectors_suite` integration test). An opt-in live smoke test (`simplefin_live` in `connectors_suite`) verifies a real SimpleFIN Bridge subscription over HTTPS when you provide credentials:

  ```bash
  SIMPLEFIN_ACCESS_URL="https://user:pass@bridge.example/simplefin" \
    cargo test --manifest-path src-tauri/Cargo.toml --test connectors_suite simplefin_live -- --ignored --nocapture
  ```

  Set `SIMPLEFIN_SETUP_TOKEN` instead of `SIMPLEFIN_ACCESS_URL` to exercise the single-use claim flow (this consumes the token). The live tests are `#[ignore]`d, so CI stays offline; without credentials they print a SKIP message and pass, and they never log the Access URL or setup token. The production Bridge URL is `https://beta-bridge.simplefin.org/`. A setup token is single-use and short-lived; if a claim fails with 403, generate a fresh token in the Bridge dashboard.
