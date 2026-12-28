#!/usr/bin/env python3
"""Offline identity, access, privacy and provenance regressions."""
import json
import os
from pathlib import Path
import tempfile
import unittest

import maps05b_cards as cards

BOUNDS = [20, 10, 30, 20]


def entry(n, kind, x=24, y=14):
    return dict(osm_id=n, coordinate=dict(lon=x, lat=y), kind=kind)


class CardTests(unittest.TestCase):
    def test_contact_policy(self):
        self.assertEqual(cards.phone("+123 (456) 78-90"), "+1234567890")
        for value in [None, "+7", "+1foo", "+1 999 1111 ext 5", "1234567890123456", "0"*8]:
            self.assertIsNone(cards.phone(value))
        self.assertEqual(cards.website("https://site.org/clinic?a=test#text"), "https://site.org/clinic")
        for value in ["file:///tmp", "javascript:foo()", "https://host", "http://127.0.0.1/",
                      "https://x:y@a.org/", "https://a.org\n", "https://a.org/\\xx", "https://<test>.org",
                      "http://host.local/", "https://host.test", "//a.org"]:
            self.assertIsNone(cards.website(value))

    def test_text_policy_and_scripts(self):
        for value in ["name\u202Eevil", "http://a.b", "Тел. 998-88-88", "x@y.local",
                      "Тел: 123", "اتصل بنا", "<script>", "Free delivery", "لا ١٢٣٤٥٦٧", "A"*121]:
            self.assertIsNone(cards.text(value))
        self.assertEqual(cards.text("  Ўзбекистон    кўчаси  "), "Ўзбекистон кўчаси")
        self.assertEqual(cards.text("الرياض ١٤"), "الرياض ١٤")
        self.assertEqual(cards.text("Hotel 24/7", label=True), "Hotel 24/7")
        self.assertIsNone(cards.text("123", label=True))

    def test_no_contact_from_stands_or_unmapped_sources(self):
        p = dict(category="taxi_stand")
        cards.enrich(p, ["+124588884"], ["https://cab.org"], "24/7")
        self.assertEqual(p, {"category": "taxi_stand"})
        p = dict(category="hospital")
        cards.enrich(p, [None, "+1 (234) 567-890"], [None, "https://health.org"], "24/7", "Clinic Square")
        self.assertEqual(p, dict(category="hospital", phone="+1234567890", website="https://health.org",
                                 hours="24/7", address_text="Clinic Square"))

    def test_exact_number_and_id(self):
        points = {"way:1": [21, 12, "4"], "relation:1": [21, 12, "৪"], "node:1": [21, 12, "٤"]}
        tags = {"way:1": {"addr:street":"Green", "addr:housenumber":"4"},
                "relation:1": {"addr:street":"Other", "addr:housenumber":"৪", "access":"private"},
                "node:1": {"addr:housenumber":"٤"}}
        streets, rows = cards.addresses(points, tags, BOUNDS)
        self.assertEqual(streets, ["Green"])
        self.assertEqual(rows, {"way:1":[21, 12, 0, "4"], "node:1":[21, 12, None, "٤"]})
        tags["way:1"]["addr:housenumber"] = "5"
        with self.assertRaisesRegex(ValueError, "wrong house number"):
            cards.addresses(points, tags, BOUNDS)

    def test_skips_closed_or_outside(self):
        for k, v in [("access","no"),("foot","private"),("building","construction"),
                     ("abandoned","yes"),("disused","yes"),("access","military"),
                     ("construction","yes"),("addr:interpolation","even")]:
            self.assertEqual(cards.addresses({"node:1":[24, 15, "2"]}, {"node:1":{
                "addr:housenumber":"2", k:v}}, BOUNDS), ([], {}))
        self.assertEqual(cards.addresses({"node:1":[31, 15, "2"]}, {"node:1":{
            "addr:housenumber":"2"}}, BOUNDS), ([], {}))

    def test_link_requires_site_membership(self):
        points = [entry(1, "main_entrance"), entry(2, "entrance"), entry(3, "taxi_stand"),
                  entry(4, "entrance"), entry(5, "main_entrance"), entry(6,"entrance"),
                  entry(7, "entrance", x=32), entry(8,"taxi_stand")]
        tags = {f"node:{x}":{"entrance":"yes"} for x in range(1,9)}
        tags.update({"way:1":{}, "way:2":{"access":"private"}})
        tags["node:4"]["barrier"]="gate"
        tags["node:5"]["foot"]="no"
        tags["node:8"]["access"]="private"
        access = dict(entries=points, blocked=[dict(osm_id=6)],
                      sites=[dict(place_id="way:1", entrances=[1,3,4,5,6,7]),
                             dict(place_id="way:2", entrances=[1])])
        linked, stands = cards.entry_points(access, tags, BOUNDS)
        self.assertEqual(linked, {"way:1":[["node:1",24,14,"main_entrance"]]})
        self.assertEqual(stands, {"node:3":dict(category="taxi_stand",name=None,lon=24,lat=14)})

    def test_public_names_only(self):
        q = dict(name="http://a.b", name_en="Example", name_ar="فندق",
                 aliases=["private note"], names_by_locale={"ru":"Гостиница"},
                 coordinate=dict(lon=23, lat=14), email="not-in-card")
        self.assertEqual(cards.poi(q, BOUNDS, "hotel"), dict(name="فندق", lon=23, lat=14,
            category="hotel", aliases=["Example","Гостиница"]))
        q["coordinate"]["lat"] = 28
        with self.assertRaisesRegex(ValueError,"outside city"):
            cards.poi(q, BOUNDS, "hotel")

    def test_damaged_card_or_stale_binding(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            digest = "a"*64
            obj = {k: {"sha256": digest} for k in ("access","overlay","tiles","gazetteer")}
            manifest = dict(pin=dict(region_id="city",graph_sha256=digest), objects=obj)
            scope = dict(schema=1, region="city", graph_sha256=digest, archive_sha256=digest)
            cards.write(folder/"city.json", manifest)
            cards.write(folder/"cards.json", scope)
            audit = dict(scope, sha256=cards.sha(folder/"cards.json"),
                         object_hashes={k: digest for k in obj})
            cards.write(folder/"cards-audit.json", audit)
            self.assertEqual(cards.load_cards(folder,folder),scope)
            cards.write(folder/"cards.json", dict(scope,region="other"))
            with self.assertRaisesRegex(ValueError, "unexpected bytes"):
                cards.load_cards(folder,folder)
            audit["sha256"] = cards.sha(folder/"cards.json")
            cards.write(folder/"cards-audit.json", audit)
            with self.assertRaisesRegex(ValueError, "card scope"):
                cards.load_cards(folder,folder)
            manifest["objects"]["access"]["sha256"] = "b"*64
            cards.write(folder/"city.json", manifest)
            with self.assertRaisesRegex(ValueError, "stale card"):
                cards.load_cards(folder,folder)

    @unittest.skipUnless(os.getenv("MAPS05B_CITIES") and os.getenv("MAPS05B_CARDS"),
                         "set MAPS05B_CITIES and MAPS05B_CARDS for full integration")
    def test_real_card_readback(self):
        root = Path(os.environ["MAPS05B_CITIES"])
        results = Path(os.environ["MAPS05B_CARDS"])
        for region in cards.CITIES:
            city = root / region
            data = cards.load_cards(city, results / region)
            bounds = cards.profile(region)["bounds"]
            stats = cards.load(results / region / "cards-audit.json")["counts"]
            overlay = cards.load(city / "objects/overlay.json")
            allowed = {row["place"]["id"].removeprefix("overture:") for row in overlay["entries"]}
            self.assertGreater(stats["street_number"],0)
            self.assertEqual(len(data["addresses"]),stats["addresses"])
            self.assertEqual(len(data["places"]),stats["places"])
            self.assertEqual(len(data["entrances"]),stats["linked_sites"])
            for key, (x,y,index,number) in data["addresses"].items():
                self.assertRegex(key, cards.OSM_ID)
                self.assertTrue(cards.inside(x,y,bounds))
                self.assertTrue(number)
                if index is not None:
                    self.assertTrue(data["streets"][index])
            for key, p in data["places"].items():
                self.assertTrue(cards.inside(p["lon"],p["lat"],bounds))
                if "provider" in p:
                    self.assertIn(key,allowed)
                else:
                    self.assertRegex(key,cards.OSM_ID)
                self.assertFalse(set(p) - {"lon","lat","name","category","phone","website","hours",
                                           "aliases","address_text","provider"})
            sites = {v["place_id"]: set(v["entrances"]) for v in
                     cards.load(city/"objects/access.json")["sites"]}
            for key, entries in data["entrances"].items():
                for k,x,y,kind in entries:
                    self.assertIn(int(k.removeprefix("node:")),sites[key])
                    self.assertTrue(cards.inside(x,y,bounds))
                    self.assertIn(kind,("entrance","main_entrance"))


if __name__ == "__main__":
    unittest.main()
