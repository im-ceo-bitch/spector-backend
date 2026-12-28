#!/usr/bin/env python3
"""Synthetic tests plus optional full native readback of the private atlas."""

from contextlib import closing
import gzip
import json
import os
from pathlib import Path
import sqlite3
import unittest

from mapbox_vector_tile.Mapbox import vector_tile_pb2 as pb
from pmtiles.reader import MemorySource, all_tiles

from maps18_city import sha
from maps19_native_pack import CITY_LANGUAGES, destination_tile, merged_tile, native_style, tile_rows
from maps19_native_pack_index import SCHEMA, insert_cards, normalize, term_set


def sample(layer_name):
    tile = pb.tile()
    layer = tile.layers.add(name=layer_name, version=2, extent=4096)
    layer.keys.append("osm_id")
    layer.values.add(string_value="node:1")
    feature = layer.features.add(id=1, type=1)
    feature.tags.extend((0, 0))
    feature.geometry.extend((9, 10, 20))
    return gzip.compress(tile.SerializeToString(), mtime=0)


class NativePackTests(unittest.TestCase):
    def test_xyz_to_tms(self):
        self.assertEqual(destination_tile(0, 0, 0), (0, 0, 0))
        self.assertEqual(destination_tile(16, 35241, 24988), (16, 35241, 40547))
        for invalid in ((0, 1, 0), (1, 0, 2), (1, -1, 0), (-1, 0, 0), (23, 0, 0)):
            with self.assertRaises(ValueError):
                destination_tile(*invalid)

    def test_layer_preservation_and_supplement_only(self):
        base, extra = sample("buildings"), sample("supplement")
        self.assertEqual(merged_tile(base, None, {"buildings"}), base)
        self.assertEqual(merged_tile(None, extra, {"buildings"}), extra)
        result = merged_tile(base, extra, {"buildings"})
        self.assertEqual(gzip.decompress(result), gzip.decompress(base) + gzip.decompress(extra))
        decoded = pb.tile.FromString(gzip.decompress(result))
        self.assertEqual([v.name for v in decoded.layers], ["buildings", "supplement"])
        self.assertTrue(all(layer.features[0].id == 1 for layer in decoded.layers))

    def test_reject_foreign_layer_and_bad_bytes(self):
        with self.assertRaises(ValueError):
            merged_tile(sample("roads"), sample("addresses"), {"roads"})
        with self.assertRaises(ValueError):
            merged_tile(sample("supplement"), None, {"roads"})
        with self.assertRaises(OSError):
            merged_tile(b"not gzip", None, {"roads"})
        with self.assertRaises(ValueError):
            list(tile_rows(dict(tilejson={"vector_layers": []}, tiles={}, supplement={"15/0/0": ""},
                                minzoom=4, maxzoom=16)))

    def test_style_isolation(self):
        style = dict(version=8, sources={"national": {"type": "vector"}}, layers=[{"source": "national"}])
        native = native_style(style, False, False)
        self.assertEqual(native["sources"], {"spector": {"type": "vector", "url": "mbtiles://spector"}})
        self.assertEqual(native["layers"][0]["source"], "spector")
        self.assertEqual(native["glyphs"], "asset://spector/{fontstack}/{range}.pbf")
        self.assertNotIn("sprite", native)
        for bad in (dict(style, imports=[{}]), dict(style, layers=[{"source": "other"}]),
                    dict(style, metadata={"hidden": "https://example.org/map"}),
                    dict(style, layers=[{"layout": {"text-font": ["Unknown"]}}])):
            with self.assertRaises(ValueError):
                native_style(bad, False, False)

    def test_key_normalization_and_numbers(self):
        self.assertEqual(normalize("Фидоийлар кўчаси 29"), normalize("Fidoiylar ko‘chasi 29"))
        self.assertEqual(normalize("أَحْمَد ٧٠٥٤"), "احمد 7054")
        keys = term_set("A", [], "Fidoiylar ko'chasi", "12/1", None, True)
        self.assertEqual(keys, ["fidoiylar 12/1", "fidoiylar kochasi 12/1"])
        self.assertNotIn("a 12", term_set("A", [], "A", "12a", None, True))
        self.assertEqual(term_set("12", [], None, "12", None, True), [])

    def test_id_scope_and_door_integrity(self):
        card = dict(name="One", lon=1.1, lat=2.2, category="shop", phone="+12345678")
        item = dict(streets=["Example"], addresses={"way:1":[1, 2, 0, "12"]}, places={"way:1":card},
                    entrances={"way:1":[["node:2", 1.01, 2.01, "entrance"]]}, access={"way:1":{"node:2":False}})
        with closing(sqlite3.connect(":memory:")) as db:
            db.executescript(SCHEMA)
            counts = insert_cards(db, [], item, [0, 0, 3, 4])
            self.assertEqual(counts, dict(cards=1, doors=1, terms=2))
            self.assertEqual(db.execute("SELECT number, phone FROM cards").fetchone(), ("12", "+12345678"))
            self.assertEqual(db.execute("SELECT linked FROM doors").fetchone(), (0,))
        for wrong in (dict(item, access={"way:1":{"node:2":"true"}}),
                      dict(item, entrances={"way:1":[["node:2", 10, 20, "entrance"]]})):
            with closing(sqlite3.connect(":memory:")) as db:
                db.executescript(SCHEMA)
                with self.assertRaises(ValueError):
                    insert_cards(db, [], wrong, [0, 0, 3, 4])


@unittest.skipUnless(os.environ.get("MAPS19_ATLAS"), "set MAPS19_ATLAS for a real offline package")
class NativePackReadback(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(os.environ["MAPS19_ATLAS"])
        manifest = json.loads((cls.root / "atlas.json").read_bytes())
        cls.regions = {r["id"]: r for r in manifest["regions"]}
        if manifest["schema"] != 1 or cls.regions.keys() != CITY_LANGUAGES.keys():
            raise ValueError("unexpected manifest")

    def test_file_hashes_and_themes(self):
        listed = {}
        for line in (self.root / "SHA256SUMS").read_text().splitlines():
            digest, name = line.split("  ", 1)
            listed[name] = digest
        actual = {p.relative_to(self.root).as_posix(): sha(p) for p in self.root.rglob("*")
                  if p.is_file() and p.name != "SHA256SUMS"}
        self.assertEqual(listed, actual)
        for key, r in self.regions.items():
            self.assertEqual(actual[key + "/map.mbtiles"], r["mbtiles_sha256"])
            for lang in r["locales"]:
                for suffix in ("", "-dark"):
                    style = json.loads((self.root / key / f"style-{lang}{suffix}.json").read_bytes())
                    self.assertEqual(style["sources"], {"spector": {"type": "vector", "url": "mbtiles://spector"}})
                    self.assertNotRegex(json.dumps(style), r"https?://")
                    self.assertEqual("sprite" in style, key != "sa-national")
                    self.assertEqual(any(x["id"] == "estimated-footprints" for x in style["layers"]),
                                     key != "sa-national")
                    for layer in style["layers"]:
                        for font in layer.get("layout", {}).get("text-font", []):
                            self.assertTrue((self.root / key / "glyphs" / font / "0-255.pbf").is_file())

    def test_sqlite_lookup(self):
        examples = {
            "uz-tashkent": {"Фидоийлар кўчаси 29": "relation:13068899", "Tuzel 1 mavzesi 37a": "relation:10463661",
                            "Safar Hotel": "000221d2-3c63-4320-9555-66e8ac43d8af"},
            "sa-riyadh-ruh": {"Amr Bin Umaia Azzamri Road ٧٠٥٤": "way:330086856",
                              "Pampa Grill": "0073a194-5697-45c9-a8b5-48ca7ce2bfd7",
                              "3135 Abdullah Alsahmi Street": "056a6f23-34a7-40b6-b7f6-b41f896f25cd"},
            "sa-national": {"Jeddah": "n1933393717"},
        }
        for key, r in self.regions.items():
            path = self.root / key / "map.mbtiles"
            with closing(sqlite3.connect(path.resolve().as_uri()+"?mode=ro&immutable=1", uri=True)) as db:
                self.assertEqual(db.execute("PRAGMA integrity_check").fetchall(), [("ok",)])
                self.assertFalse(db.execute("PRAGMA foreign_key_check").fetchall())
                meta = dict(db.execute("SELECT name, value FROM metadata"))
                self.assertEqual(meta["region"], key)
                self.assertEqual(meta["graph_sha256"], r["graph_sha256"] or "")
                self.assertEqual(meta["format"], "pbf")
                for table in ("cards", "terms", "doors", "tiles"):
                    self.assertEqual(db.execute("SELECT count(*) FROM "+table).fetchone()[0], r["counts"][table])
                for label, expected in examples[key].items():
                    ids = db.execute("SELECT id FROM cards JOIN terms ON terms.card=cards.rowid WHERE term=?",
                                     (normalize(label),)).fetchall()
                    self.assertIn((expected,), ids)
                if key == "uz-tashkent":
                    self.assertEqual(db.execute("SELECT id,linked FROM doors WHERE site_id='relation:13068899'")
                                     .fetchall(), [("node:8990335511", 1)])

    @unittest.skipUnless(os.environ.get("MAPS19_CITIES") and os.environ.get("MAPS19_PLACES")
                         and os.environ.get("MAPS19_OVERVIEW"), "set MAPS19 source paths for full readback")
    def test_every_mvt_reproduces_source_layers(self):
        for key, region in self.regions.items():
            if key == "sa-national":
                base = Path(os.environ["MAPS19_OVERVIEW"]) / "sa-national.pmtiles"
                extra = {}
            else:
                base = Path(os.environ["MAPS19_CITIES"]) / key / "objects/city.pmtiles"
                sup = Path(os.environ["MAPS19_PLACES"]) / key / "buildings.pmtiles"
                extra = dict(all_tiles(MemorySource(sup.read_bytes())))
            self.assertEqual(sha(base), region["archive_sha256"])
            tiles = dict(all_tiles(MemorySource(base.read_bytes())))
            path = self.root / key / "map.mbtiles"
            with closing(sqlite3.connect(path.resolve().as_uri()+"?mode=ro&immutable=1", uri=True)) as db:
                for z, x, y, blob in db.execute("SELECT * FROM tiles"):
                    xyz = (z, x, (1 << z) - y - 1)
                    self.assertIn(xyz, tiles if xyz in tiles else extra)
                    expected = gzip.decompress(tiles.pop(xyz, b"")) + gzip.decompress(extra.pop(xyz, b""))
                    self.assertEqual(gzip.decompress(blob), expected)
                    self.assertTrue(pb.tile.FromString(expected).IsInitialized())
            self.assertFalse(tiles or extra)


if __name__ == "__main__":
    unittest.main()
