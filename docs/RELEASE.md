# Release & Updater Signing Guide (Maintainers)

This guide covers cutting **byok-budget `1.0.0`** (and subsequent releases) for the repository **`colorlesspilgrimage/byok-budget`**.

- **Bundle identifier / keychain service namespace:** `com.byokbudget.app`
- **Binary / product name:** `byok-budget`
- **Version source of truth (three files must match):**
  - `package.json` → `"version": "1.0.0"`
  - `src-tauri/Cargo.toml` → `[package] version = "1.0.0"` (run a `cargo check` so `src-tauri/Cargo.lock` is updated too)
  - `src-tauri/tauri.conf.json` → `"version": "1.0.0"`
- **License:** MIT (`LICENSE`)
- **OS code signing:** **none** (unsigned builds — do not configure Apple or Windows signing certificates)
- **Tauri Updater signing:** **minisign signatures** enabled via `TAURI_SIGNING_PRIVATE_KEY`, with public key pinned in `tauri.conf.json`.

For end-user installation, unsigned first-launch steps, backup/restore, and updater behavior, link users to **[`docs/USER_GUIDE.md`](USER_GUIDE.md)**.

---

## 1. Tauri Updater signing keypair

Tauri Updater does **not** rely on Apple or Windows code-signing certificates. Instead it verifies a minisign signature over each updater bundle (`.app.tar.gz`, NSIS `.exe`, `.AppImage`) against a public key compiled into the installed app.

### Generate the keypair (once, ever — guard the private key)

Generate the keypair **outside the git repository**. On the maintainer machine the canonical backup location is:

- Private key: `/home/samh/.config/byok-budget/updater-signing-private.key`
- Public key: `/home/samh/.config/byok-budget/updater-signing-private.key.pub`

Run from the repo root (or any directory with pnpm/Tauri CLI access):

```bash
install -d -m 0700 /home/samh/.config/byok-budget
pnpm tauri signer generate -w /home/samh/.config/byok-budget/updater-signing-private.key --force
chmod 0700 /home/samh/.config/byok-budget
chmod 0600 /home/samh/.config/byok-budget/updater-signing-private.key
```

**Password: empty.** At the interactive password prompts, press **Enter** without typing a password (both prompts). This matches the release workflow setting:

```yaml
TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ""
```

Verify permissions (`0600` on the `.key` file, `0700` on the directory) and save the `.pub` file safely too:

```bash
ls -ld /home/samh/.config/byok-budget
ls -l /home/samh/.config/byok-budget/updater-signing-private.key*
cat /home/samh/.config/byok-budget/updater-signing-private.key.pub
```

> **Note on `--force`:** passing `--force` overwrites an existing key file at that path. Only run with `--force` if you have intentionally generated a new keypair and understand the [rotation consequences](#3-key-rotation-consequences) — never overwrite your production updater key by accident.

### Back up the private key offline (multiple secure copies)

Keep **at least two or three encrypted offline copies** of `updater-signing-private.key` in separate secure locations (for example: an encrypted hardware USB drive in a safe, an encrypted password-manager secure note/attachment, and a second offline drive). Losing the private key means **you cannot sign updates that existing installs will accept** (see Key rotation below).

### GitHub Actions secret

Set the private key content as a GitHub Actions repository secret named **`TAURI_SIGNING_PRIVATE_KEY`** on `colorlesspilgrimage/byok-budget`:

- Via GitHub UI: **Settings → Secrets and variables → Actions → New repository secret** → Name: `TAURI_SIGNING_PRIVATE_KEY`, Secret: contents of `updater-signing-private.key`.
- Via `gh` CLI:
  ```bash
  gh secret set TAURI_SIGNING_PRIVATE_KEY \
    --repo colorlesspilgrimage/byok-budget \
    < /home/samh/.config/byok-budget/updater-signing-private.key
  ```

In `.github/workflows/release.yml` the build step passes it through environment variables:

```yaml
env:
  TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}
  TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ""
```

The workflow also sets `createUpdaterArtifacts: true` in `src-tauri/tauri.conf.json` (or passes the bundler's updater-artifact setting), so `pnpm tauri build` signs updater bundles during the build and emits `.sig` files next to them.

### Never commit the private key

- Keep the key **outside the repository** (under `~/.config/byok-budget/`), not in the repo root or `src-tauri/`.
- The repository `.gitignore` already ignores `*.key`, `*.pem`, `.env`, and `.env.*`. Still verify hygiene before committing:
  ```bash
  git check-ignore -v local-test.key    # should match .gitignore *.key (run inside repo)
  git ls-files | grep -E '\.(key|pem)$' && echo "ERROR: tracked key files found!" || echo "No tracked .key/.pem files"
  git status --short
  git grep -n "PRIVATE KEY" -- ':!*.lock' || true
  ```
  `git check-ignore` only works on paths inside the worktree, so test with a relative filename (never actually copy the real key into the repo).
- Never paste the private key into issue comments, release notes, `notes.md`, CI logs (`echo $TAURI_SIGNING_PRIVATE_KEY` is forbidden), or test fixtures.
- Release staging directories (`bundles-*`, staging output dirs) should live under `target/` or CI runner temp directories (which are ignored/ephemeral), never committed with generated `latest.json` or secrets.

---

## 2. `tauri.conf.json` updater & unsigned configuration

`src-tauri/tauri.conf.json` must contain the updater configuration and must **not** enable OS code signing:

```json
{
  "bundle": {
    "active": true,
    "createUpdaterArtifacts": true,
    "targets": "all"
  },
  "plugins": {
    "updater": {
      "pubkey": "<exact single-line contents of updater-signing-private.key.pub>",
      "endpoints": [
        "https://github.com/colorlesspilgrimage/byok-budget/releases/latest/download/latest.json"
      ],
      "windows": {
        "installMode": "passive"
      }
    }
  }
}
```

Key points:

- `plugins.updater.pubkey` must be the **public** key text (`.pub`), never the private key.
- Endpoint uses `releases/latest/download/latest.json` so stable clients automatically track the latest **stable** non-prerelease GitHub release.
- `windows.installMode: "passive"` runs the NSIS installer with a small passive progress window on update.
- `createUpdaterArtifacts: true` tells `pnpm tauri build` to emit the signed updater bundles and `.sig` files.
- **Unsigned builds — explicitly do NOT set any of these:**
  - Do **not** set macOS `bundle.macOS.signingIdentity` (do not configure `signingIdentity` at all; also do not set `APPLE_SIGNING_IDENTITY` / `APPLE_IDENTITY`).
  - Do **not** set Windows `bundle.windows.certificateThumbprint` or `digestAlgorithm` / custom signing command.
  - Do **not** set GitHub secrets/env vars such as `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_PROVISIONING_PROFILE`, `WINDOWS_CERTIFICATE`, or `WINDOWS_CERTIFICATE_PASSWORD` in the workflow.
  - Leaving these unset guarantees `tauri build` produces unsigned OS bundles while still producing **minisign-signed updater artifacts**.

---

## 3. Key rotation consequences

**`plugins.updater.pubkey` is pinned inside every shipped binary.**

If you generate a new updater keypair and change `pubkey` in `tauri.conf.json`:

- **Every already-installed older client still has the OLD public key.**
- Older clients will download the new release's updater bundle from GitHub, try to verify the new `.sig` against their embedded **old** public key, and **reject the update with an invalid signature error**. Auto-update is **broken for one hop** across key rotation — even though nothing is wrong with the release file itself.
- Users on the old key must **manually download the new release's OS installer from GitHub Releases** once (verifying `SHA256SUMS.txt`), then launch it over their existing install. Their SQLite database in the app data directory is preserved across reinstalling the OS app bundle.

Rules for avoiding or handling rotation:

1. **Never rotate casually.** Only rotate if the private key was lost (unrecoverably) or compromised.
2. **If private key was lost (not compromised):** generate a new pair, update `pubkey`, and clearly announce in release notes + README that users must install that version manually from GitHub Releases once. Keep older stable `latest.json` compatible if needed while transitioning.
3. **If private key was compromised:** rotate immediately, update `pubkey`, rotate the `TAURI_SIGNING_PRIVATE_KEY` GitHub secret, and publish a manual-install release explaining that earlier auto-updates must not be trusted to bridge the rotation. Audit releases for unauthorized artifacts.

---

## 4. Unsigned OS builds: trade-offs & trust model

### Trade-offs accepted for v1

- **Pros:** no Apple Developer Program annual fee, no Windows OV/EV Authenticode certificate cost or hardware-token/HSM requirement, no notarization credentials to manage, and a simpler reproducible CI build.
- **Cons (user-facing):**
  - **macOS Gatekeeper:** quarantined `.app` bundles trigger first-launch warnings ("cannot be opened because the developer cannot be verified" / "damaged"). Users bypass via right-click → **Open**, **System Settings → Privacy & Security → Open Anyway**, or `xattr -cr <path to .app>` if re-quarantined after an update.
  - **Windows SmartScreen:** unsigned NSIS installers show "Windows protected your PC" until users click **More info → Run anyway**.
  - **Linux:** `chmod +x` on AppImage and FUSE handling (`--appimage-extract-and-run`), plus trust in the download source/checksums.
- These exact instructions are in `notes.md` on every release, `README.md`, and **`docs/USER_GUIDE.md`** — always keep them in sync.

### Why updates remain cryptographically trustworthy

OS code signing and Tauri Updater signing solve different problems:

- **OS signing** vouches to macOS/Windows that the *publisher* is a verified identity (and affects quarantine/SmartScreen UI).
- **Tauri Updater minisign signing** vouches that an update bundle is byte-for-byte what the holder of the updater private key signed. The public key is pinned inside the already-running binary. Even if someone replaced release assets on GitHub without the private key, Tauri Updater rejects them for failing `.sig` verification.
- **`SHA256SUMS.txt`** additionally lets first-time downloaders verify OS installer downloads out-of-band against checksums published in the release. (First download is the trust-on-first-use step; after that, minisign verification is enforced by code.)

Do not weaken this model by trying to work around OS warnings with self-signed certs installed into user trust stores or `spctl --master-disable`.

---

## 5. How release CI works

Release builds run in the release workflow (`.github/workflows/release.yml`) on GitHub Actions.

### Triggers and permissions

1. **Tag push:** pushing tags matching `v*` (e.g. `v1.0.0`, `v1.0.0-rc.1`) runs both the `build` job and the `release` job, publishing a GitHub Release.
2. **Manual `workflow_dispatch`** from the GitHub Actions UI (`Actions → Release → Run workflow`):
   - **`publish_release`** (boolean, default **unchecked / `false`**): leave **unchecked** to run **only the `build` matrix job** (all 4 targets) and upload **`bundles-*` workflow artifacts** for verification — the `release` job is skipped via `if: github.event_name == 'push' || inputs.publish_release`, so **no GitHub release is created**.
   - **`release_tag`** (string, optional, must start with `v`): release tag used when manually dispatching from a branch/non-tag ref with `publish_release: true` (e.g. `v1.0.0` or `v1.0.0-rc.1`). When dispatched on a non-tag ref with `publish_release: true` and an empty `release_tag`, the release job fails closed with an error. On tag refs, `github.ref_name` is used and `release_tag` is ignored.
   - **Prefer tag pushes for official releases** so the tag, checkout SHA (`--target "${GITHUB_SHA}"`), and asset URLs in `latest.json` all line up unambiguously. When manually publishing with `release_tag` from `main`, make sure that tag points at the commit you are building.
- **Permissions & concurrency:** workflow default is `permissions: contents: read`; only the `release` job elevates to `contents: write` (for `GITHUB_TOKEN` publishing). Concurrency group is `release-${{ github.ref }}` with `cancel-in-progress: false` so a release build is never cancelled mid-flight by another run on the same ref.

### Build matrix (`build` job, `strategy.fail-fast: false`)

| `runs-on` | Target triple | `matrix.label` (artifact `bundles-<label>`) | `--bundles` passed to `pnpm tauri build` | Updater bundle(s) signed by `createUpdaterArtifacts: true` |
|---|---|---|---|---|
| `macos-15` | `aarch64-apple-darwin` | `macos-arm64` | `app,dmg` | `.dmg` installer plus prefixed `aarch64-byok-budget.app.tar.gz` + `.app.tar.gz.sig` (updater) |
| `macos-15-intel` | `x86_64-apple-darwin` | `macos-x64` | `app,dmg` | `.dmg` installer plus prefixed `x86_64-byok-budget.app.tar.gz` + `.app.tar.gz.sig` (updater) |
| `windows-latest` | `x86_64-pc-windows-msvc` | `windows-x64` | `msi,nsis` | NSIS `-setup.exe` and MSI `.msi` installers plus `-setup.exe` + `-setup.exe.sig` (updater artifact) |
| `ubuntu-22.04` | `x86_64-unknown-linux-gnu` | `linux-x64` | `appimage,deb` | `.AppImage` + `.AppImage.sig` (AppImage installer **and** updater artifact) plus `.deb` (**never** auto-updated) |

- `ubuntu-22.04` (rather than `ubuntu-latest`) is intentional: pinning to 22.04 keeps glibc and WebKitGTK runtime dependencies compatible with a wider range of Linux distributions.
- Each matrix job checks out, sets up pnpm and Node 22 (`cache: pnpm`), Rust stable with `targets: ${{ matrix.target }}`, `Swatinem/rust-cache@v2`, installs Linux `apt` dependencies on Ubuntu (`libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev libdbus-1-dev patchelf`), runs `pnpm install --frozen-lockfile`, and runs `pnpm typecheck` before building.
- Each matrix job invokes **`pnpm tauri build` directly** with `--target "${{ matrix.target }}"` and the per-OS `--bundles` listed above:
  - macOS: `pnpm tauri build --target "${{ matrix.target }}" --bundles app,dmg`
  - Windows: `pnpm tauri build --target "${{ matrix.target }}" --bundles msi,nsis`
  - Linux: `pnpm tauri build --target "${{ matrix.target }}" --bundles appimage,deb`
- The build step `env` sets `TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ""`, and `APPIMAGE_EXTRACT_AND_RUN: "1"`.
- Because `src-tauri/tauri.conf.json` has `"createUpdaterArtifacts": true` under `bundle`, `tauri build` emits updater bundles and `.sig` files during the build. Plain `.dmg`, `.msi`, and `.deb` files are user-facing installers/downloads, not updater bundles.

### Staging, artifact merge, manifest & publishing

The release job runs on `ubuntu-latest` after all four `build` jobs succeed (`needs: build`).

1. **Staging — `scripts/collect_bundles.py`** (in each matrix job):
   - Invoked as `python scripts/collect_bundles.py --target-dir target --target-triple "${{ matrix.target }}" --out-dir staged`.
   - Scans `target/<triple>/release/bundle` (and `target/release/bundle`), skips files inside `.app` bundles and uninstallers, and flattens primary installers, updater bundles, and matching `.sig` files into `staged/`.
   - **Arch-prefixes macOS bundles:** prefixes macOS `.dmg` and `.app.tar.gz` files (and `.sig` companions) with `aarch64-` or `x86_64-` derived from the target triple so the Apple Silicon and Intel builds (which share `productName` and `version`) never collide in the flat GitHub Release namespace.
   - Uploaded via **`actions/upload-artifact@v4`** with `name: bundles-${{ matrix.label }}` (`bundles-macos-arm64`, `bundles-macos-x64`, `bundles-windows-x64`, `bundles-linux-x64`), `path: staged/*`, and `if-no-files-found: error` (so an empty build fails loudly).

2. **Flat merge in the `release` job:**
   - `actions/download-artifact@v4` with `pattern: bundles-*`, `path: release-assets`, and `merge-multiple: true` flattens all four `bundles-*` artifacts into one directory `release-assets/` — every file ends up at the top level of the GitHub Release.

3. **Tag validation & manifest generation — `scripts/generate_release_manifest.py`:**
   - The workflow resolves `TAG` from `github.ref_name` on tag pushes (or `inputs.release_tag` on non-tag `workflow_dispatch`), requires non-empty and `v*` prefix, then runs:
     ```bash
     python3 scripts/generate_release_manifest.py \
       --assets-dir release-assets \
       --tag "${TAG}" \
       --repo "colorlesspilgrimage/byok-budget" \
       --out-dir out
     cp out/latest.json out/SHA256SUMS.txt release-assets/
     ```
   - The script generates three files into `out/`:
     - **`latest.json`** — Tauri v2 updater manifest with `version` (tag without leading `v`, e.g. `1.0.0` — it comes from the tag, not `package.json`, so keep versions in sync beforehand), short `notes` linking to the GitHub release page, UTC `pub_date` (`YYYY-MM-DDTHH:MM:SSZ`), and a `platforms` map with entries for **`darwin-aarch64`** (prefixed `aarch64-…app.tar.gz`), **`darwin-x86_64`** (prefixed `x86_64-…app.tar.gz`), **`linux-x86_64`** (prefers `.AppImage` with `.AppImage.sig` — Tauri 2.13+ output — then falls back to `.AppImage.tar.gz` with `.sig`), and **`windows-x86_64`** (preference order `.nsis.zip` → `-setup.exe` → `.exe.zip` → `.msi.zip`, matching only files with a non-empty `.sig`; bare `.msi` is excluded from updater entries because the updater's non-zip path expects a PE `.exe`, plus a `windows-x86_64-msvc` alias entry). Each entry contains `signature` (content of the `.sig` file) and `url` (`https://github.com/colorlesspilgrimage/byok-budget/releases/download/<tag>/<url-encoded filename>` pointing to the **updater bundle**, not `.dmg`/`.deb`).
     - **`SHA256SUMS.txt`** — SHA-256 hashes (basenames) over primary installers/updater bundles plus `latest.json` itself (excludes `.sig` files and uninstallers).
     - **`notes.md`** — release notes body with highlights, direct download links to every checksummed asset, `latest.json`/`SHA256SUMS.txt` links, unsigned first-launch instructions (macOS right-click Open / Open Anyway / `xattr -cr`; Windows SmartScreen More info → Run anyway for `.exe`/`.msi`; Linux AppImage `chmod +x` and `.deb` `apt install`), and SHA-256 verification commands (including `--ignore-missing`).
   - **Fails closed:** exits with status `1` before publishing if **any** of the four required platform targets lacks its updater asset or matching `.sig` file (and also errors on conflicting duplicate filenames). It prints scanned asset diagnostics on failure.
   - Logic for `collect_bundles.py` and `generate_release_manifest.py` is covered by local unit tests in **`scripts/test_release_scripts.py`** — run them before every release.

4. **Publishing — `gh release create` (or idempotent update on re-run):**
   - Runs with `GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}` and `--repo colorlesspilgrimage/byok-budget`.
   - Computes `PRERELEASE_ARGS=()` for tags without `-`, or `PRERELEASE_ARGS=(--prerelease --latest=false)` **whenever `TAG` contains `-`** (e.g. `v1.0.0-rc.1`). Keeping `--latest=false` is **essential**: without it GitHub could move `/releases/latest` to the release candidate, causing **stable users' auto-updaters** (whose endpoint is `https://github.com/colorlesspilgrimage/byok-budget/releases/latest/download/latest.json`) to install an RC.
   - If `gh release view "${TAG}"` finds an existing release (e.g. re-running a partially failed publish): it runs `gh release edit` (title `byok-budget ${TAG}`, `--notes-file out/notes.md`) and `gh release upload ... --clobber`. Otherwise it creates the release fresh:
     ```bash
     gh release create "${TAG}" release-assets/* \
       --repo colorlesspilgrimage/byok-budget \
       --title "byok-budget ${TAG}" \
       --notes-file out/notes.md \
       --target "${GITHUB_SHA}" \
       "${PRERELEASE_ARGS[@]}"
     ```
   - `notes.md` is used as the release **body** via `--notes-file` (not uploaded as a separate asset), while `latest.json`, `SHA256SUMS.txt`, installers, updater bundles, and `.sig` files are uploaded from `release-assets/`.
   - **Maintainer note on `--clobber` re-runs:** `gh release edit` updates title/notes but does not pass `--prerelease` or `--latest=false`. If you ever convert an existing draft/prerelease between prerelease and stable, verify the GitHub release's prerelease / "latest" settings on the GitHub release page so `/releases/latest` stays on a stable tag.

---

## 6. Cutting a release

### A. Pre-flight checks (local)

1. Ensure `package.json`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json` all have the exact release version (`1.0.0` for tag `v1.0.0` — strip the leading `v` when comparing):

   ```bash
   VERSION="1.0.0"
   node -p "require('./package.json').version"            # must print 1.0.0
   grep -m1 '^version = ' src-tauri/Cargo.toml            # version = "1.0.0"
   node -p "JSON.parse(require('fs').readFileSync('src-tauri/tauri.conf.json','utf8')).version"  # 1.0.0
   grep -A5 '"updater"' src-tauri/tauri.conf.json
   ```

2. Confirm `TAURI_SIGNING_PRIVATE_KEY` GitHub secret is set and `.pub` matches the private key currently used to sign (e.g. test-sign a dummy string locally with the private key and verify against `tauri.conf.json` `pubkey`, or compare against your archived `.pub` backup).

3. Run all local quality and release-script checks:

   ```bash
   pnpm install --frozen-lockfile
   pnpm lint
   pnpm typecheck
   pnpm test:run
   pnpm build

   cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
   cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
   cargo test --manifest-path src-tauri/Cargo.toml

   python3 scripts/test_release_scripts.py
   ```

4. Open a release PR bumping any mismatched versions, **merge to `main`**, and pull `main` locally. Never tag an unmerged feature branch or dirty working tree for an official release.

### B. Dry-run build before tagging (no GitHub release created)

Use **GitHub → Actions → release workflow → Run workflow** (`workflow_dispatch`):

- Branch/ref: `main` (or the release commit SHA).
- `publish_release`: **leave unchecked (`false`)**.
- `release_tag`: leave blank (it is ignored when `publish_release` is unchecked).

This builds **all 4 targets** on the real macOS/Windows/Linux runners and uploads **`bundles-*` workflow artifacts** (retention-limited GitHub Actions artifacts — **not** a GitHub Release). Download them and inspect:

- All expected installers exist and are non-trivial size.
- macOS `aarch64` and `x86_64` bundles have distinct, non-colliding filenames.
- Every updater bundle has a matching `.sig` file (`aarch64-…app.tar.gz`, `x86_64-…app.tar.gz`, `…-setup.exe`, `….AppImage` with 4 `.sig` files).
- Unsigned build (no Apple signing/notarization errors, no Windows cert signing errors), while `.sig` files are produced (Tauri updater signing worked).

### C. Tag and push (official release)

Once merged to `main` and verified on CI:

```bash
git checkout main
git pull origin main

# Stable release (no '-' in tag -> marked Latest, updater endpoint serves it)
git tag v1.0.0
git push origin v1.0.0
```

For a release candidate or beta, use a tag **with `-`** (publishes with `--prerelease --latest=false`, leaving stable `latest.json` untouched):

```bash
git tag v1.0.0-rc.1
git push origin v1.0.0-rc.1
```

### D. Manual `workflow_dispatch` publishing vs. tag pushes

- **Tag push (recommended):** source commit and tag are guaranteed to match; `gh release create` runs for that tag; asset URLs in `latest.json` are deterministic (`.../releases/download/<tag>/<filename>`).
- **Manual `workflow_dispatch` with `publish_release` checked:** on a non-tag ref you must supply `release_tag` (e.g. `v1.0.0` or `v1.0.0-rc.1`, starting with `v`) so `latest.json` URLs and `gh release create` agree on the tag. Only run on a commit on `main` and verify the version strings in `package.json`, `Cargo.toml`, and `tauri.conf.json` match `release_tag` yourself: `generate_release_manifest.py` derives `latest.json`'s `version` from the **tag** and enforces asset + `.sig` completeness for all 4 platforms, not `package.json` equality.

### E. Monitor CI to completion

Watch the release workflow run until all stages succeed:
1. 4-matrix `pnpm tauri build` with updater artifact signing.
2. `collect_bundles.py` staging + `upload-artifact@v4` (`bundles-*`).
3. `download-artifact@v4` flat merge + `generate_release_manifest.py` (all-4-platform asset+`.sig` assertion) + `SHA256SUMS.txt` + `notes.md`.
4. `gh release create` (with `--prerelease --latest=false` iff tag contains `-`).

---

## 7. Post-release verification checklist

Do this on the actual published GitHub Release page (`https://github.com/colorlesspilgrimage/byok-budget/releases/tag/v1.0.0`), not just locally.

### Assets and manifest

- [ ] Release is marked **Latest** for `v1.0.0` (or **Pre-release** and not Latest for `v1.0.0-rc.x`), with release notes rendered (from `out/notes.md`) including unsigned first-launch instructions and download links.
- [ ] Release assets include macOS Apple Silicon + Intel bundles, Windows NSIS `.exe` and `.msi` installers, Linux `.AppImage` and `.deb` packages, updater bundles and `.sig` files, **`latest.json`**, and **`SHA256SUMS.txt`**.
- [ ] `https://github.com/colorlesspilgrimage/byok-budget/releases/latest/download/latest.json` downloads for a stable release and has:
  - `"version": "1.0.0"` (matches tag without `v`),
  - platform entries `darwin-aarch64`, `darwin-x86_64`, `linux-x86_64`, and `windows-x86_64` (plus `windows-x86_64-msvc`),
  - non-empty `signature` values and `url` values that return HTTP 200 when fetched.

### Checksum verification

- [ ] In a clean temp directory with downloaded assets + `SHA256SUMS.txt`:
  ```bash
  # macOS
  shasum -a 256 -c SHA256SUMS.txt
  # Linux
  sha256sum -c SHA256SUMS.txt
  ```
  All checked files print `OK`. (If you only downloaded your own platform's installer plus `SHA256SUMS.txt` rather than all release files, pass `--ignore-missing` — or also download `latest.json`, since `SHA256SUMS.txt` hashes `latest.json` too.)

### Clean install & unsigned first launch on each OS

- [ ] **macOS (Apple Silicon and/or Intel on matching machine):** open `.dmg`, copy `.app` to `/Applications`, right-click → **Open** (and if needed `xattr -cr`), launch onboarding on a fresh user/data dir. Settings → System health reports App version `1.0.0` and Database Ready.
- [ ] **Windows:** run NSIS installer through SmartScreen (**More info → Run anyway**), launch `byok-budget`, verify Settings version `1.0.0`.
- [ ] **Linux:** run `.AppImage` (`chmod +x`, plus verify `--appimage-extract-and-run` fallback on a FUSE-less environment) **and** install `.deb` (`sudo apt install ./...deb`). Launch both and verify version `1.0.0`.

### In-app updater end-to-end (minisign verification & user control)

Test with a **previous build signed by the same updater private key** (e.g. prior stable `0.9.x`/previous release or an earlier test release — if none exists with matching schema, publish an RC/beta or test build first and bump from it):

- [ ] Create an encrypted `.bbkp` backup from inside the app before testing updates (safety habit + tests backup creation).
- [ ] Install the previous build on macOS (`.app` in `/Applications`, not running from DMG), Windows (NSIS), and Linux (**AppImage**, since `.deb` intentionally has no updater).
- [ ] In Settings → Updates, leave `auto_check_updates` unchecked and click **`Check for updates`** → expect **`Version 1.0.0 available`** with release notes and **`Download and restart`**.
- [ ] Click **`Download and restart`**: progress bar advances, minisign signature verifies (a corrupted `.sig` or tampered bundle must fail and refuse to install — worth testing on one platform by temporarily verifying failure handling in a non-production test), and the app relaunches into **`1.0.0`** with existing budgets, settings, and transactions intact.
- [ ] Windows passive installer flow (`installMode: "passive"`) completes without manual wizard steps.
- [ ] Optional check: enable `auto_check_updates` on the previous build → restart → verify a small dismissible **`Update available`** pill appears in the header linking to Settings, and **nothing downloads without clicking** `Download and restart`.
- [ ] On Linux `.deb` build, verify documentation/updater behavior does not silently fail or brick install (`.deb` users install the new `.deb` manually).
- [ ] On macOS after an in-app update, test first launch Gatekeeper behavior and document/verify the `xattr -cr` recovery note.

### Update rollback (installing the previous release over the new one)

- [ ] Make sure you have a fresh `.bbkp` backup first (or a copy of `budget.db` with the app closed).
- [ ] Download the **previous version's installer** from GitHub Releases and install it over `1.0.0`:
  - macOS: replace `/Applications/byok-budget.app` with the older `.app`.
  - Windows: run the older NSIS `.exe` installer.
  - Linux AppImage: run the older `.AppImage` file.
- [ ] Launch and verify the app opens, ledger balances are intact, and you understand any migration limits: **only roll back across releases whose SQLite migrations are backward-readable** (additive migrations are fine; if a future release adds destructive/non-reversible migrations, warn prominently in that release's notes that downgrading requires restoring the pre-update/pre-migration database snapshot or `.bbkp` backup). Reinstall `1.0.0` afterward so testing ends on the current release.

### Prerelease isolation check (when releasing an RC after a stable exists)

- [ ] Publish `v1.0.0-rc.N` and confirm its release page shows **Pre-release** and **Latest** badge moves/stays on the stable release.
- [ ] `curl -sL https://github.com/colorlesspilgrimage/byok-budget/releases/latest/download/latest.json | grep '"version"'` still reports the **stable** version, not `-rc.N`.
- [ ] Bootstrap note: before the **very first stable release** (`v1.0.0`) exists, `/releases/latest` has no stable release to serve `latest.json` from (updater checks on RCs will report an error/404 until `v1.0.0` is published as Latest — expected and harmless).

---

## 8. Useful links

- End-user guide (install, unsigned warnings, backups, Plaid, BYOK, troubleshooting): [`docs/USER_GUIDE.md`](USER_GUIDE.md)
- Locked accounting equations: [`docs/ACCOUNTING.md`](ACCOUNTING.md)
- Plaid architecture and live verification steps: [`docs/PLAID_DESKTOP.md`](PLAID_DESKTOP.md), [`docs/PLAID_SPIKE.md`](PLAID_SPIKE.md)
- Tauri Updater docs: <https://v2.tauri.app/plugin/updater/>
- Plaid billing and OAuth docs: <https://plaid.com/docs/account/billing/>, <https://plaid.com/docs/link/oauth/>

## Pre-v1 security and operational limits

- **Import/export bounds:** full JSON backup import is capped at **128 MiB**; encrypted `.bbkp` create/inspect/restore is capped at **512 MiB**; CSV import is capped at **64 MB / 200,000 rows** (parsed outside DB transactions). CSV exports prefix a `'` on formula-like leading characters (`=`, `+`, `-`, `@`, `\t`, `\r`, or leading whitespace followed by those) in text cells only.
- **AI/provider network bounds:** non-streaming AI 2xx JSON bodies are capped at **32 MiB**, provider error bodies at **1 MiB**, undelimited SSE buffers at **8 MiB**, cumulative streamed text/tool-call JSON at **32 MiB**, and Plaid HTTP bodies at **64 MiB**. User chat messages are capped at **32,000 characters**. Truncated structured outputs return `AiError::TruncatedOutput` with actual prompt/completion token counts so usage and monthly cost caps record them consistently.
- **Ledger UI:** Transactions list uses 100-row pages with a 300 ms search debounce. Background job dispatcher/cancel polling sleeps 2 s (immediate wake via in-process notify/token still applies).
- **Secrets & CSP:** the production CSP does not allow `ws://localhost:1420` (Tauri injects dev WebSocket URLs only in dev builds). Encrypted vault master keys are zeroized on drop/lock, and a second `unlock` call verifies the passphrase against the vault verifier. Plaid token structs redact tokens in `Debug` output, and budget-plan `<user_preferences>`/allowlist text neutralizes `<`/`>` characters to prevent tag breakout.
