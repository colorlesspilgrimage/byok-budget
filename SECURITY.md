# Security Policy

byok-budget is a local-first desktop budgeting app that stores bank and AI
credentials in the operating system keychain (or an encrypted Linux fallback
vault). We take reports about credential handling and the desktop security
boundary seriously.

## Supported versions

| Version | Supported |
| --- | --- |
| 1.x (current: 1.0.0) | Yes |
| Pre-1.0 / unreleased commits | No |

Only the latest 1.x release receives security fixes. There is no extended
support for older installers; users on unsigned OS builds should update to the
latest release (verified with `SHA256SUMS.txt` and the Tauri minisign updater
signature).

## Reporting a vulnerability

**Do not open a public GitHub issue for security vulnerabilities.** Public
issues are visible to everyone and may expose users before a fix is available.

Report privately through GitHub Security Advisories:

1. Go to the [Security tab](https://github.com/colorlesspilgrimage/byok-budget/security).
2. Click **Report a vulnerability** (this opens a private advisory at
   `https://github.com/colorlesspilgrimage/byok-budget/security/advisories/new`).
3. Include affected version, platform, reproduction steps, and impact. Do not
   include real API keys, Plaid secrets/access tokens, SimpleFIN setup tokens
   or Access URLs, or real account data — use sandbox/test values or redact.

We will acknowledge the report, investigate, and coordinate disclosure through
the advisory. No bug bounty program is offered.

## Scope

In scope:

- **Credential handling:** storage and retrieval of Plaid secrets/access
  tokens, SimpleFIN setup tokens/Access URLs, and AI API keys/OAuth tokens
  (OS keychain / encrypted Linux fallback vault), leakage of secrets into
  SQLite, logs, exports, backups, IPC payloads, or the webview, and the
  subscription OAuth/import/refresh flows.
- **Webview and IPC boundary:** the strict Content Security Policy (no remote
  or `unsafe-inline` scripts), the narrow validated Tauri IPC surface,
  `openExternalHttpsUrl` URL allowlisting, and filesystem/path handling around
  backup/export/import.
- **Network and SSRF guards:** validation of user-supplied AI endpoints and
  SimpleFIN/Plaid URLs (HTTPS/public-host checks, blocked loopback/link-local/
  metadata addresses, private-network opt-in), and direct-connection
  assumptions (no middleman server).
- **Updater and release integrity:** Tauri updater minisign signature
  verification against the pinned public key, `latest.json`/update channel
  handling, and release manifest/checksum generation scripts.
- **Encrypted backups:** Argon2id + AES-256-GCM `.bbkp` backup format
  (`BBKP0001`) and restore/pre-restore snapshot handling.
- **Local data protection:** `budget.db` file permissions, undo/batch
  invariants, and CSV/JSON import parsing of untrusted files.

Out of scope / known design constraints (documented, not vulnerabilities by
themselves):

- `budget.db` is not SQLCipher-encrypted in v1 — full-disk encryption
  (FileVault / BitLocker / LUKS) is recommended.
- Release installers are intentionally unsigned by Apple/Microsoft; updater
  bundles are verified with minisign and `SHA256SUMS.txt` is provided.
- A forgotten encrypted-backup or Linux vault passphrase cannot be recovered.
- Vulnerabilities in third-party dependencies that require running untrusted
  test code on a developer machine (the v1.0.0 audit reachability notes live
  in [`docs/archive/SECURITY_AUDIT.md`](docs/archive/SECURITY_AUDIT.md)) are
  tracked but may be deferred with documented rationale.
- Subscription OAuth usage is subject to each provider's Terms of Service; the
  app shows an explicit disclaimer and acknowledgement in the UI.

See the README's [Privacy & security model](README.md#privacy--security-model)
and [`docs/archive/SECURITY_AUDIT.md`](docs/archive/SECURITY_AUDIT.md) for the
current architecture and v1.0.0 audit results.
