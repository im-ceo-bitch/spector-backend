#!/usr/bin/env python3
"""Negative controls for offline receipt reconciliation and release staging."""
from copy import deepcopy
from pathlib import Path
import tempfile
import unittest

from maps11_release import compare, member
from maps20_acceptance import keyed, lifecycle, percentile, road


class TestReadiness(unittest.TestCase):
    def test_member_escape(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            good = root/"test"
            good.write_text("test")
            (root/"link").symlink_to(good)
            self.assertEqual(member(root, "test"), good)
            for bad in ("link", "../test", str(good), "."):
                with self.assertRaises(ValueError):
                    member(root, bad)

    def test_scope_and_noop(self):
        cfg = dict(pin=dict(region_id="uz-tashkent", graph_sha256="a", map_release="1"),
                   bounds=[1, 2, 3, 4], country_iso="UZ")
        old = (cfg, dict(tiles="a", graph="a", access="a", zones="a"), {})
        new = deepcopy(old)
        with self.assertRaises(ValueError):
            compare(old, new)
        new[1]["tiles"] = "b"
        self.assertEqual(compare(old, new), ["tiles"])
        new[0]["pin"]["graph_sha256"] = "b"
        with self.assertRaises(ValueError):
            compare(old, new)
        new[0]["pin"].update(graph_sha256="a", region_id="sa-riyadh-ruh")
        with self.assertRaises(ValueError):
            compare(old, new)
        with self.assertRaises(ValueError):
            keyed([dict(region="uz-tashkent")]*2)

    def test_restart_is_exact(self):
        steps = [dict(action=a, generation=g, release_sha256=str(g)*64, snap="OK", stale_rejected=g > 1)
                 for a, g in zip(("init", "activate", "rollback", "restart"), (1, 2, 3, 3))]
        pin = dict(region_id="sa-riyadh-ruh")
        city = dict(pin=pin, objects=dict(tiles=dict(sha256="new")))
        report = dict(pin=pin, region=pin["region_id"], mode="sandbox", strategy="whole_region",
                      published=False, production_authorized=False, changed=["tiles"], steps=steps,
                      previous=dict(tiles="old"), candidate=dict(tiles="new"))
        self.assertIn("verified", lifecycle(report, city))
        steps[3]["release_sha256"] = "f"*64
        with self.assertRaises(ValueError):
            lifecycle(report, city)

    def test_all_requests_include_misses(self):
        self.assertEqual(percentile([1]*94+[800]*6), 800)
        for samples in ([], [-1], [float("inf")], [float("nan")]):
            with self.assertRaises(ValueError):
                percentile(samples)

    def test_duplicates_cannot_fill_quota(self):
        item = dict(region="A", release="R", pin="G", parallel={}, serial=dict(attempted=500),
                    rows=[dict(index=i, **{"from": 1, "to": 2}) for i in range(500)])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            road(item, dict(region_id="A", map_release="R", graph_sha256="G"))


if __name__ == "__main__":
    unittest.main()
