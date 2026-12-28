#!/usr/bin/env python3
"""Checks that a converter pack zip matches the size and SHA-256 pinned in
crates/vc-app/src/converter.rs.

Usage: python scripts/check_pack_pin.py <path/to/VoiceChanger-Converter-Pack-*.zip>
"""
import hashlib
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit("usage: check_pack_pin.py <pack.zip>")
    pack = sys.argv[1]
    if not os.path.isfile(pack):
        sys.exit(f"pack not found: {pack}")
    source = open(
        os.path.join(ROOT, "crates", "vc-app", "src", "converter.rs"),
        encoding="utf-8",
    ).read()
    size_match = re.search(r"pub const PACK_SIZE: u64 = ([0-9_]+);", source)
    sha_match = re.search(r'pub const PACK_SHA256: &str = "([0-9a-fA-F]+)";', source)
    if not size_match or not sha_match:
        sys.exit("could not read PACK_SIZE / PACK_SHA256 from converter.rs")
    expected_size = int(size_match.group(1).replace("_", ""))
    expected_sha = sha_match.group(1).lower()
    actual_size = os.path.getsize(pack)
    digest = hashlib.sha256()
    with open(pack, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    actual_sha = digest.hexdigest()
    print(f"pack size: {actual_size} (pinned {expected_size})")
    print(f"pack sha256: {actual_sha} (pinned {expected_sha})")
    if actual_size != expected_size or actual_sha != expected_sha:
        sys.exit("converter pack does not match the pins in converter.rs")
    print("converter pack pin OK")


if __name__ == "__main__":
    main()
