"""Safety checks for optional offline resources."""
import json
import os
from pathlib import Path
import tempfile
import unittest

from maps04b_web_data import CENTERS, compact_bounds
from maps05b_package import attach, load_footprints, validated_access
from maps18_city import sha


class PackageTests(unittest.TestCase):
    def test_access_scope_and_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            cards = dict(region="local", graph_sha256="f"*64, entrances={"way:1":[["node:5"]]})
            (root / "cards.json").write_text(json.dumps(cards))
            meta = {"objects": {"access": {"sha256": "a"*64}}}
            (root / "city.json").write_text(json.dumps(meta))
            audit = dict(schema=1, region="local", cards_sha256=sha(root / "cards.json"),
                         graph_sha256="f"*64, access_sha256="a"*64, radius_m=250, limit=12,
                         pedestrian_access_verified=False, stopping_permission_verified=False,
                         entries={"way:1": {"node:5": True}})
            src = root / "access-audit.json"
            src.write_text(json.dumps(audit))
            self.assertEqual(validated_access(root, cards, root), audit["entries"])
            for k, v in (("region", "other"), ("cards_sha256", "f"*64),
                         ("stopping_permission_verified", True), ("entries", {"way:1": {"node:5": 1}}),
                         ("entries", {"way:1": {"node:4": True}}), ("limit", 1)):
                src.write_text(json.dumps(dict(audit, **{k: v})))
                with self.assertRaises(ValueError):
                    validated_access(root, cards, root)

    @unittest.skipUnless(os.getenv("MAPS05B_CITIES") and os.getenv("MAPS05B_CARDS"),
                         "set MAPS05B_CITIES and MAPS05B_CARDS for full integration")
    def test_compact_view_and_stale_buildings(self):
        cities = Path(os.environ["MAPS05B_CITIES"])
        places = Path(os.environ["MAPS05B_CARDS"])
        for key in ("uz-tashkent", "sa-riyadh-ruh"):
            manifest = json.loads((cities / key / "city.json").read_bytes())
            bounds = compact_bounds(CENTERS[key])
            item = dict(bounds=bounds, tilejson={"attribution": "OSM"},
                        archive_sha256=manifest["objects"]["tiles"]["sha256"])
            attach(item, key, cities, places, True)
            self.assertIn("Microsoft", item["tilejson"]["attribution"])
            self.assertTrue(item["supplement"] and item["cards"]["places"])
            self.assertEqual(item["cards"]["access"].keys(), item["cards"]["entrances"].keys())
            w, s, e, n = bounds
            for x, y, idx, _ in item["cards"]["addresses"].values():
                self.assertTrue(w <= x <= e and s <= y <= n)
                if idx is not None:
                    self.assertTrue(item["cards"]["streets"][idx])
            with self.assertRaisesRegex(ValueError, "wrong city"):
                load_footprints(places / key, key, dict(item, archive_sha256="0"*64), True)


if __name__ == "__main__":
    unittest.main()
