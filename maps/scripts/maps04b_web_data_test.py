#!/usr/bin/env python3
"""Test offline data assembly. Set MAPS04B_TEST_CITIES and MAPS04B_TEST_OVERVIEW for real packs."""
import base64
import gzip
import hashlib
import json
import os
from pathlib import Path
import tempfile
import unittest

from pmtiles.tile import TileType, Compression, zxy_to_tileid
from pmtiles.writer import write

import maps04b_web_data as bundle


class DataTests(unittest.TestCase):
    def test_tile_bounds_cover_center_and_zoom(self):
        for key in ("sa-riyadh-ruh", "uz-tashkent"):
            center = bundle.CENTERS[key]
            box = bundle.compact_bounds(center)
            for z in range(8, 17):
                x, y, _, _ = bundle.tile_limits(center * 2, z)
                left, top, right, bottom = bundle.tile_limits(box, z)
                self.assertLessEqual(left, x)
                self.assertGreaterEqual(right, x)
                self.assertLessEqual(top, y)
                self.assertGreaterEqual(bottom, y)

    def test_pack_identity_hash_and_sampling(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "tiny.pmtiles"
            with write(path) as writer:
                for x, y in [(45380, 24499), (45400, 24400)]:
                    writer.write_tile(zxy_to_tileid(16, x, y), gzip.compress(b"test", mtime=0))
                writer.finalize({"tile_type": TileType.MVT, "tile_compression": Compression.GZIP},
                                {"name": "test", "attribution": "test", "vector_layers": [],
                                 "spector": {"source": {"region": "uz-tashkent"}}})
            sha = hashlib.sha256(path.read_bytes()).hexdigest()
            data = bundle.read_tiles(path, sha, "uz-tashkent", False)
            self.assertEqual(len(data["tiles"]), 2)
            compact = bundle.read_tiles(path, sha, "uz-tashkent", True)
            self.assertEqual(set(compact["tiles"]), {"16/45380/24499"})
            with self.assertRaisesRegex(ValueError, "checksum"):
                bundle.read_tiles(path, "0" * 64, "uz-tashkent", False)
            with self.assertRaisesRegex(ValueError, "wrong city"):
                bundle.read_tiles(path, sha, "sa-riyadh-ruh", False)

    def test_reject_mixed_sources(self):
        document = {"version": 8, "sources": {"spector": {"type": "vector"},
                                              "other": {"type": "vector"}}}
        with self.assertRaisesRegex(ValueError, "unexpected style"):
            bundle.bind_styles("uz-tashkent", {}, {"en": document})

    def test_style_rewrite(self):
        data = {"tilejson": {"bounds": [0, 0, 1, 1], "tiles": ["spector://uz-tashkent/tiles/xyz"],
                             "minzoom": 8, "maxzoom": 16, "attribution": "© OSM"}}
        document = {"version": 8, "sources": {"spector": {"type": "vector", "url": "https://invalid"}},
                    "glyphs": "https://invalid/fonts", "sprite": "https://invalid/sprites"}
        bundle.bind_styles("uz-tashkent", data, {"en": document})
        self.assertNotIn("https://", json.dumps(document))
        self.assertEqual(document["glyphs"], "spector://uz-tashkent/glyphs/{fontstack}/{range}.pbf")
        self.assertEqual(document["sprite"], "spector://uz-tashkent/sprite")

    @unittest.skipUnless(os.getenv("MAPS04B_TEST_CITIES") and os.getenv("MAPS04B_TEST_OVERVIEW"),
                         "supply real city and overview directories for the release test")
    def test_real_packs(self):
        cities = Path(os.environ["MAPS04B_TEST_CITIES"])
        overview = Path(os.environ["MAPS04B_TEST_OVERVIEW"])
        full = bundle.build_data(cities, overview)
        compact = bundle.build_data(cities, overview, compact=True)
        self.assertEqual(full["regions"].keys(), bundle.CENTERS.keys())
        for key, region in full["regions"].items():
            small = compact["regions"][key]
            if key == "sa-national":
                self.assertEqual(small["tiles"], region["tiles"])
                self.assertFalse(region["sprites"])
            else:
                self.assertLess(len(small["tiles"]), len(region["tiles"]))
                self.assertEqual(len(region["sprites"]), 4)
                self.assertTrue(base64.b64decode(region["sprites"]["sprite.png"]).startswith(b"\x89PNG"))
            for tile, value in small["tiles"].items():
                self.assertEqual(region["tiles"][tile], value)
            self.assertIn("0-255.pbf", region["glyphs"])
            if "ar" in region["styles"]:
                for code in (1536, 64256, 64512, 64768, 65024):
                    self.assertIn(f"{code}-{code + 255}.pbf", region["glyphs"])
            for name, document in region["styles"].items():
                self.assertNotIn("127.0.0.1", json.dumps(document))
                self.assertEqual(document["glyphs"], f"spector://{key}/glyphs/{{fontstack}}/{{range}}.pbf")
                self.assertIn(name.removesuffix("-dark") + "-dark", region["styles"])
            for value in region["tiles"].values():
                self.assertTrue(gzip.decompress(base64.b64decode(value, validate=True)))


if __name__ == "__main__":
    unittest.main()
