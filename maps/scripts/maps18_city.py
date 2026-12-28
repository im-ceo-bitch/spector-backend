#!/usr/bin/env python3
"""Build, inventory and check one offline MAPS-18 city. No activation or network calls."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import uuid

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
CITIES = ("uz-tashkent", "sa-riyadh-ruh")
ROLES = {"graph": "graph.zst", "gazetteer": "gazetteer.json", "access": "access.json",
         "overlay": "overlay.json", "tiles": "city.pmtiles", "assets": "assets/assets.json",
         "zones": "zones.json"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def load(path):
    return json.loads(path.read_bytes())


def write(path, data):
    path.write_text(json.dumps(data, ensure_ascii=False, sort_keys=True, indent=2,
                               allow_nan=False) + "\n", encoding="utf-8")


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def profile(city):
    require(city in CITIES, "unsupported city")
    return load(HERE.parent / "regions" / "maps18" / (city + ".json"))


def inputs(city, osm, overture, release):
    require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]{0,79}", release), "invalid release")
    cfg = profile(city)
    src = load(osm / (city + ".json"))
    p = cfg["policy"]
    require(src["region"] == city == p["region_id"] and src["bbox"] == cfg["bounds"]
            and all(src[k] == v for k, v in cfg["osm"].items()), "OSM source or region mismatch")
    w, s, e, n = src["node_bounds"]
    a, b, c, d = p["graph_bounds"]
    require(a <= w < e <= c and b <= s < n <= d, "completed ways exceed policy")
    require(0 < src["nodes"] <= 3_000_000 and 0 < src["ways"] <= 600_000,
            "partition city extract before compiling")
    osm_file = osm / (city + ".osm.pbf")
    raw = dict(dataset="osm-" + p["country_iso"].lower(), provider="open_street_map",
               format="osm_pbf", theme=None, upstream_release=src["source_date"],
               license="ODbL-1.0", attribution="© OpenStreetMap contributors · ODbL 1.0 · https://www.openstreetmap.org/copyright",
               source_url=src["source_url"], sha256=src["output_sha256"], bytes=src["output_bytes"],
               file=osm_file.name)
    poi_dir = overture / city
    (poi,) = load(poi_dir / "spec.json")
    extract = poi.pop("extraction")
    lock = cfg["overture"]
    require(poi["theme"] == "places" and poi["license"] == "CDLA-Permissive-2.0"
            and poi["dataset"] == "overture-places-cdla" and poi["file"] == "places-cdla.parquet"
            and poi["upstream_release"] == lock["release"] and poi["sha256"] == lock["poi_sha256"]
            and extract["stac_sha256"] == lock["stac_sha256"]
            and extract["profile_region"] == city and extract["bbox"] == cfg["bounds"]
            and extract["records"] == lock["records"] > 0,
            "unexpected Overture selection")
    poi.update(provider="overture", format="geo_parquet")
    paths = [osm_file, poi_dir / poi["file"]]
    for data, path in zip([raw, poi], paths):
        require(not path.is_symlink() and path.is_file() and path.stat().st_size == data["bytes"]
                and sha(path) == data["sha256"], f"invalid source {path.name}")
    return dict(schema_version=1, region=city, release=release, strict_references=False,
                inputs=[raw, poi]), paths


def prepare(city, osm, overture, release, out):
    manifest, paths = inputs(city, osm, overture, release)
    out.mkdir(parents=True, exist_ok=False)
    for path in paths:
        shutil.copyfile(path, out / path.name)
    write(out / "manifest.json", manifest)
    write(out / "policy.json", profile(city)["policy"])
    return manifest


def run(reports, name, *args):
    print(f"[{reports.parent.name}] {name}", file=sys.stderr, flush=True)
    result = subprocess.run(args, check=True, stdout=subprocess.PIPE)
    obj = json.loads(result.stdout)
    write(reports / (name + ".json"), obj)
    return obj


def compile_city(folder, catalog, bins):
    source = folder / "inputs"
    reports = folder / "reports"
    objects = folder / "objects"
    manifest = load(source / "manifest.json")
    city, release = manifest["region"], manifest["release"]
    data = [bins / "spector-map-data", "--root", catalog]
    common = ["--map-root", catalog, "--region", city, "--release", release,
              "--dataset", manifest["inputs"][0]["dataset"]]
    run(reports, "import", *data, "sync", source / "manifest.json")
    run(reports, "graph", bins / "spector-road-graph", "build", *common, "--output",
        objects / "graph.zst", "--region-policy", source / "policy.json")
    run(reports, "geo", bins / "spector-geocoding", "build", *common, "--output",
        objects / "gazetteer.json", "--graph", objects / "graph.zst")
    run(reports, "fusion", *data, "fuse", city, "--release", release, "--output",
        folder / "fusion.json", "--region-policy", source / "policy.json")


def finish(folder, catalog, bins):
    reports, objects = folder / "reports", folder / "objects"
    manifest = load(folder / "inputs/manifest.json")
    city, release = manifest["region"], manifest["release"]
    cfg = profile(city)
    bounds = list(map(str, cfg["bounds"]))
    common = ["--map-root", catalog, "--region", city, "--release", release,
              "--gazetteer", objects / "gazetteer.json"]
    fusion = ["--fusion", folder / "fusion.json", "--fusion-sha256",
              load(reports / "fusion.json")["artifact_sha256"]]
    graph = ["--graph", objects / "graph.zst"]
    geo = bins / "spector-geocoding"
    delivery = bins / "spector-maps-delivery"
    audit = run(reports, "audit", bins / "spector-map-data", "--root", catalog, "audit",
                city, "--release", release, "--bbox", ",".join(bounds))
    require(audit["missing_way_nodes"] == 0, "incomplete road geometry")
    require(audit["normalized_records_sha256"] == cfg["normalized_records_sha256"]
            and audit["datasets"][manifest["inputs"][0]["dataset"]]["missing_osm_restriction_members"]
            == len(cfg["osm"]["unresolved_turn_members"]), "unexpected source content or turn gaps")
    require(audit["datasets"][manifest["inputs"][1]["dataset"]]["records"]
            == cfg["overture"]["records"], "incomplete Overture input")
    subprocess.run([sys.executable, HERE / "maps-fusion-verify.py", folder / "fusion.json",
                    reports / "fusion.json", "--audit", reports / "audit.json"],
                   check=True, stdout=subprocess.DEVNULL)
    overlay = run(reports, "overlay", geo, "build-overlay", *common, *fusion, "--bounds", *bounds,
                  "--output", objects / "overlay.json")
    require(overlay["entries"] > 0, "empty Overture selection")
    run(reports, "access", geo, "build-access", *common, *graph, "--bounds", *bounds,
        "--output", objects / "access.json")
    tiles = run(reports, "tiles", delivery, "build", *common, *graph, *fusion,
                "--bounds", ",".join(bounds), "--output", objects / "city.pmtiles",
                "--min-zoom", str(cfg["min_zoom"]), "--max-zoom", str(cfg["max_zoom"]))
    decoded = run(reports, "decoded", delivery, "audit", "--display-labels",
                  "--archive", objects / "city.pmtiles", "--sha256", tiles["sha256"])
    require(decoded["tiles"] > 0 and all(decoded["distinct_source_ids_at_max_zoom"].get(k)
            for k in ("buildings", "roads", "places", "overture_places")), "missing essential layers")
    run(reports, "grid", sys.executable, HERE / "maps-zone-catalog.py", *graph,
        "--graph-sha256", load(reports / "graph.json")["sha256"],
        "--bounds", *bounds, "--step", str(cfg["zone_step"]), "--release", release,
        "--out", objects / "zones.json", "--report", reports / "zones.json")


def complete(folder, assets):
    objects, reports = folder / "objects", folder / "reports"
    subprocess.run([sys.executable, HERE / "maps-cartography-verify.py", "--assets-only",
                    "--strict-glyphs", "--assets", assets, "--audit", reports / "decoded.json",
                    "--output", reports], check=True, stdout=subprocess.DEVNULL)
    shutil.copytree(assets, objects / "assets")
    graph = load(reports / "graph.json")
    src = graph["source"]
    cfg = profile(src["region"])
    audit = load(reports / "audit.json")
    osm = audit["datasets"][src["dataset"]]
    require(audit["manifest_sha256"] == src["manifest_sha256"] and
            audit["release"] == src["map_release"] and
            load(reports / "tiles.json")["manifest"]["region_policy"] == cfg["policy"],
            "mixed regional artifacts")
    warnings = dict(missing_turn_members=osm["missing_osm_restriction_members"],
                    quarantined_restrictions=graph["stats"]["quarantined_restrictions"],
                    unresolved_restrictions=graph["stats"]["unresolved_restrictions"],
                    incomplete_relations=audit["missing_relation_members"])
    doc = dict(schema_version=1, quality="engineering_only", country_iso=cfg["policy"]["country_iso"],
               bounds=cfg["bounds"], source_manifest_sha256=src["manifest_sha256"],
               pin=dict(schema_version=2, region_id=src["region"], map_release=src["map_release"],
                        graph_sha256=graph["sha256"], graph_profile=graph["profile"]),
               objects={role: dict(path=file, sha256=sha(objects / file),
                                  bytes=(objects / file).stat().st_size)
                        for role, file in ROLES.items()}, warnings=warnings,
               navigation_verified=False, cross_region=False, traffic="not_enabled")
    write(folder / "city.json", doc)
    return doc


def spec(folder, tenant, start_ms, end_ms):
    doc = load(folder / "city.json")
    cfg = profile(doc["pin"]["region_id"])
    tenant = uuid.UUID(tenant)
    require(tenant.int and 0 <= start_ms < end_ms, "invalid tenant or policy window")
    require(doc["schema_version"] == 1 and doc["quality"] == "engineering_only" and
            cfg["bounds"] == doc["bounds"] and doc["country_iso"] == cfg["policy"]["country_iso"]
            and set(doc["objects"]) == set(ROLES), "invalid release scope")
    root = (folder / "objects").resolve(strict=True)
    for role, name in ROLES.items():
        f = root / name
        obj = doc["objects"][role]
        require(name == obj["path"] and f.resolve(strict=True) == f and f.is_file()
                and 0 < f.stat().st_size == obj["bytes"] and sha(f) == obj["sha256"],
                f"corrupt release object {role}")
    return dict(pin=doc["pin"], bounds=doc["bounds"], country_iso=doc["country_iso"],
                source_manifest_sha256=doc["source_manifest_sha256"], files=ROLES,
                tenants=[str(tenant)], policy_start_ms=start_ms, policy_end_ms=end_ms)


def build(args):
    dest = args.output.absolute()
    require(not dest.exists() and not dest.is_symlink(), "use an unused destination")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
        work = Path(temp)
        folder = work / args.city
        prepare(args.city, args.osm, args.overture, args.release, folder / "inputs")
        (folder / "reports").mkdir()
        (folder / "objects").mkdir()
        compile_city(folder, args.catalog, args.bins)
        finish(folder, args.catalog, args.bins)
        result = complete(folder, args.assets)
        shutil.copyfile(args.osm / (args.city + ".json"), folder / "reports/osm.json")
        shutil.copyfile(args.overture / args.city / "spec.json", folder / "reports/overture.json")
        require(not dest.exists() and not dest.is_symlink(), "output appeared during compilation")
        folder.rename(dest)
        print(json.dumps(result, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    p = sub.add_parser("build")
    p.add_argument("--city", required=True, choices=CITIES)
    for name in ("osm", "overture", "assets", "catalog", "output"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--bins", type=Path, default=ROOT / "target/release")
    p.add_argument("--release", required=True)
    p = sub.add_parser("spec", help="print an unsigned selection for maps17-pack.py")
    p.add_argument("folder", type=Path)
    p.add_argument("--tenant", required=True)
    p.add_argument("--start-ms", type=int, required=True)
    p.add_argument("--end-ms", type=int, required=True)
    args = parser.parse_args()
    if args.action == "build":
        build(args)
    else:
        print(json.dumps(spec(args.folder, args.tenant, args.start_ms, args.end_ms), indent=2))


if __name__ == "__main__":
    main()
