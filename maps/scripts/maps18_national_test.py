#!/usr/bin/env python3
"""Local tests with disposable synthetic data only. No network or credentials."""
import argparse
import contextlib
import gzip
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest

import maps18_national as national


class NationalTests(unittest.TestCase):
    def setUp(self):
        self.files = tempfile.TemporaryDirectory()
        self.addCleanup(self.files.cleanup)
        self.root = Path(self.files.name)
        self.osmium = os.environ.get("OSMIUM", "osmium")
        self.boundary = self.root / "limit.geojson"
        self.pbf = self.root / "source.osm.pbf"
        self.output = self.root / "overview"
        self.limit = {"type": "Feature", "properties": {
            "ISO3166-1": "SA", "admin_level": "2", "boundary": "administrative"},
            "geometry": {"type": "Polygon", "coordinates": [[
                [34, 16], [55, 16], [55, 24.8], [50.4, 24.8], [50.4, 26.85],
                [47.2, 28], [47.2, 32], [34, 32], [34, 16]]]}}
        self.save_limit()

    def save_limit(self):
        national.dump(self.boundary, {"type": "FeatureCollection", "features": [self.limit]})

    def make(self, missing=None):
        xml = self.root / "source.osm"
        nodes, ways = [], []
        for i, (city, (lon, lat)) in enumerate(national.CHECKS.items(), 1):
            if city == missing:
                continue
            a, b = 2 * i, 2 * i + 1
            nodes += [f'<node id="{a}" lon="{lon}" lat="{lat}"><tag k="place" v="city"/>'
                      f'<tag k="name:en" v="{city}"/><tag k="name:ar" v="مثال"/></node>',
                      f'<node id="{b}" lon="{lon + 0.025}" lat="{lat}"/>']
            ways.append(f'<way id="{i}"><nd ref="{a}"/><nd ref="{b}"/>'
                        '<tag k="highway" v="motorway"/></way>')
        # One named node outside the country and one unlabelled node inside.
        nodes += ['<node id="91" lon="57" lat="22"><tag k="place" v="city"/>'
                  '<tag k="name" v="outside"/></node>',
                  '<node id="92" lon="46" lat="23"><tag k="place" v="village"/></node>']
        # A horizontal way crosses the 45° tile seam and the country limit.
        nodes += ['<node id="98" lon="44.85" lat="23"/>', '<node id="99" lon="56" lat="23"/>']
        ways.append('<way id="99"><nd ref="98"/><nd ref="99"/>'
                    '<tag k="highway" v="trunk"/></way>')
        xml.write_text('<osm version="0.6">' + ''.join(nodes + ways) + '</osm>', encoding="utf-8")
        subprocess.run([self.osmium, "cat", str(xml), "-o", str(self.pbf)], check=True)
        return argparse.Namespace(boundary=self.boundary, output=self.output, pbf=self.pbf,
                                  osmium=self.osmium, pbf_sha256=national.digest(self.pbf),
                                  boundary_sha256=national.digest(self.boundary))

    def test_wrong_country(self):
        self.limit["properties"]["ISO3166-1"] = "ZZ"
        self.save_limit()
        with self.assertRaisesRegex(ValueError, "metadata"):
            national.boundary(self.boundary)

    def test_wrong_extent_rectangular_gcc(self):
        self.limit["geometry"]["coordinates"] = [[[34, 16], [60, 16], [60, 33], [34, 33], [34, 16]]]
        self.save_limit()
        with self.assertRaisesRegex(ValueError, "adjacent"):
            national.boundary(self.boundary)

    def test_bad_source_pin(self):
        args = self.make()
        args.pbf_sha256 = "0" * 64
        with self.assertRaisesRegex(ValueError, "checksum"):
            national.build(args)
        self.assertFalse(self.output.exists())

    def test_incomplete_country_no_publish(self):
        with self.assertRaisesRegex(ValueError, "city checks"):
            national.build(self.make(missing="Jazan"))
        self.assertFalse(self.output.exists())

    def test_real_encoder_seams_bounds_immutability_and_tamper(self):
        args = self.make()
        report = national.build(args)
        self.assertEqual(national.verify(self.output), report)
        self.assertEqual(report["audit"]["checked_settlements"], 8)
        self.assertEqual(report["import"]["unnamed_settlements"], 1)
        self.assertFalse(report["source"]["routing"])
        self.assertFalse(report["source"]["city_runtime"])
        with (self.output / "sa-national.pmtiles").open("rb") as archive:
            reader = national.Reader(national.MmapSource(archive))
            self.assertNotIn("spector", reader.metadata())
            p = national.project(national.geo.Point(45, 23))
            x, y = int(1024 * p.x), int(1024 * p.y)

            def road(tile_x):
                encoded = reader.get(10, tile_x, y)
                if encoded:
                    tile = national.mvt.decode(gzip.decompress(encoded))
                    for feature in tile.get("roads", {}).get("features", []):
                        if feature["id"] == 99:
                            return feature["geometry"]["coordinates"]
                return None

            left, right = road(x - 1), road(x)
            self.assertEqual(left[-1][0], national.EXTENT + national.PAD)
            self.assertEqual(right[0][0], -national.PAD)
            self.assertEqual(left[-1][1], right[0][1])
            self.assertIsNone(road(int(1024 * national.project(national.geo.Point(55.8, 23)).x)))
        with self.assertRaisesRegex(ValueError, "immutable"):
            national.build(args)
        (self.output / "places.jsonl").write_bytes(b"")
        with self.assertRaisesRegex(ValueError, "checksum"):
            national.verify(self.output)

    def test_normalized_labels_and_retrieval(self):
        rows = [{"class": "city", "name_ar": "مكة", "name_en": "Mecca", "osm_id": "n1"},
                {"class": "city", "name_ar": "الرياض", "name_en": "Riyadh", "osm_id": "n2"}]
        index = national.index_places("\n".join(json.dumps(p) for p in rows).encode())
        for query in ("Makkah", "mEcCa", "مَكَّة", "مـكه"):
            hit = national.search(index, query, "en", 1)["hits"]
            self.assertEqual(hit[0]["label"], "Mecca")
        self.assertEqual(national.search(index, "رياض", "ar", 1)["hits"][0]["label"], "الرياض")
        for query in ("", "??", "ـ", "x" * 121):
            with self.assertRaises(ValueError):
                national.search(index, query, "ar", 1)

    def test_loopback_read_only_and_local_assets(self):
        args = self.make()
        national.build(args)
        args.port, args.assets = 0, self.root / "fonts"
        (args.assets / "glyphs").mkdir(parents=True)
        files = {}
        for start in (0, 1536, 65024):
            file = f"glyphs/{start}-{start+255}.pbf"
            (args.assets / file).write_bytes(b"test glyph data")
            files[file] = national.digest(args.assets / file)
        national.dump(args.assets / "assets.json", {"schema_version": 1, "files": files,
                                                    "font_stack": "Spector Sans Regular"})
        args.assets_sha256 = national.digest(args.assets / "assets.json")
        args.manifest_sha256 = national.digest(self.output / "manifest.json")
        with national.loopback(args) as service:
            thread = threading.Thread(target=service.serve_forever, kwargs={"poll_interval": 0.01})
            thread.start()
            try:
                self.assertEqual(service.server_address[0], "127.0.0.1")

                def fetch(path, expected=200, method="GET", headers=None):
                    with contextlib.closing(http.client.HTTPConnection(*service.server_address,
                                                                      timeout=3)) as client:
                        client.request(method, path, headers=headers or {})
                        response = client.getresponse()
                        self.assertEqual(response.status, expected)
                        return response.read()

                base = f"http://127.0.0.1:{service.server_port}"
                discovery = json.loads(fetch("/"))
                self.assertFalse(discovery["routing"])
                self.assertEqual(len(discovery["styles"]), 4)
                for url in discovery["styles"]:
                    self.assertTrue(url.startswith(base + "/"))
                    document = json.loads(fetch(url.removeprefix(base)))
                    self.assertEqual(document["sources"]["national"]["url"], base + "/tilejson.json")
                    self.assertTrue(document["glyphs"].startswith(base + "/glyphs/"))
                self.assertEqual(json.loads(fetch("/tilejson.json"))["maxzoom"], 10)
                self.assertIn("coverage", national.mvt.decode(fetch("/tiles/0/0/0.pbf")))
                self.assertEqual(fetch("/tiles/0/0/0.pbf", method="HEAD"), b"")
                self.assertEqual(fetch("/glyphs/Spector%20Sans%20Regular/1536-1791.pbf"),
                                 b"test glyph data")
                result = json.loads(fetch("/search?q=Riyadh&lang=en&limit=1"))
                self.assertEqual(result["hits"][0]["label"], "Riyadh")
                for invalid in ("/search?q=x&q=b", "/search?q=", "/search?q=a&lang=ru",
                                "/search?q=a&limit=0", "/search?q=a&limit=31"):
                    fetch(invalid, 400)
                for missing in ("/tiles/11/0/0.pbf", "/tiles/1/2/1.pbf", "/manifest.json",
                                "/glyphs/../places.jsonl", "/route"):
                    fetch(missing, 404)
                fetch("/", 403, headers={"Host": "example.invalid"})
                fetch("/search", 501, method="POST")
            finally:
                service.shutdown()
                thread.join()
        args.manifest_sha256 = "0" * 64
        with self.assertRaisesRegex(ValueError, "checksum"):
            national.snapshot(args)
        args.manifest_sha256 = national.digest(self.output / "manifest.json")
        (args.assets / file).write_bytes(b"altered")
        with self.assertRaisesRegex(ValueError, "checksum"):
            national.snapshot(args)


if __name__ == "__main__":
    unittest.main()
