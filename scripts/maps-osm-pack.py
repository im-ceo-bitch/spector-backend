#!/usr/bin/env python3
"""Offline PBF encoder for Rust-selected *original* OSM IDs (pyosmium).
Keep original objects, tags, versions and IDs; no custom binary codec.
"""
import argparse
import importlib.metadata
import json
import os
from pathlib import Path
import sys


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("source", type=Path)
    p.add_argument("ids", type=Path)
    p.add_argument("output", type=Path)
    p.add_argument("--max-ids", type=int, required=True)
    p.add_argument("--timestamp", required=True)
    a = p.parse_args()
    if not 1 <= a.max_ids <= 10_000_000:
        raise ValueError("invalid ID limit")
    import osmium
    version = importlib.metadata.version("osmium")
    if version != "4.4.0":
        raise ValueError("expected validated pyosmium 4.4.0 for offline packaging")
    ids = {k: set() for k in ("n", "w", "r")}
    with a.ids.open() as f:
        for line in f:
            line = line.strip()
            if not line or line[0] not in ids:
                raise ValueError("bad ID row")
            value = int(line[1:])
            group = ids[line[0]]
            if value <= 0 or value in group:
                raise ValueError("invalid or duplicate ID")
            group.add(value)
            if len(group) > a.max_ids:
                raise ValueError("ID set exceeds bound")
    header = osmium.io.Header()
    header.set("generator", "Spector Maps/1.0 pyosmium offline packer")
    header.set("osmosis_replication_timestamp", a.timestamp)
    fp = osmium.FileProcessor(a.source)
    for k, kind in [("n", osmium.osm.NODE), ("w", osmium.osm.WAY), ("r", osmium.osm.RELATION)]:
        fp = fp.with_filter(osmium.filter.IdFilter(ids[k]).enable_for(kind))
    expected = {k: len(v) for k, v in ids.items()}
    counts = dict.fromkeys(ids, 0)
    del ids
    with osmium.SimpleWriter(a.output, header=header) as writer:
        for obj in fp:
            counts[obj.type_str()] += 1
            writer.add(obj)
    if counts != expected:
        raise ValueError(f"requested objects missing from source: {counts} != {expected}")
    with a.output.open("rb") as f:
        os.fsync(f.fileno())
    print(json.dumps({"encoder": f"pyosmium {version}", "written": counts}))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, ImportError) as e:
        sys.exit(f"OSM pack: {e}")
