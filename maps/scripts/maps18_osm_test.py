#!/usr/bin/env python3
"""Offline MAPS-18 OSM checks. A small synthetic polygon tests geometry only."""
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import maps18_osm as m


class ExtractionTests(unittest.TestCase):
    def test_service_and_halo_distinct(self):
        self.assertEqual(m.expanded("uz-tashkent"), [69.025, 41.135, 69.495, 41.465])
        self.assertEqual(m.expanded("sa-riyadh-ruh"), [46.425, 24.425, 47.075, 25.075])
        with self.assertRaises(KeyError):
            m.expanded("sa-national")

    def test_source_named_and_pinned(self):
        for key, (size, digest) in m.SOURCES.items():
            self.assertTrue(m.source_url(key).endswith(f"/{key}/{key}-261227.osm.pbf"))
            self.assertGreater(size, 0)
            self.assertRegex(digest, "^[a-f0-9]{64}$")
        with self.assertRaises(ValueError):
            m.source_url("gcc-states-latest")

    def test_size_and_hash(self):
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "part"
            p.write_bytes(b"abc")
            digest = m.sha(p)
            m.verify(p, 3, digest)
            with self.assertRaisesRegex(ValueError, "size"):
                m.verify(p, 4, digest)
            p.write_bytes(b"xyz")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                m.verify(p, 3, digest)

    def test_no_fallback_from_local_to_network(self):
        with tempfile.TemporaryDirectory() as d, patch.object(m.urllib.request, "urlopen") as net:
            with self.assertRaises(ValueError):
                m.acquire("uzbekistan", Path(d), Path(d))
            net.assert_not_called()

    def test_existing_files_are_not_replaced(self):
        with tempfile.TemporaryDirectory() as d:
            prior = Path(d) / "uz-tashkent.json"
            prior.write_text("{}")
            with patch.object(sys, "argv", ["maps18_osm.py", "--output-dir", d]):
                with self.assertRaisesRegex(ValueError, "fresh output"):
                    m.main()
            self.assertEqual(json.loads(prior.read_text()), {})

    def test_turn_gap_is_never_silently_accepted(self):
        # An extraction-only loss must be rejected even if its ID resembles
        # a known defect: verify that the upstream source has the same issue.
        def fake(*cmd, **kwargs):
            from subprocess import CompletedProcess
            if cmd[1] == "fileinfo":
                return CompletedProcess(cmd, 0, "4")
            if cmd[1:3] == ("check-refs", "-ri") and "closure" in str(cmd[-1]):
                return CompletedProcess(cmd, 1, "w141129835 in r1910004\n")
            return CompletedProcess(cmd, 0, "")
        with patch.object(m, "run", side_effect=fake):
            with self.assertRaisesRegex(ValueError, "lost during extraction"):
                m.verify_turns("osmium", "pbf", "source", "uz-tashkent", Path("."))
            with self.assertRaisesRegex(ValueError, "review changed"):
                m.verify_turns("osmium", "pbf", "source", "sa-riyadh-ruh", Path("."))


@unittest.skipUnless(importlib.util.find_spec("shapely"), "install Shapely for country checks")
class BoundaryTests(unittest.TestCase):
    def setUp(self):
        self.feature = {"type": "Feature", "properties": {
            "ISO3166-1": "SA", "admin_level": "2", "@type": "relation",
            "@id": m.SA_RELATION, "@version": 174, "boundary": "administrative",
            "ignore": "transient tag"},
            "geometry": {"type": "MultiPolygon", "coordinates": [
                [[[39, 19], [50.3, 19], [50.3, 27], [39, 27], [39, 19]]],
                [[[42, 16.6], [42.2, 16.6], [42.2, 17], [42, 17], [42, 16.6]]]
            ]}}

    def test_islands_preserved(self):
        f, bounds = m.country_feature([self.feature])
        self.assertEqual(len(f["geometry"]["coordinates"]), 2)
        self.assertEqual(bounds, [39, 16.6, 50.3, 27])
        self.assertNotIn("ignore", f["properties"])
        self.feature["geometry"]["coordinates"].pop()
        with self.assertRaisesRegex(ValueError, "incomplete national"):
            m.country_feature([self.feature])

    def test_ambiguous_or_other_country(self):
        for features in ([], [self.feature, self.feature]):
            with self.assertRaises(ValueError):
                m.country_feature(features)
        self.feature["properties"]["ISO3166-1"] = "AE"
        with self.assertRaises(ValueError):
            m.country_feature([self.feature])

    def test_rectangle_including_neighbours_rejected(self):
        self.feature["geometry"] = {"type": "Polygon", "coordinates": [
            [[34, 16], [56, 16], [56, 32], [34, 32], [34, 16]]
        ]}
        with self.assertRaisesRegex(ValueError, "neighbouring"):
            m.country_feature([self.feature])


if __name__ == "__main__":
    unittest.main()
