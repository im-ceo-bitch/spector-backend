#!/usr/bin/env python3
"""Offline release check. No probe database, no authorized outcome corpus."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cities", required=True, type=Path)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--as-of-ms", required=True, type=int)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    rows = []
    for region in ("uz-tashkent", "sa-riyadh-ruh"):
        directory = args.cities / region
        city = json.loads((directory / "city.json").read_bytes())
        graph = directory / "objects" / "graph.zst"
        with graph.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if city["pin"]["region_id"] != region or digest != city["objects"]["graph"]["sha256"]:
            raise ValueError("city/graph mismatch")
        row = json.loads(subprocess.check_output([
            args.binary, graph, region, city["pin"]["graph_sha256"], str(args.as_of_ms)
        ], timeout=240))
        if row["graph_sha256"] != city["pin"]["graph_sha256"] or row["region"] != region:
            raise ValueError("check output belongs to a different graph")
        rows.append(row)
    with args.out.open("x", encoding="utf-8") as output:
        json.dump({"scope": "operator_preview_without_inputs", "regions": rows}, output, indent=2)
        output.write("\n")
