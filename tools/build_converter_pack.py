#!/usr/bin/env python3
"""Builds the optional VoiceChanger converter pack (Windows x64 zip).

The pack is downloaded on demand by VoiceChanger's "Converter" tab and makes
it possible to convert RVC v2 .pth checkpoints to ONNX without installing
Python/PyTorch on the machine. It contains:

  python/                 Python embeddable (from python.org, PSF license)
  Lib/site-packages/      torch (CPU), numpy, scipy, onnx and their dependencies
  convert_pth.py          CLI used by VoiceChanger (tools/converter/convert_pth.py)
  infer/                  RVC exporter modules (RVC-Project, MIT)
  THIRD_PARTY_NOTICES.txt short license summary

Run this script with a Python that has the same versions installed
(torch, numpy, scipy, onnx) and pass the python.org embeddable zip:

  python tools/build_converter_pack.py ^
      --embed-zip python-3.14.2-embed-amd64.zip ^
      --out dist/VoiceChanger-Converter-Pack-0.8.0-beta.10-windows-x64.zip

The script copies the installed wheels' files from the current interpreter's
site-packages (no network needed) and zips the result. Prints the zip size and
SHA-256, which are pinned in crates/vc-app/src/converter.rs.
"""
import argparse
import hashlib
import os
import shutil
import sys
import sysconfig
import tempfile
import zipfile

ROOTS = ["torch", "numpy", "scipy", "onnx"]
HERE = os.path.dirname(os.path.abspath(__file__))
CONVERTER_SRC = os.path.join(HERE, "converter")


def dependency_closure():
    import importlib.metadata as md
    from pip._vendor.packaging.requirements import Requirement
    from pip._vendor.packaging.utils import canonicalize_name

    def norm(name):
        return canonicalize_name(name)

    def marker_ok(req):
        marker = req.marker
        if marker is None:
            return True
        try:
            return marker.evaluate(
                {
                    "extra": "",
                    "sys_platform": "win32",
                    "platform_machine": "AMD64",
                    "os_name": "nt",
                    "python_version": "%d.%d" % (sys.version_info.major, sys.version_info.minor),
                    "python_full_version": sys.version.split()[0],
                }
            )
        except Exception:
            return True

    dists = {norm(d.metadata["Name"]): d for d in md.distributions()}
    seen, todo, missing = set(), [norm(r) for r in ROOTS], []
    while todo:
        name = todo.pop()
        if name in seen:
            continue
        seen.add(name)
        dist = dists.get(name)
        if dist is None:
            missing.append(name)
            continue
        for raw in dist.requires or []:
            req = Requirement(raw)
            if marker_ok(req):
                todo.append(norm(req.name))
    if missing:
        raise SystemExit("missing packages in this Python: " + ", ".join(sorted(missing)))
    return sorted(seen), dists


def copy_dist(dist, site_dst):
    copied = 0
    for rel in dist.files or []:
        rel_str = str(rel)
        if "__pycache__" in rel_str or rel_str.startswith("..") or os.path.isabs(rel_str):
            continue
        src = dist.locate_file(rel)
        dst = os.path.join(site_dst, rel_str)
        if not os.path.isfile(src):
            continue
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy2(src, dst)
        copied += 1
    return copied


def patch_pth_file(python_dir):
    candidates = [f for f in os.listdir(python_dir) if f.lower().endswith("._pth")]
    if not candidates:
        raise SystemExit("no python*._pth file found in the embeddable zip")
    path = os.path.join(python_dir, candidates[0])
    with open(path, "r", encoding="utf-8") as handle:
        lines = [line.rstrip("\r\n") for line in handle.readlines()]
    out = []
    has_site_packages = False
    for line in lines:
        stripped = line.strip()
        if stripped.lower() == "import site":
            if stripped != "import site":
                line = "import site"
            out.append(line)
            has_site_packages = has_site_packages or any(
                entry.strip().lower() == "lib\\site-packages" for entry in out
            )
            if not any(entry.strip().lower() == "lib\\site-packages" for entry in out):
                out.insert(len(out) - 1, "Lib\\site-packages")
            continue
        if stripped.lower() == "lib\\site-packages":
            has_site_packages = True
        out.append(line)
    if "import site" not in [line.strip() for line in out]:
        if not any(entry.strip().lower() == "lib\\site-packages" for entry in out):
            out.append("Lib\\site-packages")
        out.append("import site")
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("\n".join(out) + "\n")
    print("patched", os.path.basename(path), "->", " | ".join(out))


def write_notices(path, dists, names):
    versions = ", ".join(
        "%s %s" % (name, dists[name].version) for name in names
    )
    text = """VoiceChanger converter pack — third-party components
=====================================================

This optional pack is downloaded by VoiceChanger only when you choose to
convert an RVC .pth model to ONNX. It is not part of the VoiceChanger
executable.

- Python %s (embeddable distribution) — Python Software Foundation License
  Version 2; see python/LICENSE.txt and https://docs.python.org/3/license.html
- RVC exporter modules in infer/ (RVC-Project/Retrieval-based-Voice-Conversion-WebUI,
  branch 20240604) — MIT License; see RVC_LICENSE.txt
- Python packages copied in Lib/site-packages/ (license files and metadata are
  inside each *.dist-info directory):
      %s

Summary of the package licenses:
- torch (PyTorch) — BSD-3-Clause (third-party components note inside torch's dist-info)
- numpy — BSD-3-Clause (bundles OpenBLAS, see numpy's dist-info)
- scipy — BSD-3-Clause (bundles OpenBLAS)
- onnx — Apache-2.0
- the remaining packages (filelock, fsspec, jinja2, MarkupSafe, ml_dtypes,
  mpmath, networkx, protobuf, setuptools, sympy, typing_extensions) — MIT,
  BSD-3-Clause, Apache-2.0, PSF-2.0 or similar permissive licenses.

This pack is provided "as is", without warranty of any kind.
""" % (sys.version.split()[0], versions)
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        handle.write(text)


def zip_dir(folder, out_path):
    out_path = os.path.abspath(out_path)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    entries = []
    for root, _dirs, files in os.walk(folder):
        for name in files:
            full = os.path.join(root, name)
            entries.append(full)
    total = 0
    with zipfile.ZipFile(out_path, "w", zipfile.ZIP_DEFLATED, compresslevel=6) as zf:
        for full in sorted(entries):
            rel = os.path.relpath(full, folder).replace(os.sep, "/")
            zf.write(full, rel)
            total += 1
            if total % 2000 == 0:
                print("  zipped %d files..." % total, flush=True)
    return total


def main():
    parser = argparse.ArgumentParser(description="Build the VoiceChanger converter pack zip")
    parser.add_argument("--embed-zip", required=True, help="python-3.14.x-embed-amd64.zip")
    parser.add_argument("--out", required=True, help="output zip path")
    parser.add_argument("--work", default="", help="work folder (default: temp dir)")
    args = parser.parse_args()

    names, dists = dependency_closure()
    print("packages:", ", ".join("%s %s" % (n, dists[n].version) for n in names))
    work = args.work or tempfile.mkdtemp(prefix="vc-converter-pack-")
    pack = os.path.join(work, "pack")
    if os.path.isdir(pack):
        shutil.rmtree(pack)
    os.makedirs(pack)
    python_dir = os.path.join(pack, "python")
    os.makedirs(python_dir)

    print("extracting embeddable Python...", flush=True)
    with zipfile.ZipFile(args.embed_zip) as zf:
        zf.extractall(python_dir)
    patch_pth_file(python_dir)

    # With the embeddable Python the `._pth` entries are relative to the folder
    # that contains python.exe, so the packages live in python/Lib/site-packages
    # (found through the `Lib\site-packages` line added by patch_pth_file).
    site_dst = os.path.join(python_dir, "Lib", "site-packages")
    os.makedirs(site_dst)
    for name in names:
        count = copy_dist(dists[name], site_dst)
        print("  %-20s %5d files" % (name, count), flush=True)

    # Converter sources (script + RVC exporter modules + its MIT license).
    shutil.copy2(os.path.join(CONVERTER_SRC, "convert_pth.py"), os.path.join(pack, "convert_pth.py"))
    shutil.copytree(
        os.path.join(CONVERTER_SRC, "infer"), os.path.join(pack, "infer")
    )
    shutil.copy2(os.path.join(CONVERTER_SRC, "RVC_LICENSE.txt"), os.path.join(pack, "RVC_LICENSE.txt"))
    write_notices(os.path.join(pack, "THIRD_PARTY_NOTICES.txt"), dists, names)

    print("zipping pack (this can take a minute)...", flush=True)
    total = zip_dir(pack, args.out)
    digest = hashlib.sha256()
    with open(args.out, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    size = os.path.getsize(args.out)
    print("files: %d" % total)
    print("zip: %s" % os.path.abspath(args.out))
    print("size: %d bytes (%.1f MB)" % (size, size / 1e6))
    print("sha256: %s" % digest.hexdigest())


if __name__ == "__main__":
    main()
