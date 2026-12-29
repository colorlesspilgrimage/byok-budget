#!/usr/bin/env python3
"""Unit tests for scripts/check_docs.py.

Run with: python3 scripts/test_check_docs.py
"""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

import check_docs  # noqa: E402

GOOD_FM = "---\nstatus: living\nverified: 2026-12-29\n---\n\n"


class CheckDocsTests(unittest.TestCase):
    def make_repo(self, files: dict[str, str]) -> Path:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        for rel, content in files.items():
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        return root

    def test_valid_tree_passes(self):
        root = self.make_repo(
            {
                "README.md": "# Repo\n\n[docs](docs/GUIDE.md) and [web](https://example.com)\n",
                "docs/GUIDE.md": GOOD_FM + "# Guide\n\n[readme](../README.md#top)\n",
                "docs/archive/OLD.md": (
                    "---\nstatus: historical\nverified: 2026-12-29\n---\n\n# Old\n"
                ),
            }
        )
        self.assertEqual(check_docs.check_front_matter(root), [])
        self.assertEqual(check_docs.check_links(root), [])

    def test_missing_front_matter_fails(self):
        root = self.make_repo({"docs/GUIDE.md": "# Guide\n"})
        errors = check_docs.check_front_matter(root)
        self.assertEqual(len(errors), 1)
        self.assertIn("missing YAML front matter", errors[0])

    def test_missing_front_matter_key_fails(self):
        root = self.make_repo({"docs/GUIDE.md": "---\nstatus: living\n---\n\n# Guide\n"})
        errors = check_docs.check_front_matter(root)
        self.assertEqual(len(errors), 1)
        self.assertIn("verified", errors[0])

    def test_broken_relative_link_fails(self):
        root = self.make_repo(
            {
                "README.md": "# Repo\n\n[docs](docs/GUIDE.md)\n",
                "docs/GUIDE.md": GOOD_FM + "# Guide\n\n[missing](archive/NOPE.md)\n",
            }
        )
        errors = check_docs.check_links(root)
        self.assertEqual(len(errors), 1)
        self.assertIn("archive/NOPE.md", errors[0])

    def test_links_inside_code_fences_ignored(self):
        root = self.make_repo(
            {
                "docs/GUIDE.md": (
                    GOOD_FM + "# Guide\n\n```md\n[missing](archive/NOPE.md)\n```\n"
                ),
            }
        )
        self.assertEqual(check_docs.check_links(root), [])


if __name__ == "__main__":
    unittest.main()
