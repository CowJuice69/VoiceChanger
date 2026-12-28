#!/usr/bin/env python3
"""Renders docs/releases/v<version>.md into the GitHub release body.

Usage: python scripts/render_release_notes.py <version> <exe_path> <out_path> [<setup_path>]

Placeholders substituted in the notes: {{VERSION}}, {{TAG}}, {{EXE_SHA256}},
{{EXE_SIZE}} and (when the installer path is given) {{SETUP_SHA256}},
{{SETUP_SIZE}}. Unknown placeholders are rejected.
"""
import hashlib
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def file_hash_and_size(path: str) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
            size += len(chunk)
    return digest.hexdigest(), size


def main() -> None:
    if len(sys.argv) not in (4, 5):
        sys.exit(
            "usage: render_release_notes.py <version> <exe_path> <out_path> [<setup_path>]"
        )
    version, exe_path, out_path = sys.argv[1:4]
    setup_path = sys.argv[4] if len(sys.argv) == 5 else None
    notes_path = os.path.join(ROOT, "docs", "releases", f"v{version}.md")
    if not os.path.isfile(notes_path):
        sys.exit(f"release notes not found: {notes_path}")
    notes = open(notes_path, encoding="utf-8").read()

    sha, size = file_hash_and_size(exe_path)
    body = (
        notes.replace("{{VERSION}}", version)
        .replace("{{TAG}}", f"v{version}")
        .replace("{{EXE_SHA256}}", sha)
        .replace("{{EXE_SIZE}}", str(size))
    )
    if setup_path:
        setup_sha, setup_size = file_hash_and_size(setup_path)
        body = body.replace("{{SETUP_SHA256}}", setup_sha).replace(
            "{{SETUP_SIZE}}", str(setup_size)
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
        + (f"; setup sha256={setup_sha} size={setup_size}" if setup_path else "")
    )


if __name__ == "__main__":
    main()
