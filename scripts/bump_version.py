#!/usr/bin/env python3
"""Bumps the VoiceChanger version in every tracked place and regenerates the
third-party license texts.

Usage (from the repository root):

    python scripts/bump_version.py 0.7.0-beta.2 [--dry-run] [--no-about]

What is updated:
  - Cargo.toml ([workspace.package] version) and Cargo.lock (the 8 vc-* crates)
  - README.md version badge (shields.io double-dash encoding handled)
  - about.hbs, THIRD_PARTY_NOTICES.md
  - docs/TECHNICAL.md (status line, converter-pack / installer examples)
  - installer/VoiceChanger.iss (MyAppVersion)
  - tools/converter/README.md, tools/build_converter_pack.py
  - crates/vc-app/src/converter.rs (PACK_FILE_NAME and PACK_URL; the pack
    content/size/SHA-256 stay the same because the zip is only renamed)
  - THIRD_PARTY_LICENSES.md (regenerated with cargo-about unless --no-about)

The release notes for the new version must exist at
docs/releases/v<version>.md (they may use the placeholders {{VERSION}} and
{{EXE_SHA256}}, which the release workflow substitutes).
"""
import argparse
import os
import re
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOCAL_CRATES = [
    "vc-app",
    "vc-audio",
    "vc-cable",
    "vc-dsp",
    "vc-neural",
    "vc-ort",
    "vc-presets",
    "vc-rvc",
]
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$")


def read(rel: str) -> str:
    with open(os.path.join(ROOT, rel), encoding="utf-8") as handle:
        return handle.read()


def write(rel: str, text: str, dry_run: bool) -> None:
    if dry_run:
        return
    with open(os.path.join(ROOT, rel), "w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)


def current_version() -> str:
    text = read("Cargo.toml")
    match = re.search(
        r'(?ms)^\[workspace\.package\]\s*$.*?^version = "([^"]+)"', text
    )
    if not match:
        sys.exit("could not find [workspace.package] version in Cargo.toml")
    return match.group(1)


def bump_text(
    rel: str,
    old: str,
    new: str,
    *,
    dry_run: bool,
    required: bool = True,
) -> int:
    text = read(rel)
    count = text.count(old)
    if count == 0:
        if required:
            sys.exit(f"{rel}: expected to find {old!r}")
        print(f"  {rel}: no occurrence (optional)")
        return 0
    write(rel, text.replace(old, new), dry_run)
    print(f"  {rel}: {count} replacement(s)")
    return count


def bump_cargo_lock(old: str, new: str, *, dry_run: bool) -> int:
    rel = "Cargo.lock"
    text = read(rel)
    parts = re.split(r"(?m)(?=^\[\[package\]\]\s*$)", text)
    changed = 0
    out = []
    for part in parts:
        match = re.search(r'(?m)^name = "([^"]+)"\s*$', part)
        if match and match.group(1) in LOCAL_CRATES:
            part2, n = re.subn(
                r'(?m)^version = "[^"]+"\s*$',
                f'version = "{new}"',
                part,
                count=1,
            )
            changed += n
            out.append(part2)
        else:
            out.append(part)
    if changed == 0:
        sys.exit("Cargo.lock: no vc-* package blocks found")
    write(rel, "".join(out), dry_run)
    print(f"  Cargo.lock: {changed} package version(s)")
    return changed


def bump_cargo_toml(old: str, new: str, *, dry_run: bool) -> None:
    rel = "Cargo.toml"
    text = read(rel)
    text2, n = re.subn(
        r'(?ms)(^\[workspace\.package\]\s*\n(?:(?!\[).*\n)*?^version = ")[^"]+(")',
        rf'\g<1>{new}\g<2>',
        text,
        count=1,
    )
    if n == 0 or text2 == text:
        sys.exit("Cargo.toml: could not update [workspace.package] version")
    write(rel, text2, dry_run)
    print("  Cargo.toml: 1 replacement(s)")


def bump_badge(old: str, new: str, *, dry_run: bool) -> None:
    rel = "README.md"
    old_token = f"version-{old.replace('-', '--')}-"
    new_token = f"version-{new.replace('-', '--')}-"
    text = read(rel)
    if old_token not in text and new_token in text:
        print("  README.md: badge already at target version")
        return
    if old_token not in text:
        sys.exit(f"README.md: badge token {old_token!r} not found")
    write(rel, text.replace(old_token, new_token), dry_run)
    print("  README.md: 1 replacement(s)")


def regenerate_licenses(*, dry_run: bool) -> None:
    print("Regenerating THIRD_PARTY_LICENSES.md with cargo-about...")
    if dry_run:
        print("  (skipped in --dry-run)")
        return
    exe = shutil.which("cargo-about")
    if not exe:
        candidate = os.path.join(
            os.path.expanduser("~"), ".cargo", "bin", "cargo-about.exe"
        )
        if os.path.isfile(candidate):
            exe = candidate
    if not exe:
        exe = shutil.which("cargo-about.exe")
    if not exe:
        sys.exit(
            "cargo-about not found (install with: cargo install cargo-about "
            "--version 0.9.3 --locked --features cli), or pass --no-about"
        )
    result = subprocess.run(
        [exe, "generate", "--offline", "about.hbs", "-o", "THIRD_PARTY_LICENSES.md"],
        cwd=ROOT,
    )
    if result.returncode != 0:
        sys.exit("cargo-about failed")
    print("  THIRD_PARTY_LICENSES.md regenerated")


def main() -> None:
    parser = argparse.ArgumentParser(description="Bump the VoiceChanger version")
    parser.add_argument("version", help="new version, e.g. 0.7.0-beta.2")
    parser.add_argument("--dry-run", action="store_true", help="show changes only")
    parser.add_argument(
        "--no-about", action="store_true", help="do not regenerate THIRD_PARTY_LICENSES.md"
    )
    args = parser.parse_args()

    new = args.version.strip()
    if not VERSION_RE.match(new):
        sys.exit(f"invalid version: {new!r} (expected X.Y.Z or X.Y.Z-pre)")
    old = current_version()
    if old == new:
        sys.exit(f"version is already {new}")

    print(f"Bumping version: {old} -> {new}" + (" (dry run)" if args.dry_run else ""))
    bump_cargo_toml(old, new, dry_run=args.dry_run)
    bump_cargo_lock(old, new, dry_run=args.dry_run)
    bump_badge(old, new, dry_run=args.dry_run)
    for rel in [
        "about.hbs",
        "THIRD_PARTY_NOTICES.md",
        "docs/TECHNICAL.md",
        "installer/VoiceChanger.iss",
        "tools/converter/README.md",
        "tools/build_converter_pack.py",
        "crates/vc-app/src/converter.rs",
    ]:
        bump_text(rel, old, new, dry_run=args.dry_run)

    notes = os.path.join(ROOT, "docs", "releases", f"v{new}.md")
    if not os.path.isfile(notes):
        print(
            f"note: docs/releases/v{new}.md does not exist yet "
            "(the release workflow requires it)"
        )

    if not args.no_about:
        regenerate_licenses(dry_run=args.dry_run)
    print("Done.")


if __name__ == "__main__":
    main()
