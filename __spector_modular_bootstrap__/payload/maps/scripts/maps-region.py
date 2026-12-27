#!/usr/bin/env python3
"""Maps-01 operator-only acquisition, immutable regional bundle, and Rust gate.
No web endpoints, DB credentials or third-party Python packages required.
Osmium is an external offline preparation tool, not a runtime dependency.
"""
from __future__ import annotations

import argparse
import contextlib
import fcntl
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import urllib.request
from urllib.parse import urlparse

MIB = 1024**2
GIB = 1024**3
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,79}\Z")
SHA = re.compile(r"[a-f0-9]{64}\Z")
THEMES = {"addresses", "base", "buildings", "divisions", "places", "transportation"}
LICENSES = {"ODbL-1.0", "CDLA-Permissive-2.0", "CC-BY-4.0", "CC0-1.0"}
MAX_INPUTS = 64
MAX_JSON = MIB


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def read_json(path):
    require(path.is_file() and path.stat().st_size <= MAX_JSON, f"invalid JSON size: {path}")
    return json.loads(path.read_text(encoding="utf-8"))


def json_bytes(value):
    return (json.dumps(value, indent=2, ensure_ascii=False, sort_keys=True) + "\n").encode()


def write_new_json(path, value):
    with path.open("xb") as f:
        f.write(json_bytes(value))
        f.flush()
        os.fsync(f.fileno())


def slug(s):
    require(isinstance(s, str) and NAME.fullmatch(s), "invalid identifier")
    return s


def https_url(s):
    require(isinstance(s, str), "invalid source URL")
    u = urlparse(s)
    require(u.scheme == "https" and u.hostname and not u.username
            and not u.password and not u.query and not u.fragment
            and not any(c.isspace() or ord(c) < 32 for c in s)
            and len(s) <= 2048, "use an HTTPS provenance URL without credentials or query")
    return s


def bbox(v):
    require(isinstance(v, list) and len(v) == 4 and
            all(type(x) in (int, float) and math.isfinite(x) for x in v), "invalid bbox")
    w, s, e, n = v
    require(-180 <= w < e <= 180 and -90 <= s < n <= 90, "invalid WGS84 bounds")
    require(e-w <= 3 and n-s <= 3, "choose one bounded pilot region, not a country")
    return v


def bbox_arg(v):
    return ",".join(str(x) for x in v)


def pin_fields(i):
    require(type(i["bytes"]) is int and 0 < i["bytes"] <= 10*GIB, "invalid source bytes")
    require(isinstance(i["sha256"], str) and SHA.fullmatch(i["sha256"]), "invalid SHA-256")
    slug(i["dataset"])
    slug(i["upstream_release"])
    https_url(i["source_url"])


def profile(path):
    x = read_json(path)
    require(x["schema_version"] == 1, "unsupported profile")
    slug(x["region"])
    bbox(x["bbox"])
    pin_fields(x["osm"])
    require(re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z",
                         x["osm"]["timestamp"]), "pin the OSM snapshot timestamp")
    require(x["osm"]["source_url"].endswith(".osm.pbf"), "expected PBF source")
    return x


def hash_file(path, limit=10*GIB):
    require(path.is_file(), f"not a regular source file: {path}")
    digest = hashlib.sha256()
    count = 0
    with path.open("rb") as f:
        for block in iter(lambda: f.read(MIB), b""):
            count += len(block)
            require(count <= limit, f"file exceeds bound: {path}")
            digest.update(block)
    require(count > 0, f"empty file: {path}")
    return {"bytes": count, "sha256": digest.hexdigest()}


def verify(path, pin):
    actual = hash_file(path, pin["bytes"])
    require(actual == {k: pin[k] for k in ("bytes", "sha256")}, f"pin mismatch: {path.name}")


def reserve(path, minimum):
    require(shutil.disk_usage(path).free >= minimum, "free disk below configured reserve")


@contextlib.contextmanager
def lock(directory):
    directory.mkdir(parents=True, exist_ok=True)
    with (directory / ".maps-01.lock").open("a+") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise ValueError("another MAPS-01 operation holds the local lock") from None
        yield


def sync_dir(directory):
    fd = os.open(directory, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        raise ValueError("redirect rejected: choose the exact immutable source URL")


def fetch_osm(args):
    p = profile(args.profile)
    pin = p["osm"]
    out = args.output.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    with lock(out.parent):
        if out.exists():
            verify(out, pin)
            return {"status": "already_verified", "file": str(out)}
        reserve(out.parent, args.disk_reserve + pin["bytes"])
        with tempfile.TemporaryDirectory(prefix=".download-", dir=out.parent) as temp:
            tmp = Path(temp)/"source.pbf"
            req = urllib.request.Request(pin["source_url"], headers={"Accept-Encoding": "identity",
                                        "User-Agent": "SpectorMaps/1.0 regional data preparation"})
            opener = urllib.request.build_opener(NoRedirect())
            started = time.monotonic()
            total = 0
            h = hashlib.sha256()
            with opener.open(req, timeout=60) as response, tmp.open("xb") as f:
                require(response.status == 200, "download HTTP status != 200")
                length = response.headers.get("Content-Length")
                require(length is None or int(length) == pin["bytes"], "HTTP source size mismatch")
                while data := response.read(MIB):
                    require(time.monotonic()-started < args.timeout_seconds, "download deadline")
                    total += len(data)
                    require(total <= pin["bytes"], "download exceeded pin")
                    reserve(out.parent, args.disk_reserve)
                    h.update(data)
                    f.write(data)
                f.flush()
                os.fsync(f.fileno())
            require(total == pin["bytes"] and h.hexdigest() == pin["sha256"], "download pin mismatch")
            os.link(tmp, out)  # no clobber, same local filesystem
            sync_dir(out.parent)
    return {"status": "verified", "file": str(out), **hash_file(out)}


def process_group_rss(pid):
    # Linux and macOS ps RSS values are KiB. Sum the child process group.
    output = subprocess.check_output(["ps", "-ax", "-o", "pid=,pgid=,rss="], text=True, timeout=10)
    return sum(int(rss)*1024 for line in output.splitlines()
               for fields in [line.split()] if len(fields) == 3
               for _pid, pgid, rss in [fields] if int(pgid) == pid)


def run(command, directory, name, args, monitored_path):
    """Bound time, disk reserve and sampled child process-group RSS.
    Polling is not a cgroup/hard memory limit; transient spikes can be missed.
    """
    reserve(monitored_path, args.disk_reserve)
    out = directory/f"{name}.stdout"
    err = directory/f"{name}.stderr"
    started = time.monotonic()
    peak = 0
    env = dict(os.environ, RAYON_NUM_THREADS="2", OSMIUM_POOL_THREADS="2")
    with out.open("xb") as stdout, err.open("xb") as stderr:
        p = subprocess.Popen([str(s) for s in command], stdout=stdout, stderr=stderr,
                             env=env, start_new_session=True)
        try:
            while p.poll() is None:
                elapsed = time.monotonic()-started
                require(elapsed < args.timeout_seconds, f"{name}: timed out")
                peak = max(peak, process_group_rss(p.pid))
                require(peak <= args.rss_limit, f"{name}: sampled RSS exceeded budget")
                reserve(monitored_path, args.disk_reserve)
                require(out.stat().st_size + err.stat().st_size <= 16*MIB, f"{name}: output exceeded budget")
                time.sleep(0.2)
            reserve(monitored_path, args.disk_reserve)
            require(out.stat().st_size + err.stat().st_size <= 16*MIB, f"{name}: output exceeded budget")
            if p.returncode:
                detail = err.read_text(errors="replace")[-1500:]
                raise ValueError(f"{name}: exit {p.returncode}: {detail}")
        except BaseException:
            if p.poll() is None:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(p.pid, signal.SIGKILL)
                p.wait()
            raise
    return {"step": name, "elapsed_seconds": round(time.monotonic()-started, 3),
            "sampled_peak_group_rss_bytes": peak}


def overture_inputs(path):
    if path is None:
        return []
    values = read_json(path)
    require(isinstance(values, list) and 0 < len(values) <= MAX_INPUTS, "invalid Overture input list")
    result = []
    for x in values:
        pin_fields(x)
        require(x["theme"] in THEMES, "unknown Overture theme")
        require(x["license"] in LICENSES and
                (x["theme"] != "places" or x["license"] == "CDLA-Permissive-2.0") and
                (x["theme"] == "places" or x["license"] == "ODbL-1.0"),
                "pilot requires CDLA-only places and ODbL for other reviewed Overture themes")
        require("Overture" in x["attribution"] and
                (x["license"] != "ODbL-1.0" or "OpenStreetMap" in x["attribution"]),
                "retain required attribution")
        source = (path.parent/Path(x["file"])).resolve()
        result.append((x, source))
    return result


def stage_copy(source, dest, pin, args):
    require(source.is_file(), "missing source")
    reserve(dest.parent, args.disk_reserve + pin["bytes"])
    size = 0
    sha = hashlib.sha256()
    with source.open("rb") as f, dest.open("xb") as out:
        for data in iter(lambda: f.read(MIB), b""):
            size += len(data)
            require(size <= pin["bytes"], "source exceeded declared size")
            reserve(dest.parent, args.disk_reserve)
            sha.update(data)
            out.write(data)
        out.flush()
        os.fsync(out.fileno())
    require(size == pin["bytes"] and sha.hexdigest() == pin["sha256"], "local source pin mismatch")


def manifest_input(pin, provider, format_, license_, attribution, theme, local, actual):
    return {"dataset": pin["dataset"], "provider": provider,
            "format": format_, "upstream_release": pin["upstream_release"], "theme": theme,
            "license": license_, "attribution": attribution, "source_url": pin["source_url"],
            "file": local, **actual}


def prepare(args):
    p = profile(args.profile)
    release = slug(args.release)
    source = args.osm_file.resolve()
    verify(source, p["osm"])
    additional = overture_inputs(args.overture_spec)
    out = args.bundle.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    with lock(out.parent):
        require(not out.exists(), "bundle exists; keep it immutable or choose another release")
        reserve(out.parent, args.disk_reserve + p["osm"]["bytes"] + sum(v["bytes"] for v, _ in additional))
        with tempfile.TemporaryDirectory(prefix=".prepare-", dir=out.parent) as td:
            d = Path(td)
            logs = d/"logs"
            logs.mkdir()
            data = d/"sources"
            data.mkdir()
            steps = []
            steps.append(run([args.osmium, "--version"], logs, "osmium-version", args, d))
            steps.append(run([args.osmium, "fileinfo", "-g", "header.option.osmosis_replication_timestamp",
                              source], logs, "osm-timestamp", args, d))
            timestamp = (logs/"osm-timestamp.stdout").read_text().strip()
            require(timestamp == p["osm"]["timestamp"], "OSM upstream header timestamp differs")
            region_pbf = data/"region.osm.pbf"
            if args.strategy == "sparse":
                ids = d/"selection.ids"
                steps.append(run([args.map_data.resolve(), "select-osm", source, ids,
                                  "--bbox", bbox_arg(p["bbox"]), "--max-ids", args.max_ids],
                                 logs, "osm-select", args, d))
                steps.append(run([sys.executable, Path(__file__).with_name("maps-osm-pack.py"),
                                  source, ids, region_pbf, "--max-ids", args.max_ids,
                                  "--timestamp", p["osm"]["timestamp"]],
                                 logs, "osm-extract", args, d))
                ids.unlink()
            else:
                strategy_options = ["-S", "types=multipolygon,restriction"] if args.strategy == "smart" else []
                steps.append(run([args.osmium, "extract", "--bbox", bbox_arg(p["bbox"]),
                                  "--strategy", args.strategy, *strategy_options,
                                  "--set-bounds", "--fsync", "--no-progress", "-o", region_pbf, source],
                                 logs, "osm-extract", args, d))
            if args.strategy != "sparse":
                steps.append(run([args.osmium, "check-refs", "--no-progress", region_pbf],
                                 logs, "osm-check-refs", args, d))
            # Sparse output counts are checked by the packer; referential
            # integrity is checked by the Rust catalog before activation.
            verify(source, p["osm"])  # source cannot silently change during extraction
            inputs = [manifest_input(p["osm"], "open_street_map", "osm_pbf", "ODbL-1.0",
                                    "© OpenStreetMap contributors; Geofabrik extract",
                                    None, "sources/region.osm.pbf", hash_file(region_pbf))]
            for i, (pin, src) in enumerate(additional):
                require(pin["dataset"] != p["osm"]["dataset"], "dataset namespace conflict")
                extraction = pin.get("extraction")
                if extraction is not None:
                    require(extraction["profile_region"] == p["region"] and extraction["bbox"] == p["bbox"],
                            "Overture extraction region mismatch")
                require(src.suffix == ".parquet", "Overture source must be regional GeoParquet")
                local = f"sources/overture-{i:02d}.parquet"
                stage_copy(src, d/local, pin, args)
                inputs.append(manifest_input(pin, "overture", "geo_parquet", pin["license"],
                                            pin["attribution"], pin["theme"], local,
                                            {k: pin[k] for k in ("bytes", "sha256")}))
            manifest = {"schema_version": 1, "region": p["region"], "release": release,
                        "strict_references": False, "inputs": inputs}
            write_new_json(d/"manifest.json", manifest)
            provenance = {"schema_version": 1, "region": p["region"], "release": release,
                          "profile": p, "osm_extraction": {"strategy": args.strategy,
                            "relation_types": (["multipolygon", "restriction"] if args.strategy == "smart" else
                                               ["restriction"] if args.strategy == "sparse" else []),
                            "selection": read_json(logs/"osm-select.stdout") if args.strategy == "sparse" else None,
                            "encoder": read_json(logs/"osm-extract.stdout") if args.strategy == "sparse" else None,
                            "tool": (logs/"osmium-version.stdout").read_text(),
                            "scope": "bbox with reference-complete spillover; not administrative boundary"},
                          "overture_inputs": [{k: v for k, v in i.items() if k != "file"}
                                             for i, _ in additional],
                          "manifest_file_sha256": hash_file(d/"manifest.json")["sha256"],
                          "steps": steps}
            write_new_json(d/"provenance.json", provenance)
            sync_dir(data)
            sync_dir(d)
            require(not out.exists(), "bundle destination appeared during build")
            os.rename(d, out)
            sync_dir(out.parent)
    return {"status": "prepared", "bundle": str(out), "inputs": len(inputs)}


def load_bundle(bundle):
    m = read_json(bundle/"manifest.json")
    p = read_json(bundle/"provenance.json")
    require(p["schema_version"] == 1 and p["manifest_file_sha256"] ==
            hash_file(bundle/"manifest.json")["sha256"], "bundle manifest hash mismatch")
    require(m["region"] == p["region"] == p["profile"]["region"] and
            m["release"] == p["release"], "bundle identity mismatch")
    slug(m["region"])
    slug(m["release"])
    bbox(p["profile"]["bbox"])
    require(0 < len(m["inputs"]) <= MAX_INPUTS+1, "unexpected input count")
    for i in m["inputs"]:
        pin_fields(i)
        local = (bundle / i["file"]).resolve()
        require(local.is_relative_to(bundle) and local.is_file(), "invalid bundle input path")
        verify(local, i)
    require(sum(i["provider"] == "open_street_map" for i in m["inputs"]) == 1,
            "one OSM dataset required")
    return m, p


def gates(m, report, selection=None):
    errors = []
    if report["region"] != m["region"] or report["release"] != m["release"]:
        errors.append("release identity mismatch")
    if report["missing_way_nodes"]:
        errors.append("unresolved OSM way nodes")
    osm = next(i["dataset"] for i in m["inputs"] if i["provider"] == "open_street_map")
    for dataset in {i["dataset"] for i in m["inputs"]}:
        d = report["datasets"].get(dataset)
        if not d or not d["records"] or not d["geometry_bbox_intersects_region"]:
            errors.append(f"no geometry intersecting requested region: {dataset}")
    osm_inventory = report["datasets"].get(osm, {})
    if not osm_inventory.get("osm_highway_ways"):
        errors.append("no OSM highway ways")
    if osm_inventory.get("missing_osm_restriction_members", 0):
        errors.append("unresolved selected OSM restriction members")
    if selection is not None:
        for kind in ("node", "way", "relation"):
            if osm_inventory.get("kinds", {}).get(kind, 0) != selection[f"requested_{kind}s"]:
                errors.append(f"OSM selection/import count mismatch: {kind}")
    themes = sorted({i["theme"] for i in m["inputs"] if i["provider"] == "overture"})
    return {"integrity_gate": "failed" if errors else "passed", "errors": errors,
            "overture_themes": themes,
            "source_scope": "osm+overture" if themes else "osm_only",
            "warnings": {"missing_relation_members": report["missing_relation_members"],
                         "missing_overture_connectors": report["missing_overture_connectors"]},
            "not_validated": ["real-world map completeness", "routing legality", "POI accuracy",
                              "national coverage", "data/license rights beyond manifest declaration"]}


def build(args):
    bundle = args.bundle.resolve()
    m, prov = load_bundle(bundle)
    root = args.root.resolve()
    root.mkdir(parents=True, exist_ok=True)
    reports = args.report_dir.resolve()
    reports.mkdir(parents=True, exist_ok=False)
    binpath = args.map_data.resolve()
    require(binpath.is_file(), "build the existing spector-map-data binary first")
    with lock(root):
        steps = []
        cmd = [binpath, "--root", root]
        steps.append(run(cmd+["validate", bundle/"manifest.json"], reports, "manifest", args, root))
        steps.append(run(cmd+["sync", bundle/"manifest.json"], reports, "sync", args, root))
        steps.append(run(cmd+["audit", m["region"], "--release", m["release"],
                              "--bbox", bbox_arg(prov["profile"]["bbox"])],
                         reports, "audit", args, root))
        audit = read_json(reports/"audit.stdout")
        release = read_json(reports/"sync.stdout")
        require(audit["manifest_sha256"] == release["manifest_sha256"], "audit/sync mismatch")
        require([audit["query_bounds"][k] for k in ("west", "south", "east", "north")] == prov["profile"]["bbox"], "audit bbox mismatch")
        result = gates(m, audit, prov["osm_extraction"].get("selection"))
        result["source_manifest_sha256"] = audit["manifest_sha256"]
        result["normalized_records_sha256"] = audit["normalized_records_sha256"]
        result["steps"] = steps
        result["activated"] = False
        write_new_json(reports/"quality.json", result)
        require(result["integrity_gate"] == "passed", "quality gate failed; no activation")
        if args.activate:
            require(result["source_scope"] == "osm+overture" or args.allow_osm_only,
                    "OSM-only candidate; review report and explicitly allow partial source scope")
            activation = run(cmd+["activate", m["region"], m["release"]],
                             reports, "activate", args, root)
            write_new_json(reports/"activation.json", {"activated": True, "step": activation,
                           "region": m["region"], "release": m["release"],
                           "manifest_sha256": audit["manifest_sha256"]})
            result["activated"] = True
    return result


def extract_overture(args):
    p = profile(args.profile)
    out = args.output_dir.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    worker = Path(__file__).with_name("maps-overture.py")
    with lock(out.parent), tempfile.TemporaryDirectory(prefix=".overture-log-", dir=out.parent) as td:
        logs = Path(td)
        cmd = [sys.executable, worker, "--profile", args.profile,
               "--release", args.release, "--output-dir", out]
        if args.ca_cert_file:
            cmd += ["--ca-cert-file", args.ca_cert_file]
        if args.spatial_extension:
            cmd += ["--spatial-extension", args.spatial_extension]
        step = run(cmd, logs, "overture", args, out.parent)
        result = read_json(logs/"overture.stdout")
        result["step"] = step
        return result


def cli():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    def common(p):
        p.add_argument("--disk-reserve-gib", type=float, default=12)
        p.add_argument("--rss-limit-gib", type=float, default=3)
        p.add_argument("--timeout-seconds", type=int, default=7200)
    f = sub.add_parser("fetch-osm")
    f.add_argument("--profile", type=Path, required=True)
    f.add_argument("--output", type=Path, required=True)
    common(f)
    o = sub.add_parser("extract-overture")
    o.add_argument("--profile", type=Path, required=True)
    o.add_argument("--release", required=True)
    o.add_argument("--output-dir", type=Path, required=True)
    o.add_argument("--ca-cert-file", type=Path)
    o.add_argument("--spatial-extension", type=Path)
    common(o)
    p = sub.add_parser("prepare")
    p.add_argument("--profile", type=Path, required=True)
    p.add_argument("--release", required=True)
    p.add_argument("--osm-file", type=Path, required=True)
    p.add_argument("--overture-spec", type=Path)
    p.add_argument("--bundle", type=Path, required=True)
    p.add_argument("--osmium", default="osmium")
    p.add_argument("--strategy", choices=["sparse", "complete_ways", "smart"], default="sparse")
    p.add_argument("--map-data", type=Path, default=Path("target/release/spector-map-data"))
    p.add_argument("--max-ids", type=int, default=4_000_000)
    common(p)
    b = sub.add_parser("build")
    b.add_argument("--bundle", type=Path, required=True)
    b.add_argument("--root", type=Path, required=True)
    b.add_argument("--report-dir", type=Path, required=True)
    b.add_argument("--map-data", type=Path, default=Path("target/release/spector-map-data"))
    b.add_argument("--activate", action="store_true")
    b.add_argument("--allow-osm-only", action="store_true")
    common(b)
    a = parser.parse_args()
    require(0.25 <= a.disk_reserve_gib <= 512 and 0.25 <= a.rss_limit_gib <= 64
            and 1 <= a.timeout_seconds <= 86400, "invalid resource budget")
    a.disk_reserve = int(a.disk_reserve_gib*GIB)
    a.rss_limit = int(a.rss_limit_gib*GIB)
    value = {"fetch-osm": fetch_osm, "extract-overture": extract_overture, "prepare": prepare, "build": build}[a.command](a)
    print(json.dumps(value, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    try:
        cli()
    except (ValueError, OSError, RuntimeError, KeyError, subprocess.SubprocessError) as exc:
        sys.exit(f"MAPS-01: {exc}")
