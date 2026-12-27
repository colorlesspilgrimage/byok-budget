# byok-budget

A privacy-first budgeting application powered by **Bring Your Own Key (BYOK)** AI inference.

> **Status: Planning only.** This repository intentionally contains research and an implementation plan, not application code yet.

## Product thesis

Most AI finance tools either bundle model access into an expensive subscription or route your financial data through the vendor's AI middleware. `byok-budget` flips that model:

- **Fully usable without AI.** Envelope/zero-based budgeting, manual entry, CSV import, rules, reports, and reconciliation all work deterministically and offline-first on your own machine or server.
- **BYOK inference, your choice of model.** Connect OpenAI, Anthropic, Google Gemini, OpenRouter, or any OpenAI-compatible local server (Ollama, LM Studio, llama.cpp). Optionally route cheap background tasks (categorization) and complex interactive tasks (budget planning) to different models.
- **AI proposes, code computes, you approve.** SQL/domain code computes every balance and budget figure. The model interprets, categorizes, explains, and drafts changes. Nothing touches the ledger without schema validation and explicit user confirmation, with one-click undo.
- **Data minimization by default.** Scope exactly what each AI feature can see, redact/pseudonymize sensitive fields, and send requests straight from your instance to your chosen provider—never through a project-operated proxy.

## Documents

- [Feature research](docs/FEATURE_RESEARCH.md) — competitive landscape, user needs, feature catalog, MoSCoW priorities, and cited sources.
- [Implementation plan](docs/IMPLEMENTATION_PLAN.md) — architecture, data model, BYOK inference layer, security model, milestones, testing/evals, risks, and open decisions.

## Working name & license

- Working name: **byok-budget** (rename before public launch if desired).
- License: TBD (AGPL-3.0 if open-source/self-hosted; decide before adding code).
