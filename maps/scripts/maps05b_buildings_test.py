#!/usr/bin/env python3
"""Synthetic offline tests for supplementary building selection and PMTiles."""

import gzip
import tempfile
import unittest
from collections import Counter
from pathlib import Path

import mapbox_vector_tile as mvt
import maps05b_buildings as b
import numpy as np
import pyarrow as pa
import shapely as g


class BuildingsTest(unittest.TestCase):
    def test_only_odbl_single_ml_source(self):
        ml = {"dataset": b.ML, "license": "ODbL-1.0", "property": ""}
        osm = dict(ml, dataset="OpenStreetMap")
        records = [
            [ml],
            [osm],
            [ml, osm],
            [dict(ml, license=None)],
            [],
            [dict(ml, property="name")],
            [dict(ml, license="unknown")],
        ]
        self.assertEqual(b.eligible(pa.RecordBatch.from_pydict({"sources": records})).tolist(), [0])

    def test_conservative_footprint_filter(self):
        osm = g.box(46.7, 24.7, 46.70013, 24.70013)
        tree = g.STRtree(b.project(np.array([osm])))
        geoms = np.array(
            [
                osm,
                g.box(46.700132, 24.7, 46.70021, 24.7001),
                g.box(46.8, 24.7, 46.8001, 24.7001),
                g.box(47, 24.7, 47.0001, 24.7001),
                g.box(46.9, 24.6, 46.900001, 24.600001),
                g.difference(
                    g.box(46.65, 24.65, 46.651, 24.651), g.box(46.6501, 24.6501, 46.6502, 24.6502)
                ),
            ]
        )
        c = Counter()
        passed, polygons = b.screen(geoms, [46, 24, 47, 25], tree, c)
        self.assertEqual(passed.tolist(), [2])
        self.assertEqual(c["conflict_with_osm"], 2)
        self.assertTrue(g.is_ccw(g.get_exterior_ring(polygons))[0])
        self.assertTrue(g.is_valid(polygons)[0])
        self.assertEqual(sum(c.values()), 5)

    def test_ambiguous_duplicates_rejected_both_ways(self):
        p = np.array([g.box(1, 1, 5, 5), g.box(2, 2, 6, 6), g.box(9, 9, 12, 12)])
        self.assertEqual(b.isolation(p).tolist(), [False, False, True])

    def test_cross_tile_identity_and_geometry(self):
        ids = np.array(["a", "b"])
        geoms = np.array([g.box(4075, 5010, 4121, 5141), g.box(4530, 5130, 4670, 5280)])
        heights = np.array([np.nan, 8.0])
        pos = b.tile_index(geoms)
        self.assertEqual(set(pos), {(0, 1), (1, 1)})
        for (x, y), idx in pos.items():
            enc = b.encode(ids[idx], geoms[idx], heights[idx], x, y)
            decoded = mvt.decode(gzip.decompress(enc), default_options={"y_coord_down": True})
            fs = decoded["supplement"]["features"]
            self.assertEqual(fs[0]["properties"], {"source_id": "a"})
            ring = np.array(fs[0]["geometry"]["coordinates"][0]) + [x * 4096, y * 4096]
            self.assertTrue(g.equals(g.Polygon(ring), geoms[0]))
            if x == 1:
                self.assertEqual(fs[1]["properties"], {"source_id": "b", "height_m": 8.0})

    def test_pmtiles_readback_rejects_wrong_ids(self):
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "footprints.pmtiles"
            ids = np.array(["a"])
            source = {"bounds": [-180, -85, 180, 85]}
            count = b.publish(
                out,
                source,
                ids,
                np.array([g.box(1070, 7590, 1120, 7660)]),
                np.array([np.nan]),
                Counter(),
            )
            self.assertEqual(count, b.verify(out, ids))
            with self.assertRaises(ValueError):
                b.verify(out, ["other"])

    def test_pinned_input_failure(self):
        with tempfile.TemporaryDirectory() as d, self.assertRaises(FileNotFoundError):
            b.sources("uz-tashkent", Path(d), Path(d), Path(d))


if __name__ == "__main__":
    unittest.main()
