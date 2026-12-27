#!/usr/bin/env python3
"""Offline operator-layer regressions; no real downloads, deployments or credentials."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("maps_region", Path(__file__).with_name("maps-region.py"))
mod = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mod)


class RegionTests(unittest.TestCase):
    def test_bbox_valid_invalid_and_limit(self):
        self.assertEqual(mod.bbox([46.45, 24.45, 47.05, 25.05]), [46.45, 24.45, 47.05, 25.05])
        for b in ([46, 24, 45, 25], [0, 0, 4, 2], [0, float("nan"), 1, 2], [0, 0, 181, 2]):
            with self.assertRaises(ValueError):
                mod.bbox(b)

    def test_source_hash_and_size(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t)/"data"
            p.write_bytes(b"source")
            pin = mod.hash_file(p)
            mod.verify(p, pin)
            p.write_bytes(b"modifi")
            with self.assertRaises(ValueError):
                mod.verify(p, pin)
            p.write_bytes(b"excess data")
            with self.assertRaises(ValueError):
                mod.verify(p, pin)

    def test_url_and_slug_rejection(self):
        for url in ("http://example.org/x", "https://u:p@example.org/x",
                    "https://example.org/x?credential=foo", "https://example.org/x#fragment"):
            with self.assertRaises(ValueError):
                mod.https_url(url)
        for name in ("../evil", "", ".hidden", "foo/bar"):
            with self.assertRaises(ValueError):
                mod.slug(name)

    def test_gate_reference_scope_and_selection(self):
        m = {"region": "riyadh", "release": "v1", "inputs": [
            {"dataset": "osm", "provider": "open_street_map", "theme": None},
            {"dataset": "places", "provider": "overture", "theme": "places"},
        ]}
        report = {"region": "riyadh", "release": "v1", "missing_way_nodes": 0,
                  "missing_relation_members": 7, "missing_overture_connectors": 0, "datasets": {
                      "osm": {"records": 8, "geometry_bbox_intersects_region": 4,
                              "osm_highway_ways": 2, "missing_osm_restriction_members": 0,
                              "kinds": {"node": 5, "way": 2, "relation": 1}},
                      "places": {"records": 4, "geometry_bbox_intersects_region": 4}}}
        sel = {"requested_nodes": 5, "requested_ways": 2, "requested_relations": 1}
        self.assertEqual(mod.gates(m, report, sel)["integrity_gate"], "passed")
        self.assertEqual(mod.gates(m, report, sel)["source_scope"], "osm+overture")
        report["datasets"]["osm"]["missing_osm_restriction_members"] = 1
        self.assertEqual(mod.gates(m, report, sel)["integrity_gate"], "failed")
        report["datasets"]["osm"]["missing_osm_restriction_members"] = 0
        report["missing_way_nodes"] = 1
        self.assertEqual(mod.gates(m, report, sel)["integrity_gate"], "failed")
        report["missing_way_nodes"] = 0
        sel["requested_nodes"] = 6
        self.assertEqual(mod.gates(m, report, sel)["integrity_gate"], "failed")

    def test_bundle_tampered_manifest(self):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t)
            (p/"manifest.json").write_text("{}")
            (p/"provenance.json").write_text(json.dumps({"schema_version": 1, "manifest_file_sha256": "0"*64}))
            with self.assertRaises(ValueError):
                mod.load_bundle(p)

    def test_pinned_profile(self):
        p = Path(__file__).resolve().parents[2]/"maps/examples/maps-foundation/riyadh-ruh.json"
        x = mod.profile(p)
        self.assertEqual(x["region"], "sa-riyadh-ruh")
        self.assertTrue(x["bbox"][0] < 46.70 < x["bbox"][2] and x["bbox"][1] < 24.96 < x["bbox"][3])


if __name__ == "__main__":
    unittest.main(verbosity=2)
