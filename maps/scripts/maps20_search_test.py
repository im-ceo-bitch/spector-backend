"""Synthetic scorer tests. No OSM extracts, Swift runtime or live server needed."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import maps20_search as suite


class SearchAcceptance(unittest.TestCase):
    def test_deterministic_disjoint_queries(self):
        # Reverse input iteration and verify the exact selected cohort.
        region = "sa-riyadh-ruh"
        pool = {"number": [(f"way:{n}", "شارع اختبار", str(n)) for n in range(1, 120)]}
        for i, (lang, text) in enumerate((("ar", "اختبار"), ("en", "example"))):
            pool[lang] = [(f"node:{i * 100 + n}", f"{n} {text}", "") for n in range(90)]
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            (root / "inputs").mkdir()
            pbf = root / "inputs" / (region + ".osm.pbf")
            pbf.write_bytes(b"stub")
            pin = dict(region_id=region, map_release="test")
            manifest = dict(region=region, release="test", inputs=[dict(file=pbf.name, sha256=suite.sha(pbf))])
            (root / "city.json").write_text(json.dumps(dict(pin=pin, bounds=[])))
            (root / "inputs/manifest.json").write_text(json.dumps(manifest))
            with patch.object(suite, "raw_pool", return_value=pool):
                first = suite.corpus(root)
                for group in pool.values():
                    group.reverse()
                self.assertEqual(first, suite.corpus(root))
                pbf.write_bytes(b"different")
                with self.assertRaisesRegex(ValueError, "pin mismatch"):
                    suite.corpus(root)
        cases, labels, _ = first
        self.assertEqual(len({c["expected_id"] for c in cases}), 256)
        self.assertEqual(len({c["query"] for c in cases}), 256)
        self.assertEqual(len(labels), 50)
        structured = [c for c in cases if c["task"] == "address_structured"]
        self.assertEqual(len(structured), 32)
        for case in structured:
            self.assertEqual(case["request"]["query"], "")
            self.assertEqual(case["request"]["structured_address"]["building_number"], case["number"])
        for case in cases:
            if case["task"] == "arabic_digits":
                self.assertTrue(case["query"].endswith(case["number"].translate(suite.DIGITS)))

    def test_errors_stay_in_denominator(self):
        summary = suite.stats([
            dict(status="OK", hits=1, rank=1, ms=1),
            dict(status="OK", hits=5, rank=5, ms=3),
            dict(status="OK", hits=0, rank=None, ms=2),
            dict(status="INVALID_REQUEST", hits=0, rank=None, ms=100),
        ])
        self.assertEqual((summary["count"], summary["top1"], summary["top5"]), (4, 1, 2))
        self.assertEqual((summary["zero_hits"], summary["failures"]), (1, 1))
        self.assertEqual((summary["p50_ms"], summary["p95_ms"], summary["p99_ms"]), (2, 100, 100))

    def test_paired_report(self):
        old = dict(version="test", pin={}, source_pbf_sha256="a", corpus_sha256="b",
                   labels_sha256="c", server_sha256="d",
                   rows=[dict(index=i, task="test", locale="en", status="OK", hits=1, rank=1)
                         for i in range(306)])
        current = copy.deepcopy(old)
        current["rows"][0].update(hits=0, rank=None)
        current["rows"][-1].update(hits=4, rank=4)
        totals = suite.comparison(old, current)
        self.assertEqual(totals["source_identity"]["lost_top5"], 1)
        self.assertEqual(totals["source_identity"]["newly_empty"], 1)
        self.assertEqual(totals["prior_label_controls"]["lost_top1"], 1)
        self.assertEqual(totals["prior_label_controls"]["lost_top5"], 0)
        current["corpus_sha256"] = "changed"
        with self.assertRaisesRegex(ValueError, "baseline changed"):
            suite.comparison(old, current)


if __name__ == "__main__":
    unittest.main()
