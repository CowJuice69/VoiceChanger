#!/usr/bin/env python3
"""Tests for scripts/build_converter_pack.py using tiny fake converter packs."""
import contextlib
import hashlib
import io
import os
import sys
import tempfile
import unittest
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import build_converter_pack as repack  # noqa: E402


def make_pack(path, entries, date_time=(2019, 5, 6, 7, 8, 10)):
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zf:
        for name, data in entries:
            info = zipfile.ZipInfo(name, date_time=date_time)
            info.compress_type = zipfile.ZIP_STORED if name.endswith("/") else zipfile.ZIP_DEFLATED
            info.external_attr = 0o100600 << 16
            zf.writestr(info, data)


def write_file(path, data):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as handle:
        handle.write(data)


def read_file(path):
    with open(path, "rb") as handle:
        return handle.read()


class RepackTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="vc-repack-test-")
        self.tmp = self._tmp.name
        self.converter = os.path.join(self.tmp, "converter")
        write_file(os.path.join(self.converter, "convert_pth.py"), b"NEW SCRIPT\n")
        write_file(os.path.join(self.converter, "RVC_LICENSE.txt"), b"NEW LICENSE\n")
        write_file(
            os.path.join(self.converter, "infer", "lib", "infer_pack", "models_onnx.py"),
            b"NEW MODELS\n",
        )
        write_file(
            os.path.join(self.converter, "infer", "lib", "infer_pack", "transforms.py"),
            b"NEW TRANSFORMS\n",
        )
        write_file(os.path.join(self.converter, "infer", "lib", "infer_pack", "__pycache__", "x.pyc"), b"junk")
        write_file(os.path.join(self.converter, "README.md"), b"NOT SHIPPED\n")
        write_file(os.path.join(self.converter, "test_convert_pth.py"), b"NOT SHIPPED\n")

        self.pack = os.path.join(self.tmp, "old-pack.zip")
        make_pack(
            self.pack,
            [
                ("python/", b""),
                ("python/python.exe", b"PYTHON EXE"),
                ("python/Lib/site-packages/torch/__init__.py", b"TORCH"),
                ("convert_pth.py", b"OLD SCRIPT\n"),
                ("RVC_LICENSE.txt", b"OLD LICENSE\n"),
                ("THIRD_PARTY_NOTICES.txt", b"NOTICES"),
                ("infer/lib/infer_pack/models_onnx.py", b"OLD MODELS\n"),
                ("infer/lib/infer_pack/extra_old.py", b"KEEP ME\n"),
            ],
        )
        self.sha = hashlib.sha256(read_file(self.pack)).hexdigest()
        self.pin = os.path.join(self.tmp, "converter.rs")
        with open(self.pin, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(
                'pub const PACK_SIZE: u64 = 1;\n'
                'pub const PACK_SHA256: &str = "%s";\n' % self.sha.upper()
            )

    def tearDown(self):
        self._tmp.cleanup()

    def build(self, out_name, pin=None, source=None):
        out = os.path.join(self.tmp, out_name)
        pinned = pin if pin is not None else repack.read_pinned_sha256(self.pin)
        result = repack.build_pack(source or self.pack, out, self.converter, pinned)
        return out, result

    def test_repack_replaces_only_converter_files_and_is_reproducible(self):
        pin_before = read_file(self.pin)
        out1, result1 = self.build("out1.zip")
        out2, result2 = self.build("out2.zip")
        bytes1 = read_file(out1)
        bytes2 = read_file(out2)
        self.assertEqual(bytes1, bytes2)
        self.assertEqual(result1["sha256"], result2["sha256"])
        self.assertEqual(result1["sha256"], hashlib.sha256(bytes1).hexdigest())
        self.assertEqual(result1["size"], len(bytes1))
        self.assertEqual(read_file(self.pin), pin_before)

        self.assertEqual(
            result1["replaced"],
            [
                "RVC_LICENSE.txt",
                "convert_pth.py",
                "infer/lib/infer_pack/models_onnx.py",
            ],
        )
        self.assertEqual(result1["added"], ["infer/lib/infer_pack/transforms.py"])

        with zipfile.ZipFile(out1) as zf:
            self.assertIsNone(zf.testzip())
            names = zf.namelist()
            self.assertEqual(names, sorted(names))
            self.assertEqual(zf.read("convert_pth.py"), b"NEW SCRIPT\n")
            self.assertEqual(zf.read("RVC_LICENSE.txt"), b"NEW LICENSE\n")
            self.assertEqual(
                zf.read("infer/lib/infer_pack/models_onnx.py"), b"NEW MODELS\n"
            )
            self.assertEqual(
                zf.read("infer/lib/infer_pack/transforms.py"), b"NEW TRANSFORMS\n"
            )
            # Untouched entries keep identical content.
            self.assertEqual(zf.read("python/python.exe"), b"PYTHON EXE")
            self.assertEqual(
                zf.read("python/Lib/site-packages/torch/__init__.py"), b"TORCH"
            )
            self.assertEqual(zf.read("THIRD_PARTY_NOTICES.txt"), b"NOTICES")
            self.assertEqual(
                zf.read("infer/lib/infer_pack/extra_old.py"), b"KEEP ME\n"
            )
            self.assertNotIn("README.md", names)
            self.assertNotIn("test_convert_pth.py", names)
            self.assertFalse(any("__pycache__" in n for n in names))
            # Directory entry is kept, and all entries have the fixed timestamp.
            self.assertIn("python/", names)
            for info in zf.infolist():
                self.assertEqual(info.date_time, repack.FIXED_DATE_TIME)
                self.assertEqual(info.comment, b"")

    def test_pin_mismatch_is_rejected_without_writing_output(self):
        out = os.path.join(self.tmp, "out-bad.zip")
        with self.assertRaises(repack.PackError) as ctx:
            repack.build_pack(self.pack, out, self.converter, "0" * 64)
        self.assertIn("SHA-256 mismatch", str(ctx.exception))
        self.assertFalse(os.path.exists(out))
        self.assertFalse(os.path.exists(out + ".part"))

    def test_missing_pin_in_rust_file_is_rejected(self):
        bad_pin = os.path.join(self.tmp, "bad.rs")
        write_file(bad_pin, b"// no pin here\n")
        with self.assertRaises(repack.PackError):
            repack.read_pinned_sha256(bad_pin)

    def test_output_cannot_overwrite_source(self):
        pinned = repack.read_pinned_sha256(self.pin)
        with self.assertRaises(repack.PackError):
            repack.build_pack(self.pack, self.pack, self.converter, pinned)

    def test_unsafe_entry_names_are_rejected(self):
        # Backslashes and NULs are normalized/truncated by Python's zipfile
        # writer, so those two are checked directly in test_validate_entry_name.
        bad_names = [
            "../evil.txt",
            "/absolute.txt",
            "a/../../b.txt",
            "C:/drive.txt",
            "a//b.txt",
            "a/./b.txt",
            "dir./file.txt",
            "",
        ]
        for index, bad in enumerate(bad_names):
            with self.subTest(name=bad):
                bad_zip = os.path.join(self.tmp, "bad-%d.zip" % index)
                make_pack(bad_zip, [("ok.txt", b"ok"), (bad, b"evil")])
                out = os.path.join(self.tmp, "bad-out-%d.zip" % index)
                # Pin the bad zip itself so only the entry-name check can fail.
                pinned = repack.sha256_file(bad_zip)
                with self.assertRaises(repack.PackError) as ctx:
                    repack.build_pack(bad_zip, out, self.converter, pinned)
                self.assertIn("unsafe zip entry name", str(ctx.exception))
                self.assertFalse(os.path.exists(out))

    def test_validate_entry_name_rejects_separators_and_controls(self):
        for bad in ("a\\b.txt", "\\evil.txt", "a/b\x00c.txt", "a/b\nc.txt", "..\\evil"):
            with self.subTest(name=bad):
                with self.assertRaises(repack.PackError):
                    repack.validate_entry_name(bad)
        self.assertEqual(repack.validate_entry_name("infer/lib/infer_pack/models.py"),
                         ("infer/lib/infer_pack/models.py", False))
        self.assertEqual(repack.validate_entry_name("python/"), ("python/", True))

    def test_duplicate_entries_are_rejected(self):
        dup = os.path.join(self.tmp, "dup.zip")
        with zipfile.ZipFile(dup, "w") as zf:
            zf.writestr("convert_pth.py", b"one")
            zf.writestr("convert_pth.py", b"two")
        out = os.path.join(self.tmp, "dup-out.zip")
        pinned = repack.sha256_file(dup)
        with self.assertRaises(repack.PackError) as ctx:
            repack.build_pack(dup, out, self.converter, pinned)
        self.assertIn("duplicate", str(ctx.exception))
        self.assertFalse(os.path.exists(out))

    def test_cli_prints_size_sha_and_replaced_files(self):
        out = os.path.join(self.tmp, "cli.zip")
        stdout = io.StringIO()
        with contextlib.redirect_stdout(stdout):
            code = repack.main(
                [self.pack, "--out", out, "--converter-dir", self.converter, "--pin-file", self.pin]
            )
        self.assertEqual(code, 0)
        text = stdout.getvalue()
        self.assertIn("convert_pth.py", text)
        self.assertIn("infer/lib/infer_pack/models_onnx.py", text)
        self.assertIn("size: %d bytes" % os.path.getsize(out), text)
        self.assertIn("sha256: %s" % repack.sha256_file(out), text)
        self.assertIn("infer/lib/infer_pack/transforms.py", text)


if __name__ == "__main__":
    unittest.main()
