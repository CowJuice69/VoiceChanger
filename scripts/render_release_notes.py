#!/usr/bin/env python3
"""Renders docs/releases/v<version>.md into the GitHub release body.

Usage: python scripts/render_release_notes.py <version> <exe_path> <out_path>

Placeholders substituted in the notes: {{VERSION}}, {{TAG}}, {{EXE_SHA256}},
{{EXE_SIZE}}. Unknown placeholders are rejected.
"""
import hashlib
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main() -> None:
    if len(sys.argv) != 4:
        sys.exit("usage: render_release_notes.py <version> <exe_path> <out_path>")
    version, exe_path, out_path = sys.argv[1:4]
    notes_path = os.path.join(ROOT, "docs", "releases", f"v{version}.md")
    if not os.path.isfile(notes_path):
        sys.exit(f"release notes not found: {notes_path}")
    notes = open(notes_path, encoding="utf-8").read()

    digest = hashlib.sha256()
    size = 0
    with open(exe_path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
            size += len(chunk)
    sha = digest.hexdigest()

    body = (
        notes.replace("{{VERSION}}", version)
        .replace("{{TAG}}", f"v{version}")
        .replace("{{EXE_SHA256}}", sha)
        .replace("{{EXE_SIZE}}", str(size))
    )
    unknown = sorted(set(re.findall(r"\{\{[A-Z0-9_]+\}\}", body)))
    if unknown:
        sys.exit(f"unknown placeholders in release notes: {', '.join(unknown)}")
    if not body.endswith("\n"):
        body += "\n"
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(body)
    print(
        f"release notes rendered: {out_path} ({len(body)} chars); "
        f"exe sha256={sha} size={size}"
    )


if __name__ == "__main__":
    main()
