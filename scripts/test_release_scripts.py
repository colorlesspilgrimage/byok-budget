#!/usr/bin/env python3
"""Unit tests for release bundle collection and manifest generation scripts.

Run with: python3 scripts/test_release_scripts.py
"""

from __future__ import annotations

import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
import urllib.parse
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
COLLECT_SCRIPT = SCRIPT_DIR / "collect_bundles.py"
MANIFEST_SCRIPT = SCRIPT_DIR / "generate_release_manifest.py"

REPO = "colorlesspilgrimage/byok-budget"

MAC_ARM_TRIPLE = "aarch64-apple-darwin"
MAC_X64_TRIPLE = "x86_64-apple-darwin"
WIN_TRIPLE = "x86_64-pc-windows-msvc"
LINUX_TRIPLE = "x86_64-unknown-linux-gnu"


def write_file(path: Path, content: str) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


def build_mac_arm_tree(target_dir: Path) -> dict[str, str]:
    """Returns mapping of staged primary filename -> expected signature text."""
    base = target_dir / MAC_ARM_TRIPLE / "release" / "bundle"
    # .app bundle directory must be ignored (even nested files inside it).
    write_file(base / "macos" / "byok-budget.app" / "Contents" / "MacOS" / "byok-budget", "bin")
    write_file(base / "macos" / "byok-budget.app.tar.gz", "mac-arm-updater-archive")
    write_file(base / "macos" / "byok-budget.app.tar.gz.sig", "SIG_MAC_ARM_UPDATER\n")
    write_file(base / "dmg" / "byok-budget_1.0.0_aarch64.dmg", "mac-arm-dmg")
    return {"aarch64-byok-budget.app.tar.gz": "SIG_MAC_ARM_UPDATER"}


def build_mac_x64_tree(target_dir: Path) -> dict[str, str]:
    base = target_dir / MAC_X64_TRIPLE / "release" / "bundle"
    write_file(base / "macos" / "byok-budget.app.tar.gz", "mac-x64-updater-archive")
    write_file(base / "macos" / "byok-budget.app.tar.gz.sig", "SIG_MAC_X64_UPDATER\n")
    write_file(base / "dmg" / "byok-budget_1.0.0_x64.dmg", "mac-x64-dmg")
    return {"x86_64-byok-budget.app.tar.gz": "SIG_MAC_X64_UPDATER"}


def build_windows_tree(target_dir: Path) -> dict[str, str]:
    base = target_dir / WIN_TRIPLE / "release" / "bundle"
    write_file(base / "msi" / "byok-budget_1.0.0_x64_en-US.msi", "win-msi")
    write_file(base / "nsis" / "byok-budget_1.0.0_x64-setup.exe", "win-nsis-setup")
    # Real Tauri CLI 2.13+ output: NSIS setup exe signed directly (+ .sig).
    write_file(
        base / "nsis" / "byok-budget_1.0.0_x64-setup.exe.sig", "SIG_WIN_NSIS_EXE\n"
    )
    # Also keep a legacy nested .nsis.zip pair to verify nested dirs are collected.
    write_file(
        base / "nsis-updater" / "nsis" / "byok-budget_1.0.0_x64-setup.nsis.zip",
        "win-nsis-updater-zip",
    )
    # Uninstallers must be excluded.
    write_file(base / "nsis" / "byok-budget__uninstall.exe", "uninstaller-bytes")
    write_file(base / "nsis" / "uninstall-helper.exe", "uninstaller-bytes-2")
    return {"byok-budget_1.0.0_x64-setup.exe": "SIG_WIN_NSIS_EXE"}


def build_linux_tree(target_dir: Path) -> dict[str, str]:
    base = target_dir / LINUX_TRIPLE / "release" / "bundle"
    # Real Tauri CLI 2.13+ output (verified locally): raw .AppImage + .AppImage.sig,
    # plus .deb installer (and its .deb.sig, which is staged but never used for updates).
    write_file(base / "appimage" / "byok-budget_1.0.0_amd64.AppImage", "linux-appimage")
    write_file(base / "appimage" / "byok-budget_1.0.0_amd64.AppImage.sig", "SIG_LINUX_APPIMAGE\n")
    # linuxdeploy tooling downloaded by tauri-bundler into the appimage bundle dir must be ignored.
    write_file(base / "appimage" / "linuxdeploy-x86_64.AppImage", "tool-binary")
    write_file(base / "appimage" / "linuxdeploy-plugin-appimage.AppImage", "plugin-tool-binary")
    write_file(base / "deb" / "byok-budget_1.0.0_amd64.deb", "linux-deb")
    write_file(base / "deb" / "byok-budget_1.0.0_amd64.deb.sig", "SIG_LINUX_DEB\n")
    return {"byok-budget_1.0.0_amd64.AppImage": "SIG_LINUX_APPIMAGE"}


def run_collect(target_dir: Path, out_dir: Path, triple: str | None = None) -> subprocess.CompletedProcess[str]:
    cmd = [
        sys.executable,
        str(COLLECT_SCRIPT),
        "--target-dir",
        str(target_dir),
        "--out-dir",
        str(out_dir),
    ]
    if triple:
        cmd += ["--target-triple", triple]
    return subprocess.run(cmd, capture_output=True, text=True)


def run_manifest(assets_dir: Path, tag: str, out_dir: Path) -> subprocess.CompletedProcess[str]:
    cmd = [
        sys.executable,
        str(MANIFEST_SCRIPT),
        "--assets-dir",
        str(assets_dir),
        "--tag",
        tag,
        "--repo",
        REPO,
        "--out-dir",
        str(out_dir),
    ]
    return subprocess.run(cmd, capture_output=True, text=True)


class ReleaseScriptsTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def stage_all_platforms(self) -> tuple[Path, dict[str, str]]:
        """Simulate 4 matrix jobs collecting bundles then merging staged dirs."""
        specs = [
            (MAC_ARM_TRIPLE, build_mac_arm_tree),
            (MAC_X64_TRIPLE, build_mac_x64_tree),
            (WIN_TRIPLE, build_windows_tree),
            (LINUX_TRIPLE, build_linux_tree),
        ]
        expected_sigs: dict[str, str] = {}
        release_assets = self.root / "release-assets"
        release_assets.mkdir()

        for triple, builder in specs:
            target_dir = self.root / f"target-{triple}"
            staged_dir = self.root / f"staged-{triple}"
            expected_sigs.update(builder(target_dir))

            proc = run_collect(target_dir, staged_dir, triple)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertTrue(staged_dir.is_dir())
            staged_names = [p.name for p in staged_dir.iterdir() if p.is_file()]
            self.assertEqual(len(staged_names), len(set(staged_names)))

            # Simulate actions/download-artifact@v4 with merge-multiple: true:
            # copy into flat dir and fail if any destination already exists.
            for src in staged_dir.iterdir():
                dest = release_assets / src.name
                self.assertFalse(dest.exists(), f"Basename collision on {dest.name}")
                shutil.copy2(src, dest)

        # Uninstallers must never make it into staged assets.
        for p in release_assets.iterdir():
            self.assertNotIn("uninstall", p.name.lower())

        return release_assets, expected_sigs

    def assert_manifest_and_checksums(
        self, release_assets: Path, tag: str, out_dir: Path, expected_sigs: dict[str, str]
    ) -> dict:
        proc = run_manifest(release_assets, tag, out_dir)
        self.assertEqual(proc.returncode, 0, proc.stderr)

        manifest = json.loads((out_dir / "latest.json").read_text(encoding="utf-8"))
        expected_version = tag[1:] if tag.startswith("v") else tag
        self.assertEqual(manifest["version"], expected_version)
        self.assertIn("notes", manifest)
        self.assertIn("pub_date", manifest)
        self.assertTrue(manifest["pub_date"].endswith("Z"))
        self.assertIsInstance(manifest["notes"], str)

        platforms = manifest["platforms"]
        for key in (
            "darwin-aarch64",
            "darwin-x86_64",
            "linux-x86_64",
            "windows-x86_64",
            "windows-x86_64-msvc",
        ):
            self.assertIn(key, platforms)

        for platform_key in ("darwin-aarch64", "darwin-x86_64", "linux-x86_64", "windows-x86_64"):
            entry = platforms[platform_key]
            self.assertEqual(set(entry.keys()), {"signature", "url"})
            url_parts = urllib.parse.urlparse(entry["url"])
            expected_prefix = f"/{REPO}/releases/download/{tag}/"
            self.assertTrue(url_parts.path.startswith(expected_prefix), entry["url"])
            filename = urllib.parse.unquote(url_parts.path[len(expected_prefix):])
            self.assertEqual(filename, urllib.parse.quote(filename, safe=""))
            self.assertNotEqual(filename, "")
            expected_sig = expected_sigs[platform_key_to_staged(filename)]
            self.assertEqual(entry["signature"], expected_sig)
            self.assertEqual(entry["signature"], entry["signature"].strip())

        self.assertEqual(platforms["windows-x86_64"], platforms["windows-x86_64-msvc"])
        # darwin arch separation
        darwin_arm_file = urllib.parse.unquote(platforms["darwin-aarch64"]["url"].split("/")[-1])
        darwin_x64_file = urllib.parse.unquote(platforms["darwin-x86_64"]["url"].split("/")[-1])
        self.assertNotEqual(darwin_arm_file, darwin_x64_file)
        self.assertNotIn("uninstall", darwin_arm_file.lower())
        self.assertNotIn("uninstall", darwin_x64_file.lower())

        # Verify SHA256SUMS.txt against files in release-assets (+ latest.json).
        shutil.copy2(out_dir / "latest.json", release_assets / "latest.json")
        lines = (out_dir / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
        listed_names = []
        for line in lines:
            digest, filename = line.split("  ", 1)
            self.assertEqual(len(digest), 64)
            self.assertEqual(digest, digest.lower())
            self.assertFalse(filename.endswith(".sig"))
            self.assertNotEqual(filename, "SHA256SUMS.txt")
            actual = hashlib.sha256((release_assets / filename).read_bytes()).hexdigest()
            self.assertEqual(digest, actual, f"SHA256 mismatch for {filename}")
            listed_names.append(filename)
        self.assertEqual(listed_names, sorted(listed_names))
        self.assertIn("latest.json", listed_names)

        # notes.md content checks
        notes_md = (out_dir / "notes.md").read_text(encoding="utf-8")
        for snippet in (
            "envelope",
            "CSV",
            "BYOK",
            "Plaid",
            "onboarding",
            "updater",
            "More info",
            "Run anyway",
            "xattr -cr",
            "chmod +x",
            "sudo apt install",
            "shasum -a 256 -c SHA256SUMS.txt",
            "sha256sum -c SHA256SUMS.txt",
            "Get-FileHash",
            f"https://github.com/{REPO}/blob/main/docs/USER_GUIDE.md",
        ):
            self.assertIn(snippet, notes_md)
        return manifest

    def test_full_pipeline_and_manifest(self) -> None:
        release_assets, expected_sigs = self.stage_all_platforms()
        out_dir = self.root / "out"
        self.assert_manifest_and_checksums(
            release_assets, "v1.0.0", out_dir, expected_sigs
        )

    def test_prerelease_tag_strips_only_leading_v(self) -> None:
        release_assets, expected_sigs = self.stage_all_platforms()
        out_dir = self.root / "out-rc"
        manifest = self.assert_manifest_and_checksums(
            release_assets, "v1.0.0-rc.1", out_dir, expected_sigs
        )
        self.assertEqual(manifest["version"], "1.0.0-rc.1")
        self.assertIn("/download/v1.0.0-rc.1/", manifest["platforms"]["linux-x86_64"]["url"])

    def test_missing_sig_for_one_platform_fails(self) -> None:
        release_assets, _ = self.stage_all_platforms()
        (release_assets / "byok-budget_1.0.0_amd64.AppImage.sig").unlink()
        proc = run_manifest(release_assets, "v1.0.0", self.root / "out-missing-sig")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("linux-x86_64", proc.stderr)

    def test_missing_platform_asset_fails(self) -> None:
        release_assets, _ = self.stage_all_platforms()
        for path in release_assets.glob("*x64-setup*"):
            path.unlink()
        # Remove other windows updater candidates so windows truly has no pair.
        for path in release_assets.glob("*.msi*"):
            path.unlink()
        proc = run_manifest(release_assets, "v1.0.0", self.root / "out-missing-win")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("windows-x86_64", proc.stderr)

    def test_empty_tag_rejected(self) -> None:
        release_assets, _ = self.stage_all_platforms()
        proc = run_manifest(release_assets, "v", self.root / "out-bad-tag")
        self.assertNotEqual(proc.returncode, 0)

    def test_collect_empty_bundle_dir_fails_with_tree(self) -> None:
        target_dir = self.root / "empty-target"
        write_file(
            target_dir / "release" / "bundle" / "macos" / "byok-budget.app" / "Contents" / "Info.plist",
            "<plist/>",
        )
        proc = run_collect(target_dir, self.root / "staged-empty", MAC_ARM_TRIPLE)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("bundle", proc.stderr)
        self.assertIn("byok-budget.app", proc.stderr)

    def test_collect_uninstaller_excluded_and_non_setup_exe_ignored(self) -> None:
        target_dir = self.root / "win-target"
        nsis = target_dir / WIN_TRIPLE / "release" / "bundle" / "nsis"
        write_file(nsis / "byok-budget_1.0.0_x64-setup.exe", "setup")
        write_file(nsis / "byok-budget__uninstall.exe", "uninstall")
        write_file(nsis / "uninstall.exe", "uninstall2")
        write_file(nsis / "random-tool.exe", "nsis-dir-exe")
        write_file(nsis.parent / "other-tool.exe", "non-setup-outside-nsis")
        out_dir = self.root / "staged-win"
        proc = run_collect(target_dir, out_dir, WIN_TRIPLE)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        names = sorted(p.name for p in out_dir.iterdir())
        self.assertEqual(
            names, ["byok-budget_1.0.0_x64-setup.exe", "random-tool.exe"]
        )

    def test_collect_scans_default_release_bundle_without_triple(self) -> None:
        target_dir = self.root / "native-target"
        write_file(target_dir / "release" / "bundle" / "deb" / "app_1.0.0_amd64.deb", "deb")
        proc = run_collect(target_dir, self.root / "staged-native")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertEqual(
            [p.name for p in (self.root / "staged-native").iterdir()],
            ["app_1.0.0_amd64.deb"],
        )

    def test_collect_colliding_basenames_with_different_content_fail(self) -> None:
        target_dir = self.root / "collision-target"
        write_file(
            target_dir / WIN_TRIPLE / "release" / "bundle" / "nsis" / "app-setup.exe",
            "from-triple",
        )
        write_file(target_dir / "release" / "bundle" / "nsis" / "app-setup.exe", "from-default")
        proc = run_collect(target_dir, self.root / "staged-collision", WIN_TRIPLE)
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("collision", proc.stderr.lower())

    def test_windows_fallback_to_exe_zip_and_msi(self) -> None:
        release_assets, expected_sigs = self.stage_all_platforms()
        for path in release_assets.glob("*-setup*"):
            path.unlink()
        # Add .exe.zip + .sig pair to win over .msi.zip/.msi
        write_file(release_assets / "byok-budget_1.0.0_x64-setup.exe.zip", "zip-archive")
        write_file(release_assets / "byok-budget_1.0.0_x64-setup.exe.zip.sig", "SIG_EXE_ZIP\n")
        expected_sigs["byok-budget_1.0.0_x64-setup.exe.zip"] = "SIG_EXE_ZIP"

        proc = run_manifest(release_assets, "v1.0.0", self.root / "out-zip")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        manifest = json.loads((self.root / "out-zip" / "latest.json").read_text(encoding="utf-8"))
        self.assertTrue(manifest["platforms"]["windows-x86_64"]["url"].endswith(".exe.zip"))
        self.assertEqual(manifest["platforms"]["windows-x86_64"]["signature"], "SIG_EXE_ZIP")

    def test_real_bundler_signed_exe_and_appimage_collected(self) -> None:
        target_win = self.root / "real-win-target"
        target_linux = self.root / "real-linux-target"
        build_windows_tree(target_win)
        build_linux_tree(target_linux)
        out_win = self.root / "real-staged-win"
        out_linux = self.root / "real-staged-linux"
        self.assertEqual(run_collect(target_win, out_win, WIN_TRIPLE).returncode, 0)
        self.assertEqual(run_collect(target_linux, out_linux, LINUX_TRIPLE).returncode, 0)
        self.assertIn("byok-budget_1.0.0_x64-setup.exe", {p.name for p in out_win.iterdir()})
        self.assertIn("byok-budget_1.0.0_x64-setup.exe.sig", {p.name for p in out_win.iterdir()})
        self.assertIn("byok-budget_1.0.0_amd64.AppImage", {p.name for p in out_linux.iterdir()})
        self.assertIn("byok-budget_1.0.0_amd64.AppImage.sig", {p.name for p in out_linux.iterdir()})
        self.assertFalse(
            [n for n in (p.name for p in out_linux.iterdir()) if n.startswith("linuxdeploy")]
        )


def platform_key_to_staged(filename: str) -> str:
    """Map a platform updater asset filename to its expected_sigs lookup key."""
    lower = filename.lower()
    if lower.endswith(".app.tar.gz"):
        if "aarch64" in lower or "arm64" in lower:
            return "aarch64-byok-budget.app.tar.gz"
        return "x86_64-byok-budget.app.tar.gz"
    if lower.endswith(".appimage"):
        return "byok-budget_1.0.0_amd64.AppImage"
    if lower.endswith(".appimage.tar.gz"):
        return "byok-budget_1.0.0_amd64.AppImage.tar.gz"
    if lower.endswith(".nsis.zip"):
        return filename
    if lower.endswith("-setup.exe"):
        return "byok-budget_1.0.0_x64-setup.exe"
    return filename


if __name__ == "__main__":
    unittest.main(verbosity=2)
