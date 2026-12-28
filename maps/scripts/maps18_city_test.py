#!/usr/bin/env python3
"""Offline regression checks. No downloads or production selections."""
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch
import uuid

import maps18_city as city
import maps18_qa as qa


class CityTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.region = city.CITIES[0]
        self.profile = city.profile(self.region)
        self.tenant = str(uuid.uuid4())

    def fake(self):
        p = self.profile
        osm = self.root / "osm"
        osm.mkdir()
        (overture := self.root / "overture" / self.region).mkdir(parents=True)
        binary = osm / (self.region + ".osm.pbf")
        binary.write_bytes(b"dummy")
        p["osm"]["output_sha256"] = city.sha(binary)
        places = overture / "places-cdla.parquet"
        places.write_bytes(b"dummy")
        lock = p["overture"]
        lock["poi_sha256"] = city.sha(places)
        source = dict(p["osm"], region=self.region, bbox=p["bounds"], nodes=10, ways=1,
                      node_bounds=p["bounds"], output_bytes=5)
        src = osm / (self.region + ".json")
        city.write(src, source)
        ext = dict(stac_sha256=lock["stac_sha256"], profile_region=self.region,
                   bbox=p["bounds"], records=lock["records"])
        city.write(overture / "spec.json", [dict(theme="places", license="CDLA-Permissive-2.0",
                   dataset="overture-places-cdla", file=places.name, bytes=5,
                   upstream_release=lock["release"], sha256=lock["poi_sha256"], extraction=ext)])
        return src, binary, places

    def build_inputs(self):
        with patch.object(city, "profile", return_value=self.profile):
            return city.inputs(self.region, self.root / "osm", self.root / "overture", "v1")

    def test_pin_sources_and_geometry(self):
        src, osm, places = self.fake()
        self.assertEqual(self.build_inputs()[1], [osm, places])
        original = city.load(src)
        for diff in (dict(region=city.CITIES[1]), dict(nodes=3_000_001), dict(ways=600_001),
                     dict(node_bounds=[0,0,180,90]), dict(output_sha256="0"*64),
                     dict(unresolved_turn_members=[]), dict(source_date="today"), dict(missing_way_nodes=1)):
            city.write(src, original | diff)
            with self.assertRaises(ValueError):
                self.build_inputs()

    def test_tamper_unchanged_length(self):
        _, binary, places = self.fake()
        for path in (binary, places):
            path.write_bytes(b"other")
            with self.assertRaisesRegex(ValueError, "invalid source"):
                self.build_inputs()
            path.write_bytes(b"dummy")

    def test_reject_symlink(self):
        _, binary, places = self.fake()
        places.unlink()
        places.symlink_to(binary)
        with self.assertRaisesRegex(ValueError, "invalid source"):
            self.build_inputs()

    def test_unknown_release(self):
        for bad in ("", "../tmp", "A/B", ".hidden", "1"*81):
            with self.assertRaisesRegex(ValueError, "invalid release"):
                city.inputs(self.region, self.root, self.root, bad)

    def test_corrupt_release(self):
        objects = {}
        for role, name in city.ROLES.items():
            f = self.root / "objects" / name
            f.parent.mkdir(exist_ok=True, parents=True)
            f.write_bytes(b"dummy")
            objects[role] = dict(path=name, sha256=city.sha(f), bytes=5)
        doc = dict(schema_version=1, quality="engineering_only", country_iso="UZ",
                   bounds=self.profile["bounds"], source_manifest_sha256="a"*64,
                   pin=dict(region_id=self.region), objects=objects)
        city.write(self.root / "city.json", doc)
        self.assertEqual(city.spec(self.root, self.tenant, 1, 2)["files"], city.ROLES)
        for tenant, start, end in ((self.tenant, 2, 1), (str(uuid.UUID(int=0)), 1, 2)):
            with self.assertRaises(ValueError):
                city.spec(self.root, tenant, start, end)
        (self.root / "objects/graph.zst").write_bytes(b"other")
        with self.assertRaisesRegex(ValueError, "corrupt release object"):
            city.spec(self.root, self.tenant, 1, 2)

    def test_corpora(self):
        for region in city.CITIES:
            cfg = city.profile(region)
            tests = list(qa.pairs(region, cfg["bounds"]))
            self.assertEqual(len({(a,b) for a,b,_ in tests if a != b}), 50)
            queries = city.load(qa.CASES / "search-cases.json")[region]
            self.assertEqual(len({q["query"] for q in queries}), 50)
            for q in queries:
                self.assertIn(q["language"], cfg["policy"]["locales"])
                self.assertTrue(q["expected_any"])
            for point in city.load(qa.CASES / "airport-approaches.json")[region]:
                self.assertTrue(qa.within(point, cfg["bounds"]))

    def test_diagnostic_language_matching(self):
        self.assertEqual(qa.rank(["B", "  Чорсу (рынок) "], ["чорсу"]), 2)
        self.assertEqual(qa.rank(["الرِّياض"], ["الرياض"]), 1)
        self.assertIsNone(qa.rank(["Chorsun"], ["Chorsu"]))
        self.assertEqual(qa.timing(list(range(1,101)))["p95_ms"], 95)
        with self.assertRaisesRegex(ValueError, "empty reference"):
            qa.rank(["x"], [".."])


if __name__ == "__main__":
    unittest.main()
