#!/usr/bin/env python3
"""Rebuild the MAPS-18 OSM source extracts, sequentially, outside the live catalog.

Python 3.11+, osmium-tool (tested with 1.18.0), Shapely 2.x for sa-national.
python3 maps/scripts/maps18_osm.py --output-dir /data/maps18/osm
Use --source-dir for local pinned gcc-states.osm.pbf and uzbekistan.osm.pbf.
The national extract follows OSM's SA administrative multipolygon. Complete
features may cross it. Neither the extent nor a city halo is a service polygon.
OSM data © OpenStreetMap contributors, ODbL 1.0. https://osm.org/copyright
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

DAY = "2026-12-27"
TIMESTAMP = "2026-12-27T21:21:36Z"
SOURCES = {
    "uzbekistan": (126774453, "99b8e4962605b3f6ca8eced9a2e05a628c6543b3dd39984b80834cbd99e8bbdb"),
    "gcc-states": (259031183, "f28738885ce1fdeacbd4ae6e0a8a660cff4359389d2aee35927400ac36d1354f"),
}
CITIES = {
    "uz-tashkent": [69.05, 41.16, 69.47, 41.44],
    "sa-riyadh-ruh": [46.45, 24.45, 47.05, 25.05],
}
COUNTRY = "sa-national"
AREAS = {**CITIES, COUNTRY: None}
SA_RELATION = 307584
HALO = 0.025
# Re-audit these issues when the source changes. Unknown omissions fail closed.
UPSTREAM_GAPS = {"uz-tashkent": ["w141129835 in r1910004"]}
# Reference bytes from osmium 1.18.0. Other encoders can produce different
# bytes, so always pin the actual output when building the next manifest.
REFERENCE = {
    "uz-tashkent": "ee9d9c3f2ff20d2eeba9e13af18578542103a15594b4215c88a2e49934b95e64",
    "sa-riyadh-ruh": "a6da77ec90ae645bf52b0c7a49029d62f4a657a2ab763367823c741dfb03fe46",
    "sa-national": "5d6656813a3541ccf511e1d01737b35ca717dfdfe20553c792d1dd4cc5ae744c",
}


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def source_url(name):
    require(name in SOURCES, "unknown Geofabrik snapshot")
    return f"https://download.geofabrik.de/asia/{name}/{name}-261227.osm.pbf"


def verify(path, size, digest):
    require(path.is_file() and path.stat().st_size == size, f"wrong source size: {path}")
    require(sha(path) == digest, f"source SHA-256 mismatch: {path}")


def acquire(name, source_dir, cache):
    size, digest = SOURCES[name]
    path = (source_dir if source_dir else cache) / f"{name}.osm.pbf"
    if not source_dir and not path.exists():
        with urllib.request.urlopen(source_url(name), timeout=120) as stream, path.open("xb") as out:
            require(stream.geturl() == source_url(name), "unexpected snapshot redirect")
            while block := stream.read(1024 * 1024):
                require(out.tell() + len(block) <= size, "oversized snapshot")
                out.write(block)
    verify(path, size, digest)
    return path


def run(*cmd, allowed=(0,)):
    result = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8",
                            env={**os.environ, "OSMIUM_POOL_THREADS": "2", "LC_ALL": "C"})
    if result.returncode not in allowed:
        raise RuntimeError(f"osmium {cmd[1]} failed ({result.returncode}): {result.stderr[-1500:]}")
    return result


def expanded(region):
    bounds = CITIES[region]
    return [round(x + (HALO if i >= 2 else -HALO), 6) for i, x in enumerate(bounds)]


def country_feature(features):
    from shapely.geometry import Point, shape

    keys = ("ISO3166-1", "admin_level", "@id", "@type", "@version", "boundary")
    matches = [f for f in features if f["properties"].get("@id") == SA_RELATION
               and f["properties"].get("@type") == "relation"]
    require(len(matches) == 1, "missing or duplicate Saudi boundary")
    feature = matches[0]
    props = feature["properties"]
    require(props.get("ISO3166-1") == "SA" and props.get("admin_level") == "2"
            and props.get("boundary") == "administrative" and props.get("@version") == 174,
            "wrong country, boundary type, or relation version")
    boundary = shape(feature["geometry"])
    require(boundary.geom_type in ("Polygon", "MultiPolygon")
            and boundary.is_valid and not boundary.is_empty, "invalid country polygon")
    # Sanity checks on this specific snapshot, including a Farasan island.
    require(all(boundary.contains(Point(*p)) for p in
                ((46.7, 24.7), (39.19, 21.54), (42.12, 16.7), (50.1, 26.43))),
            "incomplete national geometry")
    require(not any(boundary.covers(Point(*p)) for p in
                    ((47.98, 29.37), (50.58, 26.23), (51.53, 25.29), (54.37, 24.46))),
            "national geometry includes a neighbouring capital")
    return {**feature, "properties": {k: props[k] for k in keys}}, list(boundary.bounds)


def make_boundary(tool, source, tmp):
    raw = tmp / "boundary.osm.pbf"
    run(tool, "getid", "-r", source, f"r{SA_RELATION}", "-o", raw)
    seq = run(tool, "export", "-f", "geojsonseq", "--geometry-types", "polygon",
              "-a", "type,id,version", "-u", "type_id", raw).stdout
    feature, bounds = country_feature(json.loads(row) for row in seq.split("\x1e") if row.strip())
    path = tmp / f"{COUNTRY}.geojson"
    path.write_text(json.dumps({"type": "FeatureCollection", "features": [feature]},
                               separators=(",", ":")), encoding="utf-8")
    return path, bounds, feature["properties"]


def verify_turns(tool, path, source, region, tmp):
    # Ordinary boundary relations may be partial. Require all nodes of ways
    # and inspect the full reference closure of turn restrictions separately.
    run(tool, "check-refs", path)
    subset = tmp / "turns.osm.pbf"
    run(tool, "tags-filter", "-R", path, "r/type=restriction*", "-o", subset)
    turns = int(run(tool, "fileinfo", "-e", "-g", "data.count.relations", subset).stdout)
    require(turns > 0, "missing turn relations")

    def missing(input_path, flag, ref, filename):
        part = tmp / filename
        cmd = [tool, "getid", "-r", input_path]
        if flag:
            cmd.append(flag)
        status = run(*cmd, ref, "-o", part, allowed=(0, 1))
        check = run(tool, "check-refs", "-ri", part, allowed=(0, 1))
        issues = sorted(check.stdout.strip().splitlines())
        require(all(re.fullmatch(r"[nwr][0-9]+ in r[0-9]+", line) for line in issues)
                and bool(check.returncode) == bool(issues)
                and (not status.returncode or issues), "unexpected turn reference failure")
        return issues, part

    issues, _ = missing(path, "-I", subset, "turn-closure.osm.pbf")
    require(issues == UPSTREAM_GAPS.get(region, []), f"review changed turn reference gaps: {issues[:20]}")
    result = {"turn_relations": turns, "missing_way_nodes": 0, "unresolved_turn_members": issues}
    if issues:
        upstream, part = missing(source, None, "r1910004", "upstream-turn.osm.pbf")
        require(upstream == issues, "turn member lost during extraction")
        bbox = json.loads(run(tool, "fileinfo", "-ej", part).stdout)["data"]["bbox"]
        require(bbox[1] > CITIES[region][3], "unresolved restriction affects service area")
        result.update({"incomplete_turn_source": "upstream_geofabrik_snapshot",
                       "unresolved_turn_visible_bounds": bbox})
    return result


def build(tool, source, region, tmp, existing=None):
    name = "uzbekistan" if region == "uz-tashkent" else "gcc-states"
    verify(source, *SOURCES[name])
    opts = json.loads(run(tool, "fileinfo", "-j", source).stdout)["header"]["option"]
    require(opts.get("osmosis_replication_timestamp") == TIMESTAMP, "wrong snapshot date")
    extra = {}
    if region == COUNTRY:
        polygon, bbox, props = make_boundary(tool, source, tmp)
        clip = ["-p", polygon]
        footprint = bbox
        extra = {"polygon_sha256": sha(polygon), "boundary": props}
    else:
        bbox = CITIES[region]
        footprint = expanded(region)
        clip = ["-b", ",".join(map(str, footprint))]
    filename = f"{region}.osm.pbf"
    path = tmp / filename
    if existing is None:
        run(tool, "extract", "-s", "smart", "-S", "types=restriction,multipolygon",
            *clip, "-o", path, "-f", "pbf,add_metadata=version", source)
    else:
        # Only the known reference bytes are eligible for this shortcut.
        path = existing / filename
        require(sha(path) == REFERENCE[region], "unrecognised prebuilt PBF")
    info = json.loads(run(tool, "fileinfo", "-ej", path).stdout)
    data = info["data"]
    require(data["objects_ordered"] and not data["multiple_versions"]
            and data["metadata"]["all_objects"]["version"], "invalid snapshot ordering or versions")
    counts = {k: data["count"][k] for k in ("nodes", "ways", "relations")}
    require(min(counts.values()) > 0, "empty data layer")
    qa = verify_turns(tool, path, source, region, tmp)
    digest = sha(path)
    return dict(region=region, bbox=bbox, extraction_bbox=footprint,
                node_bounds=data["bbox"], source_url=source_url(name),
                source_sha256=SOURCES[name][1], source_bytes=SOURCES[name][0],
                source_date=DAY, source_timestamp=TIMESTAMP, output_sha256=digest,
                output_bytes=path.stat().st_size, reference_match=digest == REFERENCE[region],
                osm_generator=info["header"]["option"]["generator"],
                attribution="© OpenStreetMap contributors", license="ODbL-1.0",
                selection="smart:restriction,multipolygon",
                **counts, **qa, **extra)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--source-dir", type=Path)
    parser.add_argument("--region", choices=list(AREAS))
    parser.add_argument("--osmium", default="osmium")
    parser.add_argument("--verify-existing", action="store_true",
                        help="Check reference PBFs in the output folder against pinned sources and QA")
    args = parser.parse_args()
    out = args.output_dir
    if not args.verify_existing:
        out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as cache:
        for region in ([args.region] if args.region else AREAS):
            names = [f"{region}.osm.pbf"]
            if region == COUNTRY:
                names.append(f"{region}.geojson")
            names.append(f"{region}.json")
            if not args.verify_existing:
                require(not any(os.path.lexists(out / f) for f in names),
                        f"choose a fresh output path for {region}")
            source = acquire("uzbekistan" if region == "uz-tashkent" else "gcc-states",
                             args.source_dir, Path(cache))
            with tempfile.TemporaryDirectory(dir=out) as work:
                stage = Path(work)
                report = build(args.osmium, source, region, stage, out if args.verify_existing else None)
                if args.verify_existing:
                    if region == COUNTRY:
                        require(sha(out / names[1]) == report["polygon_sha256"], "boundary mismatch")
                    require(json.loads((out / names[-1]).read_text(encoding="utf-8")) == report,
                            f"metadata mismatch in {region}")
                else:
                    (stage / names[-1]).write_text(
                        json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")
                    # Publish the JSON completion marker last. Never overwrite another run.
                    for filename in names:
                        os.link(stage / filename, out / filename)
                print(json.dumps(report, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, ImportError) as exc:
        raise SystemExit(f"MAPS-18 OSM: {exc}") from exc
