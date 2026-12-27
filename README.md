# byok-budget

A private, local desktop budgeting app powered by **Bring Your Own Key (BYOK)** AI inference, with **Plaid** bank connections.

> **Status: Milestone M0 complete.** Tauri 2 desktop shell, local SQLite migrations + pre-migration backups, OS keychain wrapper with encrypted-file fallback, typed IPC bridge + settings shell, and the M1 accounting specification are implemented. Full envelope ledger math lands in Milestone M1.

## Product thesis

- **Local desktop, your data stays on your machine.** Native-feeling desktop app (Tauri 2) storing your ledger in a local SQLite database. The full budgeting experience works offline with AI turned off.
- **BYOK AI inference.** Connect OpenAI, Anthropic, Google Gemini, OpenRouter, or a local OpenAI-compatible model server (Ollama, LM Studio, llama.cpp). Route cheap background categorization and complex budget planning to different models.
- **Plaid bank sync without a project middleman server.** Connect banks through Plaid using Plaid **Hosted Link** in your system browser and cursor-based `/transactions/sync` polling. Users supply their own Plaid API credentials (or a future optional token broker), and `access_token`s never leave the device except directly to Plaid.
- **Secrets stay in the OS keychain and Rust core.** LLM API keys, Plaid `secret`, and Plaid `access_token`s are stored in macOS Keychain / Windows Credential Manager / Linux Secret Service — never in the webview's JavaScript context or plain `localStorage`.
- **AI proposes, code computes, you approve.** Rust/SQL code computes every balance and budget figure. The model interprets, categorizes, explains, and drafts changes. Nothing touches the ledger without schema validation and explicit confirmation, with one-click undo.

## Documents

- [Feature research](docs/FEATURE_RESEARCH.md) — competitive landscape, user needs, feature catalog, MoSCoW priorities, Plaid vs. SimpleFIN context, and cited sources.
- [Implementation plan](docs/IMPLEMENTATION_PLAN.md) — Tauri/Rust/SQLite architecture, data model, BYOK inference layer, security model, milestones, testing/evals, and risks.
- [Plaid desktop integration design](docs/PLAID_DESKTOP.md) — Hosted Link + polling flow, `/transactions/sync` cursor algorithm, sign conventions, pending/removed handling, OAuth consent & re-auth, and Plaid plan/compliance notes.
- [Accounting specification](docs/ACCOUNTING.md) — Locked sign convention, envelope equations, credit-card payment envelopes, overspending policies, transfers, refunds, holds, reconciliation, and golden test scenarios (implemented in M1).

## Development (M0+)

Prerequisites: Node.js 22+, pnpm (`packageManager` in `package.json`), Rust stable, and Tauri 2 platform dependencies (`libwebkit2gtk-4.1-dev`, `libgtk-3-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libssl-dev`, `libdbus-1-dev`, `patchelf` on Debian/Ubuntu).

```bash
pnpm install --frozen-lockfile
pnpm tauri dev        # native desktop window (runs `pnpm dev` Vite server on :1420)
pnpm dev              # browser-only dev against in-memory mock IPC bridge
pnpm test:run         # Vitest UI / IPC unit tests
pnpm lint             # ESLint flat config (zero warnings)
pnpm typecheck        # tsc --noEmit (strict)
pnpm build            # frontend production bundle
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
pnpm tauri build --no-bundle   # compile release binary without OS bundle packaging
```

### Secrets & namespace conventions

- Keychain service name: `com.byokbudget.app` (`keyring` crate: macOS Keychain, Windows Credential Manager, Linux Secret Service via D-Bus).
- Startup probes the OS keychain with a bounded-time random write/read/delete roundtrip. If unavailable (e.g., headless/minimal Linux without Secret Service), the app falls back to `<app_data_dir>/secrets.enc`: AES-256-GCM ciphertexts per key (random 12-byte nonce + AAD bound to key name) with keys derived via Argon2id from a user passphrase and random 16-byte salt (`0600` file permissions). The fallback vault is reported as locked in Settings until the user enters a passphrase; never writes secrets in plaintext.
- `vault:<label>` namespace isolates user-tested vault labels (labels limited to `[A-Za-z0-9_.-]`, max 64 chars) from reserved namespaces such as `ai:` (LLM keys, M3) and `plaid:` (Plaid secrets/tokens, M5).
- Secret write IPC returns only `{ stored: true, last4 }`; raw secret values are never returned to the webview.

## Project metadata

- **Bundle identifier:** `com.byokbudget.app` (used for keychain namespace, deep-link scheme, and Tauri config).
- **License:** [MIT](LICENSE).
- **Distribution:** Unsigned desktop builds for v1 (macOS `.dmg`/`.app`, Windows `.msi`/NSIS, Linux AppImage/`.deb`), with user-facing first-launch instructions. Tauri's built-in updater uses its own updater artifact keypair (separate from OS code signing) so updates still verify integrity.
- **v1 targets:** macOS (Apple Silicon + Intel), Windows, and Linux.
