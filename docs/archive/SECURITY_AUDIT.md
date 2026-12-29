---
status: historical
verified: 2026-12-29
---

# Security Audit (v1.0.0 / Milestone M6)

This document records the dependency audit results, reachability analysis for unpatched transitive advisories, and static security checks for byok-budget v1.0.0.

Re-run locally:

```sh
cargo audit --file src-tauri/Cargo.lock     # uses .cargo/audit.toml
pnpm audit --prod                           # runtime dependency tree (must be 0)
pnpm audit                                  # includes dev-only test tooling
```

## 1. Runtime dependency audit (`pnpm audit --prod`)

**Result: 0 known vulnerabilities.** All production npm packages (`@tauri-apps/api`, `@tauri-apps/plugin-dialog`, React, Tailwind runtime classes, lucide-react, clsx) are clean.

## 2. Dev-only npm advisories (`pnpm audit` full tree)

`pnpm audit` (unfiltered) reports **6 vulnerabilities (3 moderate, 1 high, 2 critical)** — all inside the **development-only test toolchain** (`vitest@3.2.7`, `@vitest/mocker`, `tinypool`, and `parse5` via `jsdom@25`). None of these packages are installed as production dependencies or bundled into `dist/` or any Tauri installer.

| Advisory | Package / chain | Patched in | Why not auto-fixed in v1.0.0 | Reachability / exposure in byok-budget |
| --- | --- | --- | --- | --- |
| GHSA-5gmw-xhrv-c9v3, GHSA-85c8-ppgw-ccpr (critical, tinypool prototype pollution → RCE) | `vitest` → `tinypool ^1.1.1` (locked `<2.1.1` / `<2.1.2`) | `tinypool >=2.1.2` (semver major break from `^1.1.1`) | Vitest 3 pins `tinypool ^1.1.1` (major 1 API). Forcing tinypool 2 via `overrides` crosses an unsupported major boundary in the pool worker IPC protocol. Fixed in Vitest 4 line. | Requires running `vitest` against malicious/untrusted test code or attacker-controlled worker pool options on a developer/CI machine. Only first-party tests in `src/__tests__/` are run. Never in production or end-user app runtime. |
| GHSA-wp8c-jm64-5g84 (high, parse5 low-surrogate DoS) | `jsdom` → `parse5 ^7.1.2` | `parse5 >=8.1.1` (ESM-only major) | `jsdom@25` requires CommonJS `parse5 ^7.1.2`; overriding to ESM-only parse5 8 breaks jsdom's CJS loader. Fixed in newer jsdom releases. | Only affects HTML parsing inside local `vitest` jsdom tests fed malicious surrogate strings. App never runs jsdom or parses untrusted HTML at runtime (React escapes DOM text). |
| GHSA-82fw-gwwq-j7x9 (moderate, Vitest path traversal via `@vitest/mocker` redirect mock) | `vitest` 3.2.7 and `@vitest/mocker` `<4.1.11` | `vitest >=4.1.11` | Breaking major Vitest 3 → 4 upgrade deferred post-v1.0 to avoid destabilizing the v1.0 release test matrix. | Exploitation requires running `vitest` against untrusted test files that register crafted redirect mocks. CI and developers run only repository-owned tests; no test server is exposed to the network in production. |
| GHSA-qxg6-89mg-rqv8 (moderate, code injection via unauthenticated manual mock registration) | `@vitest/mocker <4.1.12` | `@vitest/mocker >=4.1.12` (vitest 4 line) | Same Vitest 4 major upgrade as above. | Same reachability: local test runner only, never shipped or executed in the desktop binary. |

## 3. Rust dependency audit (`cargo audit`)

`cargo audit` runs with `.cargo/audit.toml` and exits `0` (3 ignored vulnerability IDs + 7 informational `unmaintained` warnings). Each ignored advisory has a concrete upstream/semver reason and reachability analysis:

### RUSTSEC-2026-0459 — `libsqlite3-sys 0.30.1` (SQLite vulnerability)

- **Chain:** `sqlx 0.8.6` (`sqlite` feature) → `sqlx-sqlite` → `libsqlite3-sys ^0.30.1` (bundled SQLite).
- **Why not fixed:** patched `libsqlite3-sys >=0.39.0` is only pulled by `sqlx 0.9.x`, a breaking major upgrade. `sqlx` is already built with `default-features = false` and only `["runtime-tokio-rustls", "sqlite", "migrate", "macros", "chrono"]` (no MySQL/Postgres drivers compiled).
- **Reachability:** the advisory requires specific crafted SQLite database/WAL recovery inputs. byok-budget opens a single local SQLite database owned by the current user under the OS app-data directory (`budget.db`, created with owner-only permissions), never opens attacker-supplied `.db`/WAL files from the network, and does not run SQLite in untrusted multi-tenant mode. Migration 1–7 SQL is static and shipped inside the binary.

### RUSTSEC-2023-0071 — `rsa 0.9.10` (Marvin timing side-channel)

- **Chain in lockfile:** `sqlx` internal cross-driver lock metadata (`sqlx-mysql` → `rsa`).
- **Reachability (not compiled into binary):** `cargo tree -i rsa@0.9.10 --edges normal,build` on Linux/Windows/macOS returns **nothing**. Because `default-features = false` and only `sqlite` is enabled, `sqlx-mysql` and `rsa` are **not compiled or linked** into the `byok-budget` executable. Even if compiled, the app performs no RSA private-key decryption/signing over untrusted ciphertext (TLS uses rustls ring/aws-lc primitives, and minisign uses Ed25519, not RSA).

### RUSTSEC-2026-0724 — `zbus 4.4.0` and `zbus 5.19.0` (D-Bus header field disconnect)

- **Chain:** `zbus 4.4.0` via `keyring 3.6.3` → `secret-service 4.0.0` (Linux OS keychain); `zbus 5.19.0` via `tauri-plugin-opener` and `tauri-plugin-notification` Linux D-Bus paths. Actual desktop notifications go through `notify-rust` → `zbus 6.9.0` (already patched).
- **Why not fixed:** patched `zbus >=6.9.0` is a breaking semver major that `secret-service 4` and `tauri-plugin-opener` do not accept without upstream major bumps (`keyring` 4+ / plugin releases).
- **Impact / reachability:** requires a malicious peer able to send messages on the **victim's own local session D-Bus bus**. Worst case is `zbus` disconnecting its local D-Bus connection (loss of keychain D-Bus session or opener IPC until reconnect), not code execution, secret disclosure, or SQLite corruption. Budget data and keychain secrets are not exposed to other users.

### Informational `unmaintained` warnings (7, non-failing)

- `chrono 0.4.46` (pulled by `sqlx` / `tauri` date types; `sqlx 0.8` and Tauri 2 still depend on chrono — only fixed-format ISO parsing/formatting of local dates is used).
- `zbus_names` (3.0.0, 4.3.5), `zvariant` (4.2.0, 5.15.1), `zvariant_derive` (4.2.0, 5.15.1): transitive D-Bus serialization crates via `secret-service` / `notify-rust` / `tauri-plugin-*`; compile-time macro/type helpers plus local D-Bus message framing, no untrusted network input.

## 4. Static security checks verified

| Check | Result |
| --- | --- |
| CSP `script-src` | `script-src 'self'` only — **no `unsafe-eval`**, **no remote script hosts**. `connect-src` in production restricted to `'self' ipc: http://ipc.localhost` only — static `ws://localhost:1420` was removed (Tauri injects dev WebSocket URLs automatically only in dev builds). |
| `dangerouslySetInnerHTML` in `src/` | **0 matches** — release notes and AI output render as escaped React text (`<pre>` / text nodes). |
| `withGlobalTauri` | `false` — no global `window.__TAURI__` bridge exposure. |
| Tauri capabilities (`src-tauri/capabilities/default.json`) | `["core:default", "core:event:default", "dialog:allow-open", "dialog:allow-save"]` only. **No `shell:*` permissions** (no `shell:allow-execute`), **no `fs:*` permissions**, **no updater JS permissions** (`updater` intentionally not in capabilities — all updater calls go through Rust commands), **no notification JS permissions** (Rust `NotificationExt` only). |
| `app_settings` mutation surface | `set_app_flag` enforces a strict 4-key allowlist (`onboarding_completed`, `minimize_to_tray_on_close`, `notifications_enabled`, `auto_check_updates`) and accepts only `'true'`/`'false'` string values. Invalid keys/values are rejected before SQL execution. |
| Secrets handling | Plaid `client_secret` and AI API keys stored only in OS keychain via `keyring`; secret inputs cleared on save; secret values never returned to the webview by `get_config` / `list_providers`. |
| Plaid Hosted Link & external URLs | Opened via Tauri opener plugin; API keys never placed in URLs. |
| OS installer signing vs updater signing | OS bundles are intentionally unsigned (`signingIdentity` unset, no Apple/Windows cert envs in `release.yml`). Tauri Updater artifacts are minisign-signed using GitHub secret `TAURI_SIGNING_PRIVATE_KEY` and verified by the pubkey pinned in `src-tauri/tauri.conf.json`. |
| Private key hygiene | Local updater private key stored outside the repo at `~/.config/byok-budget/updater-signing-private.key` (`0600`). Never committed or printed in CI logs. |

## 5. Pre-v1 security hardening summary

The pre-v1 security audit fixes added defense-in-depth limits and secret-hygiene measures:

- **Spreadsheet formula injection:** CSV text cells starting with `=`, `+`, `-`, `@`, `\t`, `\r`, or whitespace followed by `= + - @` are prefixed with `'` in all CSV exports (numeric amount/date columns untouched).
- **Bounded untrusted file/network reads:** full JSON import capped at 128 MiB (metadata + `take(cap+1)`); encrypted backup files capped at 512 MiB; AI HTTP 2xx JSON bodies capped at 32 MiB and error bodies at 1 MiB (with cancel racing); SSE undelimited buffers capped at 8 MiB; cumulative streamed chat text/tool args capped at 32 MiB; Plaid HTTP bodies capped at 64 MiB; user chat messages capped at 32,000 chars. Blocking Argon2/decrypt/snapshot encryption and file write paths run in `tokio::task::spawn_blocking`.
- **Prompt injection / output redaction:** budget-plan `user_notes` and category/group allowlist lines neutralize `<` and `>` so user text cannot close `<user_preferences>` tags. Plaid `access_token` / `public_token` / `link_token` structs use manual redacted `Debug` (`***`).
- **Vault key hygiene:** master keys held in `Zeroizing<[u8; 32]>` so memory is wiped on lock/drop; calling `unlock` on an already-unlocked vault verifies the passphrase against the stored verifier (returns `InvalidPassphrase` on mismatch) rather than blindly returning `Ok(())`.
- **Write-only state removed:** the unused `AppState.notifications_enabled` in-memory cache was removed; notification delivery continues to read the DB flag (`notifications_enabled`) authoritatively.

## 6. Follow-ups post-v1.0

1. Track `sqlx` 0.9 migration (or backport) to eliminate `libsqlite3-sys` advisory ignore and drop bundled MySQL lock entries cleanly.
2. Track `keyring` / `tauri-plugin-opener` releases moving `secret-service` and `zbus` to `zbus >=6.9.0`.
3. Upgrade dev toolchain to `vitest >=4.1.12` and `jsdom` with `parse5 >=8.1.1` to clear all 6 dev-only `pnpm audit` findings without overrides.
