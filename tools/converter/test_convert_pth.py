#!/usr/bin/env python3
"""Unit tests for the pure sample-rate parsing in convert_pth.py.

Standard library only; torch is never imported.
"""
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
if HERE not in sys.path:
    sys.path.insert(0, HERE)

import convert_pth  # noqa: E402


class ParseSampleRateTests(unittest.TestCase):
    def test_accepts_webui_tags(self):
        self.assertEqual(convert_pth.parse_sample_rate("40k"), 40000)
        self.assertEqual(convert_pth.parse_sample_rate("48k"), 48000)

    def test_accepts_applio_integers(self):
        self.assertEqual(convert_pth.parse_sample_rate(40000), 40000)
        self.assertEqual(convert_pth.parse_sample_rate(48000), 48000)

    def test_accepts_numeric_strings(self):
        self.assertEqual(convert_pth.parse_sample_rate("40000"), 40000)
        self.assertEqual(convert_pth.parse_sample_rate("48000"), 48000)

    def test_tags_are_case_insensitive_and_trimmed(self):
        self.assertEqual(convert_pth.parse_sample_rate(" 40K "), 40000)
        self.assertEqual(convert_pth.parse_sample_rate("48K"), 48000)
        self.assertEqual(convert_pth.parse_sample_rate(" 48000\n"), 48000)

    def test_rejects_booleans(self):
        for value in (True, False):
            with self.assertRaises(ValueError) as ctx:
                convert_pth.parse_sample_rate(value)
            self.assertIn("unsupported sample rate", str(ctx.exception))

    def test_rejects_other_rates(self):
        for value in (32000, 44100, 0, -48000, "32k", "44k", "44100", "", "48 khz"):
            with self.assertRaises(ValueError) as ctx:
                convert_pth.parse_sample_rate(value)
            self.assertIn("unsupported sample rate", str(ctx.exception))
        self.assertIn("32000", str(self._error(32000)))
        self.assertIn("32k", str(self._error("32k")))

    def test_rejects_other_types(self):
        for value in (None, 40000.0, 48000.0, [], {}, b"40k"):
            with self.assertRaises(ValueError) as ctx:
                convert_pth.parse_sample_rate(value)
            self.assertIn("unsupported sample rate", str(ctx.exception))

    def _error(self, value):
        with self.assertRaises(ValueError) as ctx:
            convert_pth.parse_sample_rate(value)
        return ctx.exception


class ResolveSampleRateTests(unittest.TestCase):
    def test_missing_sr_uses_config(self):
        self.assertEqual(convert_pth.resolve_sample_rate("40k"), 40000)
        self.assertEqual(convert_pth.resolve_sample_rate(40000), 40000)
        self.assertEqual(convert_pth.resolve_sample_rate(48000, None), 48000)

    def test_matching_sr_and_config(self):
        self.assertEqual(convert_pth.resolve_sample_rate("48k", "48k"), 48000)
        self.assertEqual(convert_pth.resolve_sample_rate("40k", 40000), 40000)
        self.assertEqual(convert_pth.resolve_sample_rate(40000, "40k"), 40000)
        self.assertEqual(convert_pth.resolve_sample_rate(40000, 40000), 40000)
        self.assertEqual(convert_pth.resolve_sample_rate(48000, "48000"), 48000)
        self.assertEqual(convert_pth.resolve_sample_rate("48000", 48000), 48000)

    def test_mismatch_is_rejected(self):
        with self.assertRaises(ValueError) as ctx:
            convert_pth.resolve_sample_rate("40k", "48k")
        self.assertIn("mismatch", str(ctx.exception))
        self.assertIn("'sr'=48k", str(ctx.exception))
        self.assertIn("40000", str(ctx.exception))

        with self.assertRaises(ValueError) as ctx:
            convert_pth.resolve_sample_rate(40000, 48000)
        self.assertIn("mismatch", str(ctx.exception))
        self.assertIn("'sr'=48000", str(ctx.exception))
        self.assertIn("40000", str(ctx.exception))

    def test_invalid_sr_is_rejected(self):
        with self.assertRaises(ValueError) as ctx:
            convert_pth.resolve_sample_rate(40000, "32k")
        self.assertIn("unsupported sample rate", str(ctx.exception))


class SafetyTests(unittest.TestCase):
    def test_import_does_not_need_torch(self):
        self.assertNotIn("torch", sys.modules)

    def test_checkpoint_loading_is_always_weights_only(self):
        import ast

        with open(os.path.join(HERE, "convert_pth.py"), encoding="utf-8") as handle:
            tree = ast.parse(handle.read())
        loads = []
        for node in ast.walk(tree):
            if (
                isinstance(node, ast.Call)
                and isinstance(node.func, ast.Attribute)
                and node.func.attr == "load"
                and isinstance(node.func.value, ast.Name)
                and node.func.value.id == "torch"
            ):
                keywords = {kw.arg: kw.value for kw in node.keywords if kw.arg}
                loads.append(keywords)
        self.assertTrue(loads, "expected a torch.load call")
        for keywords in loads:
            self.assertIn("weights_only", keywords)
            value = keywords["weights_only"]
            self.assertIsInstance(value, ast.Constant)
            self.assertIs(value.value, True)


if __name__ == "__main__":
    unittest.main()
