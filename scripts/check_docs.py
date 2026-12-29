#!/usr/bin/env python3
"""Validate documentation front matter and relative markdown links.

Every `docs/**/*.md` file must start with YAML front matter containing at least
`status:` and `verified:`. Relative links in `README.md` and `docs/**/*.md`
must resolve on disk.

Run with: python3 scripts/check_docs.py
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent

FRONT_MATTER_RE = re.compile(r"\A---\n(?P<body>.*?)\n---\n", re.S)
LINK_RE = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
INLINE_CODE_RE = re.compile(r"`[^`\n]*`")


def iter_markdown_files(root: Path):
    readme = root / "README.md"
    if readme.exists():
        yield readme
    docs_dir = root / "docs"
    if docs_dir.exists():
        yield from sorted(docs_dir.rglob("*.md"))


def strip_code(text: str) -> str:
    """Remove fenced code blocks and inline code spans before scanning links."""
    lines: list[str] = []
    fence: str | None = None
    for line in text.splitlines():
        stripped = line.lstrip()
        if fence is None:
            if stripped.startswith("```") or stripped.startswith("~~~"):
                fence = stripped[:3]
                continue
            lines.append(line)
        elif stripped.startswith(fence):
            fence = None
    return INLINE_CODE_RE.sub("", "\n".join(lines))


def check_front_matter(root: Path) -> list[str]:
    errors: list[str] = []
    docs_dir = root / "docs"
    if not docs_dir.exists():
        return errors
    for doc in sorted(docs_dir.rglob("*.md")):
        text = doc.read_text(encoding="utf-8")
        match = FRONT_MATTER_RE.match(text)
        rel = doc.relative_to(root)
        if not match:
            errors.append(f"{rel}: missing YAML front matter")
            continue
        body = match.group("body")
        for key in ("status", "verified"):
            if not re.search(rf"^{key}:\s*\S+", body, re.M):
                errors.append(f"{rel}: front matter missing '{key}'")
    return errors


def check_links(root: Path) -> list[str]:
    errors: list[str] = []
    for md in iter_markdown_files(root):
        text = strip_code(md.read_text(encoding="utf-8"))
        for match in LINK_RE.finditer(text):
            raw = match.group(1).strip()
            if not raw or raw.startswith(("#", "http://", "https://", "mailto:")):
                continue
            target = raw.split("#", 1)[0].strip()
            if target.startswith("<") and target.endswith(">"):
                target = target[1:-1]
            if not target:
                continue
            if " " in target:
                target = target.split()[0]
            resolved = (md.parent / target).resolve()
            if not resolved.exists():
                errors.append(f"{md.relative_to(root)}: broken link -> {raw}")
    return errors


def main() -> int:
    errors = check_front_matter(REPO_ROOT) + check_links(REPO_ROOT)
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        print(f"check_docs: {len(errors)} problem(s) found", file=sys.stderr)
        return 1
    print("check_docs: OK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
