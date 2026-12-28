#!/usr/bin/env python3
"""Offline tests for MAPS-18 Overture selection. Run using Python 3.11+ and PyArrow."""
import hashlib
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import pyarrow as pa
import pyarrow.parquet as pq

import maps18_overture as ov

BOX = ov.REGIONS["uz-tashkent"]
SOURCE = {"license": ov.CDLA, "dataset": "test"}
OTHER = {"license": "Apache-2.0", "dataset": "other"}


def feature(fid, x=69.25, y=41.25, sources=None):
    return {
        "id": fid, "geometry": struct.pack("<BIdd", 1, 1, x, y),
        "sources": sources if sources is not None else [SOURCE],
        "bbox": {"xmin": x, "ymin": y, "xmax": x, "ymax": y},
    }


def sample():
    # Intentionally non-positional bbox fields to exercise both Overture field orders.
    items = [
        feature("z", x=BOX[0]), feature("a"), feature("outside", x=70),
        feature("mixed", sources=[SOURCE, OTHER]), feature("unknown", sources=[]),
        feature("missing_license", sources=[{"dataset": "other"}]),
    ]
    schema = {"version": "1.1.0", "primary_column": "geometry",
              "columns": {"geometry": {"encoding": "WKB", "geometry_types": ["Point"]}}}
    return pa.Table.from_pylist(items).replace_schema_metadata({b"geo": json.dumps(schema).encode()})


class OvertureTests(unittest.TestCase):
    def test_source_allowlist_and_boundaries(self):
        selected = ov.select_places(sample(), BOX)
        self.assertEqual(selected["id"].to_pylist(), ["z", "a"])
        for sources in (None, [], [None], [{}], [SOURCE, None], [OTHER],
                        [{"license": ov.CDLA, "dataset": "  "}]):
            self.assertFalse(ov.eligible(sources))

    def test_point_must_be_inside_even_if_bbox_hits(self):
        t = sample()
        points = t["geometry"].to_pylist()
        points[1] = feature("bad", x=75)["geometry"]
        t = t.set_column(t.schema.get_field_index("geometry"), "geometry", pa.array(points))
        self.assertEqual(ov.select_places(t, BOX)["id"].to_pylist(), ["z"])

    def test_bad_point_rejected(self):
        for data in (b"", None, struct.pack("<BIdd", 1, 2, 69.25, 41.25),
                     struct.pack("<BIdd", 1, 1, float("nan"), 41.25)):
            with self.assertRaises(ValueError):
                ov.in_box(data, BOX)
        self.assertTrue(ov.in_box(struct.pack(">BIdd", 0, 1, 69.25, 41.25), BOX))

    def test_catalog_pin(self):
        with self.assertRaisesRegex(ValueError, "index changed"):
            ov.check_catalog(b"unexpected catalog")

    def test_partition_url_must_be_pinned(self):
        row = {"collection": "place", "bbox": feature("x")["bbox"],
               "assets": {"azure": {"href": "https://example.com/part-1.parquet",
                                    "file:size": 5 * ov.MIB}}}
        with self.assertRaisesRegex(ValueError, "unexpected Overture asset"):
            list(ov.partitions([row], "place", BOX))

    def test_reject_empty_or_duplicate_places(self):
        table = ov.select_places(sample(), BOX)
        for tables in ([], [table, table]):
            with self.assertRaises(ValueError):
                ov.write_places(Path("."), "uz-tashkent", tables, [])

    def test_geoparquet_contract(self):
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp)
            result = ov.write_places(dest, "uz-tashkent", [ov.select_places(sample(), BOX)], [])
            data = dest / result["file"]
            table = pq.read_table(data)
            self.assertEqual(table["id"].to_pylist(), ["a", "z"])
            self.assertEqual(table["theme"].to_pylist(), ["places"] * 2)
            self.assertEqual(table["type"].to_pylist(), ["place"] * 2)
            self.assertEqual(result["sha256"], hashlib.sha256(data.read_bytes()).hexdigest())
            self.assertEqual(result["bytes"], data.stat().st_size)
            self.assertEqual(json.loads((dest / "spec.json").read_text()), [result])
            self.assertEqual(json.loads(table.schema.metadata[b"geo"])["columns"]["geometry"]["bbox"],
                             [BOX[0], 41.25, 69.25, 41.25])

    def test_rowgroup_pruning(self):
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp) / "rows.parquet"
            pq.write_table(sample(), dest, row_group_size=1)
            with pq.ParquetFile(dest) as pf:
                self.assertEqual([g for g, _, _ in ov.subgroups(pf, BOX)], [0, 1, 3, 4, 5])
                self.assertFalse(list(ov.subgroups(pf, ov.REGIONS["sa-riyadh-ruh"])))

    def test_connection_failure_is_not_absent_address_coverage(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            with patch.object(ov, "groups", side_effect=TimeoutError):
                with self.assertRaises(TimeoutError):
                    ov.inventory(path, "uz-tashkent", [])
            self.assertFalse((path / "coverage.json").exists())

    def test_modified_object_rejected(self):
        # A signed catalog would still not allow splicing two remote ETags.
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "fixture.parquet"
            pq.write_table(sample(), source)
            raw = source.read_bytes()
            changed = (b"\x00" * (4 * ov.MIB - len(raw)) + raw, "1")
            meta = {"assets": {"azure": {"file:size": 5 * ov.MIB, "href": "unused"}},
                    "num_rows": 6, "num_row_groups": 1}
            with patch.object(ov, "fetch", side_effect=[changed, (b"", "2")]):
                with self.assertRaisesRegex(ValueError, "asset changed"):
                    ov.stage_partition(meta, Path(tmp) / "staged", BOX)


if __name__ == "__main__":
    unittest.main()
