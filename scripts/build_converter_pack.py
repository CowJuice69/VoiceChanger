#!/usr/bin/env python3
"""Rebuild the published converter pack with the current converter sources.

Takes an existing VoiceChanger converter pack zip, verifies its SHA-256 against
the value pinned in crates/vc-app/src/converter.rs, and writes a new zip in
which only the files shipped from tools/converter (convert_pth.py, infer/** and
RVC_LICENSE.txt) are replaced by the repository versions. New repository files
in those paths are added; every other entry is copied with identical content.

The output is reproducible: entries are written in sorted order with fixed
timestamps, permissions and deflate level, so two runs produce identical bytes.
Large entries are streamed in chunks. This script never edits converter.rs.

Usage:
    python scripts/build_converter_pack.py <existing-pack.zip> --out <new-pack.zip>
"""
import argparse
import hashlib
import os
import re
import shutil
import stat
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DEFAULT_CONVERTER_DIR = os.path.join(ROOT, "tools", "converter")
DEFAULT_PIN_FILE = os.path.join(ROOT, "crates", "vc-app", "src", "converter.rs")

FIXED_DATE_TIME = (1980, 1, 1, 0, 0, 0)
CHUNK_SIZE = 1024 * 1024
# Converter-area files that are shipped inside the pack. README.md and tests in
# tools/converter are repository-only and never copied into the pack.
ROOT_CONVERTER_FILES = ("convert_pth.py", "RVC_LICENSE.txt")
REQUIRED_CONVERTER_FILES = ("convert_pth.py",)
CONVERTER_DIRS = ("infer",)


class PackError(Exception):
    """A user-facing pack validation or rebuild error."""


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(CHUNK_SIZE), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_pinned_sha256(pin_file):
    """Return the lowercase PACK_SHA256 pin read from converter.rs."""
    try:
        with open(pin_file, encoding="utf-8") as handle:
            source = handle.read()
    except OSError as exc:
        raise PackError("could not read pin file %s: %s" % (pin_file, exc)) from exc
    matches = re.findall(r'pub const PACK_SHA256: &str = "([0-9a-fA-F]{64})";', source)
    if len(matches) != 1:
        raise PackError("could not read a single PACK_SHA256 pin from %s" % pin_file)
    return matches[0].lower()


def validate_entry_name(name):
    """Validate a zip entry name and return (name, is_directory).

    Rejects absolute paths, drive letters/colons, backslashes, NUL/control
    characters and empty, '.' or '..' components.
    """
    if not isinstance(name, str) or not name:
        raise PackError("unsafe zip entry name: empty name")
    if "\x00" in name or any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in name):
        raise PackError("unsafe zip entry name %r: control characters" % (name,))
    if "\\" in name:
        raise PackError("unsafe zip entry name %r: backslash separator" % (name,))
    if name.startswith("/"):
        raise PackError("unsafe zip entry name %r: absolute path" % (name,))
    if ":" in name:
        raise PackError("unsafe zip entry name %r: colon or drive letter" % (name,))
    is_dir = name.endswith("/")
    body = name[:-1] if is_dir else name
    if not body:
        raise PackError("unsafe zip entry name %r: empty path" % (name,))
    parts = body.split("/")
    for part in parts:
        if part in ("", ".", ".."):
            raise PackError("unsafe zip entry name %r: bad path component" % (name,))
        if part.endswith(".") or part.endswith(" "):
            raise PackError("unsafe zip entry name %r: component ends with dot or space" % (name,))
    return name, is_dir


def _is_symlink(info):
    mode = info.external_attr >> 16
    return info.create_system == 3 and stat.S_ISLNK(mode)


def collect_converter_files(converter_dir):
    """Map archive names (relative to the pack root) to repository files."""
    converter_dir = os.path.abspath(converter_dir)
    if not os.path.isdir(converter_dir):
        raise PackError("converter source directory not found: %s" % converter_dir)
    files = {}

    def add(archive_name, path):
        validate_entry_name(archive_name)
        if not os.path.isfile(path):
            raise PackError("converter source is not a file: %s" % path)
        files[archive_name] = path

    for name in REQUIRED_CONVERTER_FILES:
        path = os.path.join(converter_dir, name)
        if not os.path.isfile(path):
            raise PackError("missing required converter source: %s" % path)
        add(name, path)
    for name in ROOT_CONVERTER_FILES:
        if name in files:
            continue
        path = os.path.join(converter_dir, name)
        if os.path.isfile(path):
            add(name, path)

    for dirname in CONVERTER_DIRS:
        base = os.path.join(converter_dir, dirname)
        if not os.path.isdir(base):
            raise PackError("missing required converter source directory: %s" % base)
        for root, dirs, names in os.walk(base, followlinks=False):
            dirs[:] = sorted(d for d in dirs if d != "__pycache__")
            for name in sorted(names):
                if name.endswith(".pyc") or name.endswith(".pyo"):
                    continue
                full = os.path.join(root, name)
                if os.path.islink(full):
                    raise PackError("converter source is a symlink: %s" % full)
                rel = os.path.relpath(full, converter_dir).replace(os.sep, "/")
                add(rel, full)
    return files


def _read_source_entries(src_zip):
    """Validate the source archive and return (entries, unsafe handled by raise)."""
    entries = []
    seen = {}
    try:
        with zipfile.ZipFile(src_zip, "r") as zf:
            infos = zf.infolist()
    except (OSError, zipfile.BadZipFile) as exc:
        raise PackError("could not open source pack %s: %s" % (src_zip, exc)) from exc
    for info in infos:
        name, is_dir = validate_entry_name(info.filename)
        key = name.casefold()
        if key in seen:
            raise PackError(
                "duplicate zip entry name %r (conflicts with %r)" % (name, seen[key])
            )
        seen[key] = name
        if info.flag_bits & 0x1:
            raise PackError("encrypted zip entry is not supported: %s" % name)
        if _is_symlink(info):
            raise PackError("unsafe zip entry %r: symbolic link" % name)
        if is_dir and info.file_size != 0:
            raise PackError("unsafe zip entry %r: directory entry has content" % name)
        if not is_dir and info.compress_type not in (
            zipfile.ZIP_STORED,
            zipfile.ZIP_DEFLATED,
            zipfile.ZIP_BZIP2,
            zipfile.ZIP_LZMA,
        ):
            raise PackError(
                "unsupported compression method %d for entry %s"
                % (info.compress_type, name)
            )
        entries.append((info, name, is_dir))
    return entries, seen


def _output_info(name, is_dir):
    info = zipfile.ZipInfo(name, date_time=FIXED_DATE_TIME)
    info.create_system = 3
    info.comment = b""
    if is_dir:
        info.compress_type = zipfile.ZIP_STORED
        info.external_attr = (0o40755 << 16) | 0x10
    else:
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o100644 << 16
    return info


def _write_entry(out_zf, info, open_source):
    """Stream one entry into out_zf using a fixed ZipInfo."""
    if info.filename.endswith("/"):
        out_zf.writestr(_output_info(info.filename, True), b"")
        return
    size = info.file_size
    force_zip64 = size >= zipfile.ZIP64_LIMIT
    with open_source() as source:
        out_info = _output_info(info.filename, False)
        with out_zf.open(out_info, "w", force_zip64=force_zip64) as dest:
            shutil.copyfileobj(source, dest, CHUNK_SIZE)


def build_pack(source_zip, out_zip, converter_dir, pinned_sha256):
    """Rebuild source_zip into out_zip. Returns a result dict."""
    source_zip = os.path.abspath(source_zip)
    out_zip = os.path.abspath(out_zip)
    pinned_sha256 = pinned_sha256.lower()
    if not re.fullmatch(r"[0-9a-f]{64}", pinned_sha256):
        raise PackError("invalid pinned SHA-256 value: %r" % (pinned_sha256,))
    if not os.path.isfile(source_zip):
        raise PackError("source pack not found: %s" % source_zip)
    if os.path.normcase(source_zip) == os.path.normcase(out_zip):
        raise PackError("output path must differ from the source pack")
    if os.path.exists(out_zip) and os.path.samefile(source_zip, out_zip):
        raise PackError("output path must differ from the source pack")

    source_sha = sha256_file(source_zip)
    if source_sha != pinned_sha256:
        raise PackError(
            "source pack SHA-256 mismatch: got %s, converter.rs pins %s"
            % (source_sha, pinned_sha256)
        )
    source_size = os.path.getsize(source_zip)

    entries, seen = _read_source_entries(source_zip)
    converter_files = collect_converter_files(converter_dir)

    # Repository converter files that are not in the pack yet must not collide
    # (ignoring case, as on Windows) with an unrelated existing entry.
    for name in sorted(converter_files):
        key = name.casefold()
        if key in seen and seen[key] != name:
            raise PackError(
                "converter source %r collides with packed entry %r" % (name, seen[key])
            )

    existing_names = {name for _info, name, _is_dir in entries}
    added = sorted(name for name in converter_files if name not in existing_names)
    replaced = sorted(name for name in converter_files if name in existing_names)
    plan = {}
    for info, name, is_dir in entries:
        plan[name] = (info, is_dir)
    for name in added:
        plan[name] = (None, False)
    for name in replaced:
        # Keep an existing directory entry if one happened to share the name
        # (malformed pack); otherwise the file replaces the packed entry.
        info, is_dir = plan[name]
        if is_dir:
            raise PackError("packed entry %r is a directory, expected a file" % name)
        plan[name] = (None, False)

    part_zip = out_zip + ".part"
    parent = os.path.dirname(out_zip)
    if parent:
        os.makedirs(parent, exist_ok=True)
    result = None
    try:
        with zipfile.ZipFile(source_zip, "r") as src_zf, zipfile.ZipFile(
            part_zip,
            "w",
            compression=zipfile.ZIP_DEFLATED,
            compresslevel=6,
            allowZip64=True,
        ) as out_zf:
            for name in sorted(plan):
                orig_info, is_dir = plan[name]
                if is_dir:
                    out_zf.writestr(_output_info(name, True), b"")
                    continue
                if name in converter_files:
                    path = converter_files[name]
                    force_zip64 = os.path.getsize(path) >= zipfile.ZIP64_LIMIT
                    with open(path, "rb") as source, out_zf.open(
                        _output_info(name, False), "w", force_zip64=force_zip64
                    ) as dest:
                        shutil.copyfileobj(source, dest, CHUNK_SIZE)
                else:
                    _write_entry(
                        out_zf,
                        orig_info,
                        lambda info=orig_info: src_zf.open(info, "r"),
                    )
    except PackError:
        raise
    except (OSError, zipfile.BadZipFile, RuntimeError) as exc:
        raise PackError("could not rebuild converter pack: %s" % exc) from exc
    else:
        os.replace(part_zip, out_zip)
    finally:
        if os.path.exists(part_zip):
            try:
                os.remove(part_zip)
            except OSError:
                pass

    size = os.path.getsize(out_zip)
    result = {
        "out": out_zip,
        "size": size,
        "sha256": sha256_file(out_zip),
        "replaced": replaced,
        "added": added,
        "entries": len(plan),
        "source_size": source_size,
        "source_sha256": source_sha,
    }
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Rebuild a published converter pack with the repo's converter sources"
    )
    parser.add_argument("pack", help="existing converter pack zip to repack")
    parser.add_argument("--out", required=True, help="new zip to write")
    parser.add_argument(
        "--converter-dir",
        default=DEFAULT_CONVERTER_DIR,
        help="converter sources directory (default: tools/converter)",
    )
    parser.add_argument(
        "--pin-file",
        default=DEFAULT_PIN_FILE,
        help="Rust file with PACK_SHA256 (default: crates/vc-app/src/converter.rs)",
    )
    args = parser.parse_args(argv)
    try:
        pinned = read_pinned_sha256(args.pin_file)
        result = build_pack(args.pack, args.out, args.converter_dir, pinned)
    except PackError as exc:
        parser.exit(1, "error: %s\n" % exc)

    print("source pack sha256 OK (pinned): %s" % result["source_sha256"])
    print("replaced files (%d):" % len(result["replaced"]))
    for name in result["replaced"]:
        print("  %s" % name)
    if result["added"]:
        print("added files (%d):" % len(result["added"]))
        for name in result["added"]:
            print("  %s" % name)
    print("out: %s" % result["out"])
    print(
        "size: %d bytes (%.1f MB)"
        % (result["size"], result["size"] / (1024.0 * 1024.0))
    )
    print("sha256: %s" % result["sha256"])
    return 0


if __name__ == "__main__":
    sys.exit(main())
