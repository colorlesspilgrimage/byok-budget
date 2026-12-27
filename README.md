# byok-budget

A private, local desktop budgeting app powered by **Bring Your Own Key (BYOK)** AI inference, with **Plaid** bank connections.

> **Status: Planning only.** This repository intentionally contains research and implementation plans, not application code yet.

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

## Project metadata

- **Bundle identifier:** `com.byokbudget.app` (used for keychain namespace, deep-link scheme, and Tauri config).
- **License:** [MIT](LICENSE).
- **Distribution:** Unsigned desktop builds for v1 (macOS `.dmg`/`.app`, Windows `.msi`/NSIS, Linux AppImage/`.deb`), with user-facing first-launch instructions. Tauri's built-in updater uses its own updater artifact keypair (separate from OS code signing) so updates still verify integrity.
- **v1 targets:** macOS (Apple Silicon + Intel), Windows, and Linux.
