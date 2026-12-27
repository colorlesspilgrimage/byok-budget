# Plaid Hosted Link Spike Notes (Pre-M5)

**Status:** Documented configuration target for the M5 Plaid integration; M1 implements ledger, envelope budget, and undo only (no Plaid network calls in M1). All M5 items marked "verify in M5" must be confirmed empirically with a real Plaid team before shipping bank sync.

Related design: `docs/PLAID_DESKTOP.md` (Hosted Link in the user's system browser + Rust `/link/token/get` polling; no Link SDK in our webview, CSP stays locked down).

## 1. `/link/token/create` request shape (non-mobile desktop Hosted Link)

Because `byok-budget` is a Tauri desktop app whose UI runs in a custom-protocol webview (`tauri://localhost` or `http://tauri.localhost`), we do **not** embed the Plaid Link web SDK. Rust calls `POST https://sandbox.plaid.com/link/token/create` (or `https://production.plaid.com/link/token/create`) with headers `PLAID-CLIENT-ID` and `PLAID-SECRET`, and body:

```json
{
  "client_name": "byok-budget",
  "user": { "client_user_id": "<stable local UUID>" },
  "products": ["transactions"],
  "country_codes": ["US", "CA"],
  "language": "en",
  "transactions": { "days_requested": 365 },
  "hosted_link": {
    "url_lifetime_seconds": 1800,
    "completion_redirect_uri": "byokbudget://plaid-linked"
  }
}
```

Key parameter rules:

1. **`hosted_link` object is present** and the flow uses the returned `hosted_link_url` (opened in the system browser via `tauri-plugin-opener` / `open` crate). `hosted_link_url` is single-session and short-lived (we set `url_lifetime_seconds: 1800`, matching the default ~30-minute link token lifetime).
2. **Omit top-level `redirect_uri` for non-mobile Hosted Link.** Top-level `redirect_uri` is for Link web SDK OAuth redirects / mobile redirect configuration. For non-mobile Hosted Link, Plaid hosts OAuth redirects on `https://secure.plaid.com/...` itself. *Do not* pass `redirect_uri: "tauri://localhost"` or `http://localhost:1420`. (Verify in M5 spike that no specific Production OAuth institution forces top-level `redirect_uri` with non-mobile Hosted Link; if one does, fallback is a tiny static HTTPS landing page allowlisted in the Plaid Dashboard — never a custom-scheme or loopback URL in Production.)
3. **Do NOT pass `is_mobile_app: true`.** That flag tells Plaid to treat the session as a native mobile redirect flow (which relies on top-level `redirect_uri` app links). Desktop Hosted Link is a non-mobile session with `hosted_link` parameters.
4. **`hosted_link.completion_redirect_uri: "byokbudget://plaid-linked"` is a convenience only and is supported with custom schemes without Dashboard allowlisting.** Plaid's Hosted Link docs allow custom URI schemes for the Hosted Link completion redirect, unlike top-level OAuth `redirect_uri` allowlist rules.
5. **Correctness must never depend on deep-link delivery.** Linux desktop environments and browser pop-up policies can drop custom-scheme launches. Register `byokbudget://` via `tauri-plugin-deep-link` for installer builds (to focus the app / trigger an immediate poll), but rely on **Rust polling `POST /link/token/get`** (every 2s for first 30s, then every 3s with jitter, plus immediate polls on window focus and an "I've finished — check now" button) as the source of truth. Look at `link_sessions` entries with `finished_at != null` and `results.item_add_results` (which holds `public_token` values, retained for **6 hours** after session completion).
6. **Update Mode:** when relinking an existing Item, call `/link/token/create` with `access_token` and `hosted_link` (omit `products` per Plaid update-mode rules — verify exact field acceptance in M5).
7. **Secrets boundary:** `client_id` + `secret` and returned `access_token` stay in Rust (keychain for `secret` and `access_token` under `plaid:<env>:item:<item_id>:access_token`; `client_id` may live in `plaid_settings` SQLite table). Never return `access_token` or `public_token` to the frontend.

## 2. Sandbox institutions to use

| Institution ID | Name / kind | Purpose & caveats |
|---|---|---|
| `ins_132238` | **First Platypus Bank OAuth** (`First Platypus Bank - OAuth`) | Primary sandbox institution for testing the real Hosted Link OAuth redirect flow in a system browser. **Verify in M5** that this exact `institution_id` is still enabled and flagged OAuth in our Plaid team's sandbox environment (Plaid occasionally renumbers or updates sandbox OAuth institutions; cross-check against `/institutions/get` with `options.include_optional_metadata` or Dashboard institution search). |
| `ins_109508` | **First Platypus Bank** (non-OAuth, username/password credentials flow) | Deterministic fallback when OAuth sandbox institution availability or Plaid compliance gates block automated testing. Use Sandbox test credentials (e.g. `user_good` / `pass_good`) to test item add, `/transactions/sync` cursor pagination, pending-to-posted transitions, and Update Mode / `ITEM: LOGIN_REQUIRED` repair without OAuth redirect variance. Also used by `/sandbox/public_token/create` for fast headless sync harnesses (e.g. `ins_109508` with `products: ["transactions"]`) so cursor sync and ledger upsert tests do not need a browser. |

## 3. M5 verification checklist

- [ ] Create/confirm Trial team (`Trial` plan free up to 10 Production Items for US/CA teams created on or after 2026-04-15 per `docs/PLAID_DESKTOP.md`; verify current Plaid terms).
- [ ] Confirm sandbox `ins_132238` resolves via `/institutions/get_by_id` and completes Hosted Link OAuth end-to-end in system browser with the exact request JSON above (omitting `redirect_uri` and `is_mobile_app`).
- [ ] Confirm `completion_redirect_uri: "byokbudget://plaid-linked"` is accepted by `/link/token/create` without Dashboard redirect URI registration.
- [ ] Confirm `/link/token/get` alone (ignoring deep-link callback) reliably yields `public_token` and `/item/public_token/exchange` + initial `/transactions/sync` complete to `HISTORICAL_UPDATE_COMPLETE`.
- [ ] Confirm non-OAuth `ins_109508` path and Update Mode for `ITEM: LOGIN_REQUIRED` items work.
