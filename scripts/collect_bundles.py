#!/usr/bin/env python3
"""Collect Tauri release bundles into a flat staging directory.

Stdlib-only. Scans both `<target-dir>/<triple>/release/bundle` (when
`--target-triple` is given) and `<target-dir>/release/bundle`, collects primary
installers and matching Tauri updater `.sig` signatures, and flattens them into
`--out-dir`. macOS `.dmg` and `.app.tar.gz` (and their `.sig`) files are prefixed
with `aarch64-` or `x86_64-` derived from the target triple so multi-arch
macOS artifacts never collide in a flat GitHub Release namespace.
"""

from __future__ import annotations

import argparse
import os
import sys
from pathlib import Path


def is_inside_app_bundle(path: Path) -> bool:
    return any(part.lower().endswith(".app") for part in path.parts[:-1])


def is_macos_artifact(name: str) -> bool:
    lower = name.lower()
    return lower.endswith(".dmg") or lower.endswith(".app.tar.gz") or lower.endswith(
        ".app.tar.gz.sig"
    )


def is_primary_artifact(path: Path) -> bool:
    """Return True for primary installer / updater bundle files (not .sig)."""
    name = path.name
    lower = name.lower()
    parent_lower = path.parent.name.lower()

    if is_inside_app_bundle(path):
        return False

    # Windows updater archives (real tauri-bundler 2.x outputs `.nsis.zip` and `.msi.zip`)
    if lower.endswith((".nsis.zip", ".exe.zip", ".msi.zip")):
        return True

    # macOS installers / updater archive
    if lower.endswith(".dmg") or lower.endswith(".app.tar.gz"):
        return True

    # Windows MSI installer
    if lower.endswith(".msi"):
        return True

    # Windows NSIS setup executable (never uninstallers)
    if lower.endswith(".exe"):
        if "uninstall" in lower or "__uninstall" in lower:
            return False
        if lower.endswith("-setup.exe") or parent_lower == "nsis":
            return True
        return False

    # Linux installer / updater formats (.deb intentionally has no updater sig)
    if lower.endswith((".appimage", ".appimage.tar.gz", ".deb")):
        # tauri-bundler downloads linuxdeploy tooling AppImages into bundle/appimage/;
        # never ship or checksum those build tools as release assets.
        if lower.startswith("linuxdeploy"):
            return False
        return True

    return False


def is_sig_for_bundle(path: Path, collected_source_basenames: set[str]) -> bool:
    name = path.name
    if not name.endswith(".sig"):
        return False
    if is_inside_app_bundle(path):
        return False
    stem = name[: -len(".sig")]
    if stem in collected_source_basenames:
        return True
    lower_stem = stem.lower()
    return lower_stem.endswith(
        (
            ".app.tar.gz",
            ".msi.zip",
            ".exe.zip",
            ".nsis.zip",
            ".appimage",
            ".appimage.tar.gz",
        )
    )


def print_bundle_trees(bundle_roots: list[Path], target_dir: Path) -> None:
    print("Bundle directory tree diagnostics:", file=sys.stderr)
    seen_any = False
    for root in bundle_roots:
        if root.exists():
            seen_any = True
            print(f"  {root}:", file=sys.stderr)
            for current_root, dirs, files in os.walk(root):
                dirs.sort()
                files.sort()
                rel_depth = len(Path(current_root).relative_to(root).parts)
                indent = "  " * (rel_depth + 1)
                print(f"{indent}{Path(current_root).name}/", file=sys.stderr)
                for fname in files:
                    print(f"{indent}  {fname}", file=sys.stderr)
        else:
            print(f"  {root} (missing)", file=sys.stderr)
    if not seen_any:
        print(f"  (no bundle directories found under {target_dir})", file=sys.stderr)


def infer_mac_prefix(target_triple: str | None, label: str | None) -> str | None:
    haystack = f"{target_triple or ''} {label or ''}".lower()
    if "aarch64" in haystack or "arm64" in haystack:
        return "aarch64-"
    if "x86_64" in haystack or "x64" in haystack:
        return "x86_64-"
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target-dir", default="target", help="Cargo target directory")
    parser.add_argument("--target-triple", default=None, help="Rust target triple")
    parser.add_argument("--out-dir", default="staged", help="Flat output directory")
    parser.add_argument("--label", default=None, help="Optional build label (e.g. macos-arm64)")
    args = parser.parse_args()

    target_dir = Path(args.target_dir)
    bundle_roots: list[Path] = []
    if args.target_triple:
        bundle_roots.append(target_dir / args.target_triple / "release" / "bundle")
    default_root = target_dir / "release" / "bundle"
    if default_root not in bundle_roots:
        bundle_roots.append(default_root)

    all_files: list[Path] = []
    seen_paths: set[Path] = set()
    for root in bundle_roots:
        if not root.is_dir():
            continue
        for path in sorted(root.rglob("*")):
            if path.is_file():
                resolved = path.resolve()
                if resolved not in seen_paths:
                    seen_paths.add(resolved)
                    all_files.append(path)

    primary_sources = [p for p in all_files if is_primary_artifact(p)]
    primary_basenames = {p.name for p in primary_sources}
    sig_sources = [
        p for p in all_files if is_sig_for_bundle(p, primary_basenames)
    ]

    if not primary_sources:
        print(
            f"ERROR: No primary installer bundle artifacts found under {target_dir}.",
            file=sys.stderr,
        )
        print_bundle_trees(bundle_roots, target_dir)
        return 1

    mac_prefix = infer_mac_prefix(args.target_triple, args.label)
    out_dir = Path(args.out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    dest_to_source: dict[str, Path] = {}
    to_copy = sorted(primary_sources + sig_sources, key=lambda p: str(p))

    for src in to_copy:
        dest_name = src.name
        if mac_prefix and is_macos_artifact(src.name):
            dest_name = mac_prefix + src.name

        if dest_name in dest_to_source:
            prev = dest_to_source[dest_name]
            if prev.read_bytes() == src.read_bytes():
                # Identical duplicate (e.g. default and triple bundle roots overlap).
                continue
            print(
                f"ERROR: Filename collision in flat staging directory: '{dest_name}' "
                f"from both '{prev}' and '{src}' with different contents.",
                file=sys.stderr,
            )
            print_bundle_trees(bundle_roots, target_dir)
            return 1

        dest_to_source[dest_name] = src
        (out_dir / dest_name).write_bytes(src.read_bytes())

    print(f"Staged {len(dest_to_source)} file(s) into {out_dir}:")
    for name in sorted(dest_to_source):
        print(f"  {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
