#!/usr/bin/env python3
"""Offline label coverage checks. Run in the same environment as the tile verifier."""
from pathlib import Path
import runpy
import unittest

check = runpy.run_path(str(Path(__file__).with_name("maps-cartography-verify.py")))["check_coverage"]


class CoverageTests(unittest.TestCase):
    def setUp(self):
        self.audit = {
            "archive_sha256": "4" * 64,
            "label_codepoints": [0x0995, 0x09BE, 0x200D, 0xFE0F, 0x064B, 0x062A, 0x41],
        }

    def test_missing_ink_and_combining_marks_are_not_controls(self):
        report = check(self.audit, {0x41, 0x062A, 0x0995})
        self.assertFalse(report["coverage_pass"])
        group = report["locales"]["all_source_labels"]
        self.assertEqual(group["missing_visible"], [0x064B, 0x09BE])
        self.assertEqual(group["shaping_controls"], [0x200D, 0xFE0F])

    def test_scope_tracks_each_style_fallback(self):
        self.audit["display_label_codepoints"] = {
            "ar": [0x062A, 0x064B], "en": [0x41, 0x200D, 0xFE0F],
        }
        report = check(self.audit, {0x41, 0x062A, 0x064B})
        self.assertTrue(report["coverage_pass"])
        self.assertTrue(report["device_shaping_review_required"])
        self.assertEqual(report["basis"], "style_candidates")
        self.audit["display_label_codepoints"]["en"].append(0x0995)
        report = check(self.audit, {0x41, 0x062A, 0x064B})
        self.assertEqual(report["locales"]["en"]["missing_visible"], [0x0995])
        self.assertEqual(report["locales"]["ar"]["missing_visible"], [])

    def test_invalid_input_cannot_report_success(self):
        for invalid in [0xD801, -1, 0x110000, True, "A", 0x42]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                self.audit["display_label_codepoints"] = {"ar": [invalid]}
                check(self.audit, set())


if __name__ == "__main__":
    unittest.main()
