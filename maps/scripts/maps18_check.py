#!/usr/bin/env python3
"""Offline QA. A successful run verifies provenance and records misses. No activation."""
import argparse
from pathlib import Path
import subprocess
import sys
import tempfile
import uuid

from maps18_city import HERE, ROOT, load, profile, require, sha, spec, write
from maps18_qa import CASES


def inspect(folder, topology, http, repeat=None):
    doc = load(folder / "city.json")
    region = doc["pin"]["region_id"]
    cfg = profile(region)
    # Validate the actual files before trusting any receipts.
    spec(folder, str(uuid.uuid4()), 1, 2)
    pin = doc["pin"]
    reports = folder / "reports"
    source = load(folder / "inputs/manifest.json")
    require(source["region"] == region and source["release"] == pin["map_release"]
            and [r["sha256"] for r in source["inputs"]] ==
            [cfg["osm"]["output_sha256"], cfg["overture"]["poi_sha256"]],
            "source selection mismatch")
    for r in source["inputs"]:
        path = folder / "inputs" / r["file"]
        require(path.parent == folder / "inputs" and not path.is_symlink()
                and sha(path) == r["sha256"], "input mismatch")
    graph = load(reports / "graph.json")
    audit = load(reports / "audit.json")
    require(graph["sha256"] == pin["graph_sha256"] == topology["graph_sha256"]
            and topology["integrity_gate"] == "passed"
            and topology["compressed_file_sha256"] == doc["objects"]["graph"]["sha256"]
            and topology["source_pbf_sha256"] == cfg["osm"]["output_sha256"]
            and topology["verified_directed_edges"] == graph["stats"]["directed_edges"]
            and topology["verified_nodes"] == graph["stats"]["nodes"]
            and audit["normalized_records_sha256"] == cfg["normalized_records_sha256"]
            and audit["manifest_sha256"] == doc["source_manifest_sha256"]
            and audit["missing_way_nodes"] == graph["stats"]["unresolved_restrictions"] == 0,
            "graph integrity mismatch")
    glyphs = load(reports / "glyph-coverage.json")
    decoded = load(reports / "decoded.json")
    require(glyphs["coverage_pass"] and glyphs["archive_sha256"] == doc["objects"]["tiles"]["sha256"]
            and glyphs["assets_sha256"] == doc["objects"]["assets"]["sha256"]
            and set(cfg["policy"]["locales"]) == set(glyphs["locales"]), "wrong rendering inputs")
    assets = folder / "objects/assets"
    for rel, digest in load(assets / "assets.json")["files"].items():
        path = assets / rel
        require(path.resolve().is_relative_to(assets.resolve()) and not path.is_symlink()
                and sha(path) == digest, "asset content mismatch")
    require(http["pin"] == pin and len(http["searches"]) == 50 and len(http["routes"]) == 50
            and len(http["airport"]) == 8 and not http["navigation_verified"]
            and http["corpora"] == {key:sha(CASES / key) for key in
                                   ("airport-approaches.json", "search-cases.json", "route-anchors.json")},
            "incomplete or stale QA")
    if repeat is not None:
        spec(repeat, str(uuid.uuid4()), 1, 2)
        require(load(repeat / "city.json") == doc, "city build is not reproducible")
        for path in (folder / "objects").rglob("*"):
            if path.is_file():
                require(sha(path) == sha(repeat / path.relative_to(folder)), "different release bytes")
    return dict(pin=pin, engineering_only=True, navigation_verified=False, on_device_tested=False,
                repeat_verified=repeat is not None, warnings=doc["warnings"],
                directed_edges=topology["verified_directed_edges"], nodes=topology["verified_nodes"],
                layers_z16=decoded["distinct_source_ids_at_max_zoom"], tiles=decoded["tiles"],
                http=http["summary"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--repeat", type=Path, help="optional independent second build")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/spector-backend")
    args = parser.parse_args()
    folder = args.folder.resolve(strict=True)
    region = load(folder / "city.json")["pin"]["region_id"]
    profile(region)
    dest = args.output.absolute()
    require(not dest.exists() and not dest.is_symlink(), "use a new QA output")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        work = Path(tmp) / "reports"
        work.mkdir()
        data = subprocess.check_output([sys.executable, HERE / "maps-road-topology-verify.py",
                    folder / "objects/graph.zst", folder / "inputs" / (region+".osm.pbf"),
                    folder / "reports/graph.json", folder / "inputs/manifest.json"])
        (work / "topology.json").write_bytes(data)
        subprocess.run([sys.executable, HERE / "maps18_qa.py", folder, "--server", args.server,
                        "--output", work / "http.json"], check=True)
        result = inspect(folder, load(work / "topology.json"), load(work / "http.json"), args.repeat)
        write(work / "summary.json", result)
        work.rename(dest)


if __name__ == "__main__":
    main()
