#!/usr/bin/env python3
"""Generate Tauri v2 updater manifest (latest.json), SHA256SUMS, and release notes.

Stdlib-only. Requires signed updater assets + matching `.sig` files for all four
primary targets: darwin-aarch64, darwin-x86_64, linux-x86_64, windows-x86_64.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import urllib.parse
from datetime import datetime, timezone
from pathlib import Path

REPO_DEFAULT = "colorlesspilgrimage/byok-budget"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def is_primary_installer_for_checksum(name: str) -> bool:
    if name.endswith(".sig"):
        return False
    lower = name.lower()
    if "uninstall" in lower:
        return False
    return lower.endswith(
        (
            ".dmg",
            ".app.tar.gz",
            ".msi",
            "-setup.exe",
            ".nsis.zip",
            ".exe.zip",
            ".msi.zip",
            ".appimage",
            ".appimage.tar.gz",
            ".deb",
        )
    )


def build_notes_md(
    tag: str,
    version: str,
    repo: str,
    platform_entries: dict[str, dict[str, str]],
    checksum_names: list[str],
) -> str:
    release_url = f"https://github.com/{repo}/releases/tag/{tag}"
    latest_json_url = (
        f"https://github.com/{repo}/releases/download/{tag}/latest.json"
    )
    sha256_url = (
        f"https://github.com/{repo}/releases/download/{tag}/SHA256SUMS.txt"
    )

    installer_links = []
    for fname in sorted(checksum_names):
        if fname == "latest.json":
            continue
        url = f"https://github.com/{repo}/releases/download/{tag}/{urllib.parse.quote(fname)}"
        installer_links.append(f"- [`{fname}`]({url})")

    notes = f"""# byok-budget {version}

Local-first envelope budgeting for desktop — your data stays on your machine unless you choose to connect a bank or AI provider.

Release page: {release_url}

## Highlights

- **Local-first envelope budgeting** — zero-based envelopes, transactions, and balances stored locally on your device; no account required.
- **CSV import & rules** — import bank/credit-card CSV exports and automatically categorize transactions with custom rules.
- **Optional BYOK AI** — bring your own OpenAI-compatible API key for AI-assisted categorization and insights; completely optional.
- **Plaid sync** — connect supported banks and credit cards directly from the desktop app for automatic transaction syncing.
- **Guided onboarding** — quick first-run setup to create your budget, accounts, and envelopes.
- **Built-in auto-updater** — Tauri v2 updater with minisign signature verification against embedded update keys.

## Downloads

{chr(10).join(installer_links)}

Also download [`latest.json`]({latest_json_url}) and [`SHA256SUMS.txt`]({sha256_url}) into the same folder if you want to verify all listed checksums without `--ignore-missing`.

## First-launch instructions (unsigned v1.0 builds)

Version 1.0 builds are **not signed or notarized with Apple Developer or Windows EV certificates**. They are still verified by the Tauri updater via minisign signatures (see below). When launching for the first time:

### macOS (`.dmg` or `.app.tar.gz`)

1. Open the `.dmg` and drag **byok-budget** into `/Applications` (or extract the `.app.tar.gz` archive).
2. **Right-click (or Control-click) `byok-budget.app` -> Open -> Open** in the dialog. If macOS still blocks it, open **System Settings -> Privacy & Security** and click **Open Anyway** next to byok-budget.
3. Alternatively, from Terminal remove the quarantine attribute:
   ```sh
   xattr -cr /Applications/byok-budget.app
   ```

### Windows (`.exe` NSIS setup or `.msi`)

1. Run the downloaded `-setup.exe` (or `.msi`).
2. If Windows SmartScreen appears ("Windows protected your PC"), click **More info**, then click **Run anyway**.

### Linux (`.AppImage` or `.deb`)

- **AppImage** — mark executable and run:
  ```sh
  chmod +x byok-budget_*.AppImage
  ./byok-budget_*.AppImage
  ```
- **Debian/Ubuntu (`.deb`)** — install with apt so dependencies are resolved:
  ```sh
  sudo apt install ./byok-budget_*_amd64.deb
  ```

## Verifying SHA-256 checksums

Download `SHA256SUMS.txt` (and `latest.json` if not using `--ignore-missing`) into the directory containing your downloaded installer(s), then run:

- **macOS**:
  ```sh
  shasum -a 256 -c SHA256SUMS.txt
  # Or only check files present in this folder:
  shasum -a 256 -c --ignore-missing SHA256SUMS.txt
  ```
- **Linux**:
  ```sh
  sha256sum -c SHA256SUMS.txt
  # Or only check files present in this folder:
  sha256sum -c --ignore-missing SHA256SUMS.txt
  ```
- **Windows (PowerShell)** — compute the hash of an installer and compare the hex digest with the matching line in `SHA256SUMS.txt`:
  ```powershell
  Get-FileHash -Algorithm SHA256 .\\byok-budget_*-setup.exe
  Select-String -Path .\\SHA256SUMS.txt -Pattern "setup.exe"
  ```

`SHA256SUMS.txt` lists two spaces between each 64-character lowercase SHA-256 hex digest and the flat release filename. It covers all primary installers plus `latest.json`; updater `.sig` files and `SHA256SUMS.txt` itself are not hashed.

## Updater signatures

- `latest.json` is the Tauri v2 updater manifest. Each platform entry contains a minisign `signature` and the HTTPS `url` of the updater archive.
- The app embeds the Tauri updater **public key** and verifies the downloaded archive's minisign signature before installing an update. This protects update integrity independently of Apple/Windows code signing.
- Updater entries are published for `darwin-aarch64`, `darwin-x86_64`, `linux-x86_64` (AppImage), and `windows-x86_64` (with the `windows-x86_64-msvc` alias). Linux `.deb` packages are installer-only and are not part of the Tauri auto-updater flow.

## Documentation

See the full [User Guide](https://github.com/{repo}/blob/main/docs/USER_GUIDE.md) for budgeting workflows, CSV rules, BYOK AI setup, Plaid configuration, and updater details.
"""
    _ = platform_entries  # kept for future per-platform notes expansion
    return notes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets-dir", required=True, help="Directory containing staged release assets")
    parser.add_argument("--tag", required=True, help="Release tag, e.g. v1.0.0")
    parser.add_argument("--repo", default=REPO_DEFAULT, help="GitHub owner/repo")
    parser.add_argument("--out-dir", default="out", help="Output directory for manifest files")
    args = parser.parse_args()

    tag = args.tag.strip()
    version = tag[1:] if tag.startswith("v") else tag
    if not tag or not version:
        print(f"ERROR: Invalid tag '{args.tag}': version must not be empty.", file=sys.stderr)
        return 1

    assets_dir = Path(args.assets_dir)
    if not assets_dir.is_dir():
        print(f"ERROR: Assets directory '{assets_dir}' does not exist.", file=sys.stderr)
        return 1

    # Map basename -> file path. Prefer shallower files on duplicate basenames.
    files = sorted(
        (p for p in assets_dir.rglob("*") if p.is_file()),
        key=lambda p: (len(p.relative_to(assets_dir).parts), str(p)),
    )
    by_name: dict[str, Path] = {}
    for path in files:
        by_name.setdefault(path.name, path)

    all_names = sorted(by_name)

    def find_pair(predicate, exclude: set[str] | None = None) -> tuple[str, str] | None:
        exclude = exclude or set()
        for name in all_names:
            if name in exclude or name.endswith(".sig"):
                continue
            if predicate(name) and f"{name}.sig" in by_name:
                sig_text = by_name[f"{name}.sig"].read_text(encoding="utf-8").strip()
                if sig_text:
                    return name, sig_text
        return None

    # 1. darwin-aarch64
    darwin_arm = find_pair(
        lambda n: n.lower().endswith(".app.tar.gz")
        and ("aarch64" in n.lower() or "arm64" in n.lower())
    )
    darwin_arm_used = {darwin_arm[0]} if darwin_arm else set()

    # 2. darwin-x86_64
    darwin_x64 = find_pair(
        lambda n: n.lower().endswith(".app.tar.gz")
        and ("x86_64" in n.lower() or "x64" in n.lower()),
        exclude=darwin_arm_used,
    )

    # 3. linux-x86_64 (real Tauri 2.13+ emits signed .AppImage directly; fall back to .AppImage.tar.gz)
    linux_pair = find_pair(lambda n: n.lower().endswith(".appimage"))
    if linux_pair is None:
        linux_pair = find_pair(lambda n: n.lower().endswith(".appimage.tar.gz"))

    # 4. windows-x86_64 updater archive / installer with matching .sig:
    # real Tauri 2.13+ signs the NSIS PE installer directly (-setup.exe + .sig).
    # Plain .msi is excluded from updater entries because tauri-plugin-updater's
    # non-zip path expects a PE executable (use NSIS or .msi.zip for MSI updates).
    windows_pair = find_pair(lambda n: n.lower().endswith(".nsis.zip"))
    if windows_pair is None:
        windows_pair = find_pair(
            lambda n: n.lower().endswith(".exe") and "setup" in n.lower()
        )
    if windows_pair is None:
        windows_pair = find_pair(lambda n: n.lower().endswith(".exe.zip"))
    if windows_pair is None:
        windows_pair = find_pair(lambda n: n.lower().endswith(".msi.zip"))

    found = {
        "darwin-aarch64": darwin_arm,
        "darwin-x86_64": darwin_x64,
        "linux-x86_64": linux_pair,
        "windows-x86_64": windows_pair,
    }
    missing = [key for key, pair in found.items() if pair is None]
    if missing:
        print(
            "ERROR: Missing updater asset and/or matching '.sig' file for required "
            f"platform(s): {', '.join(missing)}.",
            file=sys.stderr,
        )
        print(f"Assets scanned in {assets_dir} ({len(all_names)} files):", file=sys.stderr)
        for name in all_names:
            has_sig = f"{name}.sig" in by_name if not name.endswith(".sig") else None
            extra = f" (sig present: {has_sig})" if has_sig is not None else ""
            print(f"  - {name}{extra}", file=sys.stderr)
        return 1

    def make_entry(pair: tuple[str, str]) -> dict[str, str]:
        filename, signature = pair
        encoded_name = urllib.parse.quote(filename)
        url = f"https://github.com/{args.repo}/releases/download/{tag}/{encoded_name}"
        return {"signature": signature, "url": url}

    platforms = {
        "darwin-aarch64": make_entry(darwin_arm),
        "darwin-x86_64": make_entry(darwin_x64),
        "linux-x86_64": make_entry(linux_pair),
        "windows-x86_64": make_entry(windows_pair),
    }
    platforms["windows-x86_64-msvc"] = dict(platforms["windows-x86_64"])

    release_page_url = f"https://github.com/{args.repo}/releases/tag/{tag}"
    manifest = {
        "version": version,
        "notes": f"byok-budget {version} — release notes and install instructions: {release_page_url}",
        "pub_date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": platforms,
    }

    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    latest_json_path = out_dir / "latest.json"
    latest_json_path.write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )

    # Build SHA256SUMS.txt over primary installers + latest.json (basenames only).
    hashes: dict[str, str] = {}
    for path in files:
        if is_primary_installer_for_checksum(path.name):
            if path.name in hashes and hashes[path.name] != sha256_file(path):
                print(
                    f"ERROR: Conflicting contents for duplicate filename '{path.name}' "
                    "while computing SHA256SUMS.txt.",
                    file=sys.stderr,
                )
                return 1
            hashes[path.name] = sha256_file(path)
    hashes["latest.json"] = sha256_file(latest_json_path)

    sha_lines = [
        f"{hashes[name]}  {name}\n" for name in sorted(hashes)
    ]
    (out_dir / "SHA256SUMS.txt").write_text("".join(sha_lines), encoding="utf-8")

    notes_md = build_notes_md(tag, version, args.repo, platforms, sorted(hashes))
    (out_dir / "notes.md").write_text(notes_md, encoding="utf-8")

    print(f"Wrote {latest_json_path}, {out_dir / 'SHA256SUMS.txt'}, and {out_dir / 'notes.md'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
