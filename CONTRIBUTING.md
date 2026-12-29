# Contributing to byok-budget

Thanks for considering a contribution. byok-budget is a local-first Tauri 2
desktop app: React 19 + TypeScript frontend in `src/`, Rust/SQLite core in
`src-tauri/`. Read the
[README](README.md) and the [docs index](docs/README.md) before making
non-trivial changes.

## Dev setup

Prerequisites (same as [Build from source](README.md#build-from-source)):

- **Node.js 22+** and **pnpm** (version pinned by `packageManager` in
  `package.json`)
- **Rust stable** (see `rust-version` in `src-tauri/Cargo.toml`, currently
  1.80) and Tauri 2 system libraries. On Debian/Ubuntu:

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

Run the checks that CI runs (`.github/workflows/ci.yml`):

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

# Documentation and release-script checks
python3 scripts/test_check_docs.py
python3 scripts/check_docs.py
python3 scripts/test_release_scripts.py
```

Optional live Plaid Sandbox and SimpleFIN Bridge smoke tests are ignored by
default and documented in [Tests & checks](README.md#tests--checks). Never
paste real credentials into committed files or issue reports.

## Repository conventions

- **Branches and PRs:** create a feature/fix branch off `main` (for example
  `feat/...`, `fix/...`, `docs/...`, `ci/...`) and open a pull request. Keep
  changes scoped and include the checks you ran in the PR description.
- **Commit messages:** use a short imperative summary with a conventional
  prefix such as `feat:`, `fix:`, `refactor:`, `docs:`, `test:`, `ci:`,
  `style:`, or `chore:` (e.g. `fix(plaid): ...`, `docs: ...`).
- **Docs front matter:** every `docs/**/*.md` file must start with YAML front
  matter containing at least `status:` and `verified:` (`scripts/check_docs.py`
  enforces this). `README.md` and `docs/**` relative links must resolve; run
  `python3 scripts/check_docs.py` after editing docs.
- **IPC contract:** keep the TypeScript `IpcBridge` interface, the
  `TAURI_COMMAND_ROUTES` table in `src/lib/ipc.ts`, the `MockIpc`
  implementation in `src/lib/mockIpc.ts`, and the Rust `#[ipc_command]`
  command wrappers in sync. `src/__tests__/tauriContract.test.ts` checks this
  contract; `#[ipc_command]` generates the thin Tauri wrapper from a local
  `_inner` function (`src-tauri/ipc-macro`).
- **Security invariants:** do not weaken the webview CSP, widen the IPC
  surface, bypass URL/SSRF validation, or log credentials. Secrets belong in
  the OS keychain / encrypted fallback vault only — never in SQLite, logs,
  backups, exports, or IPC payloads. See [SECURITY.md](SECURITY.md) and the
  README [Privacy & security model](README.md#privacy--security-model).
- **Never commit secrets or local data:** no API keys, `.env` / `.env.*`,
  `*.pem` / `*.key` / `*.p12` / `*.keystore`, `secrets.enc`, `budget.db` /
  `*.sqlite*`, or real bank/account data. These are ignored by `.gitignore`;
  use sandbox or synthetic values in tests and examples.
- **Tests:** add or update tests for behavior changes. Rust integration tests
  live under `src-tauri/tests/` (including `connectors_suite`), frontend
  tests under `src/__tests__/`.

## Reporting security issues

Do not open public issues for vulnerabilities — follow [SECURITY.md](SECURITY.md)
and use GitHub Security Advisories.
