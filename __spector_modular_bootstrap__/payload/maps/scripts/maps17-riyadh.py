#!/usr/bin/env python3
"""Offline Riyadh/RUH regression. Full run requires Pillow, OpenSSL and built CLI/examples."""
import argparse
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import socket
import stat
import subprocess
import sys
import tempfile
import time
import zipfile

HERE = Path(__file__).resolve().parent
PINS = {
    "road-graph": "8db9181eec6f7d6905742c62bf9de96b8898a617fa7c9a2c68154c7c766f6fa2",
    "cartography": "6c6a46390d520f431d9ed5e0a6b7fe6900a4b16a15880ca9faf47d644e47d76c",
    "search": "81bd40859ddbd329a88d01b9e70d3e278f67244394af7669bc8e202a118816f4",
    "access": "50dfb7fa083c25e3d15b2eff1ed8b0c1303eb9a54f331139ebf21b369443652b",
    "zones": "396cbafd1ecbca0af08e449795bb52815c57da94f7d9f27b35b09ecb4e87959f",
}
GRAPH = "riyadh-road-graph.zst"
GAZ = "riyadh-gazetteer.json"
CATALOG = "riyadh-zones.json"
ZONE_SHA = "a61852f63254b8043f57ae00d6e22af84968f29f322b920cf7eea18c61eb3f0f"
REFERENCES = {
    "road-graph": ("audit", "airport-route", "central-alternatives"),
    "cartography": ("audit", "assets-report", "verification/http-verification"),
    "search": ("overlay-report", "final"),
    "access": ("build-access", "results"),
    "zones": ("zone-audit",),
}


def check(test, message):
    if not test:
        raise RuntimeError(message)


def read(path):
    return json.loads(path.read_bytes())


def unpack(source, root):
    # Authenticate the exact bytes opened below. Keep colliding audit and case
    # names separate. Never execute or extract programs shipped in data ZIPs.
    refs = {}
    for kind, digest in PINS.items():
        path = source / f"spector-maps-riyadh-ruh-{kind}-2026-12-24.zip"
        with path.open("rb") as f:
            raw = f.read(48 * 1024**2)
        check(hashlib.sha256(raw).hexdigest() == digest, f"{kind} ZIP SHA-256 mismatch")
        with zipfile.ZipFile(io.BytesIO(raw)) as z:
            check(z.testzip() is None, f"{kind} ZIP CRC failure")
            check(len(z.namelist()) == len(set(z.namelist())), "duplicate ZIP member")
            refs[kind] = {n: json.loads(z.read(n + ".json")) for n in REFERENCES[kind]}
            for item in z.infolist():
                name = item.filename
                check(stat.S_ISREG(item.external_attr >> 16) and "\\" not in name
                      and ":" not in name and not set(name.split("/")) & {"", ".", ".."},
                      f"unsafe ZIP member in {kind}")
                if name == "cases.json":
                    name = kind + "-cases.json"
                elif not name.startswith(("assets/", "riyadh-", "airport-", "request-")) and name not in (
                        "riyadh.pmtiles", "central-request.json", "graph-provenance.json"):
                    continue
                dest = root / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                with dest.open("xb") as out:
                    out.write(z.read(item))
    zone = read(root / CATALOG)
    check(hashlib.sha256((root / CATALOG).read_bytes()).hexdigest() == ZONE_SHA, "zone hash")
    check(zone["graph_sha256"] == read(root / "graph-provenance.json")["sha256"]
          == refs["road-graph"]["audit"]["graph_sha256"], "cross-package graph mismatch")
    check(len(zone["zones"]) == 144 and sum(len(z["anchors"]) for z in zone["zones"]) == 276,
          "zone inventory mismatch")
    print("PASS 5 pinned Riyadh/RUH ZIPs, 144 zones, 276 anchors", flush=True)
    return refs


def run(root, *args, timeout=1200):
    proc = subprocess.run(args, cwd=root, capture_output=True, timeout=timeout)
    if proc.returncode:
        detail = proc.stderr.decode(errors="replace").strip().splitlines()
        raise RuntimeError(f"{Path(args[0]).name} {args[1]} failed: " + (detail[-1][:180] if detail else str(proc.returncode)))
    return proc.stdout


def routes(root, bins, ref):
    binary = bins / "spector-routing"
    for key, args in [
        ("airport-route", ["route", GRAPH, "--request", "airport-request.json"]),
        ("central-alternatives", ["alternatives", GRAPH, "--request", "central-request.json", "--count", "2"]),
        ("audit", ["audit", GRAPH, "--count", "200", "--seed", "20261224"]),
    ]:
        actual = json.loads(run(root, binary, *args))
        if key == "audit":
            for report in (actual, ref[key]):
                for field in ("astar_p50_ms", "astar_p95_ms", "dijkstra_p50_ms", "dijkstra_p95_ms"):
                    del report[field]
                for case in report["cases"]:
                    del case["astar_elapsed_ms"], case["dijkstra_elapsed_ms"]
        check(actual == ref[key], f"{key} regression")
    print("PASS airport route, central alternatives, 200 audit outcomes (193 comparable)", flush=True)


def geography(root, bins, refs):
    for kind, tool, layer, report, groups in [
        ("search", "maps05_eval", "riyadh-search-overlay.json", "overlay-report", ("rows",)),
        ("access", "maps06_eval", "riyadh-access.json", "build-access", ("no_layer", "access_layer")),
    ]:
        ref = refs[kind]
        expected = ref["final" if kind == "search" else "results"]
        actual = json.loads(run(root, bins / "examples" / tool, GRAPH, GAZ,
                                kind + "-cases.json", layer, ref[report]["sha256"]))
        for group in groups:
            for batch in (actual[group], expected[group]):
                for row in batch:
                    del row["latency_us"]
            check(actual[group] == expected[group], f"{kind}/{group} case regression")
        print(f"PASS {kind} {len(groups)} × {len(expected[groups[0]])} cases", flush=True)


def passenger_v1(data, origin):
    # Mirror the checks in SpectorMapRelease.validate(origin:). This exercises
    # the HTTP wire format only. It does not run Swift, the renderer or Xcode.
    v, m = data["version"], data["manifest"]
    for value in (v, m["graph_sha256"], m["gazetteer_sha256"], data["assets_sha256"]):
        check(len(value) == 64 and all(c in "0123456789abcdef" for c in value), "invalid V1 hash")
    w, s, e, n = m["bounds"]
    check(m["schema_version"] == 1 and -180 <= w < e <= 180 and -85 <= s < n <= 85
          and 0 <= m["min_zoom"] <= m["max_zoom"] <= 22, "V1 extent or zoom range")
    check(m["source"]["attribution"] and m["fusion"]["attribution"]
          and data["labels_available"] is True, "V1 credits or assets")
    prefix = f"{origin}/maps/{v}/"
    for key, filename in [("tilejson", "tilejson.json"), ("style_ar", "style-ar.json"),
                          ("style_en", "style-en.json"), ("style_ar_dark", "style-ar-dark.json"),
                          ("style_en_dark", "style-en-dark.json")]:
        check(data[key] == prefix + filename, "V1 URL mismatch")
    print("PASS passenger V1 wire contract (no Xcode)", flush=True)


def cartography(root, bins, ref):
    binary = bins / "spector-maps-delivery"
    opts = ["--archive", root / "riyadh.pmtiles", "--sha256", ref["audit"]["archive_sha256"]]
    raw = run(root, binary, "audit", *opts)
    audit = json.loads(raw)
    for obj in (audit, ref["audit"]):
        del obj["local_read_decompress_p95_ms"]
    check(audit == ref["audit"], "PMTiles audit regression")
    (root / "audit.json").write_bytes(raw)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        address = "127.0.0.1:" + str(sock.getsockname()[1])
    url = "http://" + address
    server = subprocess.Popen([binary, "serve", *opts, "--listen", address, "--base-url", url,
                               "--assets", root / "assets", "--assets-sha256", ref["assets-report"]["assets_sha256"]],
                              cwd=root, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(300):
            check(server.poll() is None, "tile server stopped")
            conn = http.client.HTTPConnection(address, timeout=1)
            try:
                conn.request("GET", "/maps/current.json")
                response = conn.getresponse()
                if response.status == 200:
                    passenger_v1(json.loads(response.read()), url)
                    break
            except (OSError, http.client.HTTPException):
                pass
            finally:
                conn.close()
            time.sleep(.1)
        else:
            raise RuntimeError("tile server readiness timeout")
        run(root, sys.executable, HERE / "maps-cartography-verify.py", "--origin", url,
            "--assets", root / "assets", "--audit", root / "audit.json", "--output", root / "verified",
            timeout=180)
    finally:
        server.terminate()
        try:
            server.wait(timeout=15)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
    live = read(root / "verified/http-verification.json")
    expected = ref["verification/http-verification"]
    for obj in (live, expected):
        del obj["p95_http_local_ms"]
    check(live == expected, "tile HTTP/asset regression")
    print(f'PASS {audit["tiles"]} tiles, {len(live["samples"])} HTTP samples, styles and assets', flush=True)


def spatial(root, bins):
    pin = read(root / "request-lookup.json")["pin"]

    def execute(operation):
        result = json.loads(run(root, bins / "spector-map-spatial", "--graph", GRAPH, "--catalog", CATALOG,
                                "--catalog-sha256", ZONE_SHA, "--bounds", *map(str, read(root / CATALOG)["bounds"]),
                                "--request", f"request-{operation}.json"))
        check((result if operation == "inspect" else result["pin"]) == pin, "spatial pin regression")
        return result

    execute("inspect")
    location = execute("lookup")["lookup"]
    check(location["within_bounds"] and [m["zone_id"] for m in location["memberships"]] == ["grid-r05-c05"],
          "lookup regression")
    matrix = execute("zone-matrix")
    check(matrix["origins"] == matrix["destinations"] == read(root / "request-zone-matrix.json")["request"]["origins"]
          and matrix["cost_model"] == "saudi-taxi-static-v1" and not matrix["zone_wide_reachability_verified"]
          and not matrix["stopping_permission_verified"], "zone matrix contract")
    rows = matrix["rows"]
    check(len(rows) == 4 and all(len(row) == 4 for row in rows), "matrix shape")
    for i, row in enumerate(rows):
        for j, cell in enumerate(row):
            if (i == 3) != (j == 3):
                check(cell == {"status": "no_route_under_snap_policy"}, "disconnected anchor")
            else:
                check(cell["status"] == "reachable", "reachable anchor")
                values = [cell["metrics"][k] for k in ("distance_m", "baseline_duration_s")]
                check(all((v == 0 if i == j else 0 < v < float("inf")) for v in values), "anchor cost")
    road = execute("road-time")
    check(road["evaluated_count"] == 3 and not any(road[k] for k in (
        "availability_verified", "candidate_set_complete", "matched_direction_verified", "stopping_permission_verified"
    )), "synthetic road-time contract")
    check([r["id"] for r in road["results"]] == [f"synthetic-{i}" for i in range(3)], "synthetic fix IDs")
    for i, row in enumerate(road["results"], 1):
        cell = rows[i][0]
        cost = cell.get("metrics", {})
        status = "within_modeled_time" if i < 3 else "no_route_under_snap_policy"
        check(row["status"] == status and row["road_seconds"] == cost.get("baseline_duration_s")
              and row["distance_m"] == cost.get("distance_m"), "synthetic road-time regression")
    print("PASS lookup, matrix 10 reachable / 6 disconnected, 3 synthetic fixes", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", required=True, type=Path, help="directory with five original 2026-12-24 archives")
    parser.add_argument("--bin-dir", required=True, type=Path, help="Cargo output directory including examples/")
    parser.add_argument("--quick", action="store_true", help="verify archive inputs only, skip all runtime checks")
    args = parser.parse_args()
    bins = args.bin_dir.resolve()
    check(__debug__, "run with Python assertions enabled")
    with tempfile.TemporaryDirectory(prefix="maps17-") as tmp:
        # The signed runtime rejects a pointer state directory inside its
        # immutable package root. Keep the smoke sandbox alongside the data.
        root = Path(tmp).resolve() / "objects"
        root.mkdir()
        refs = unpack(args.input, root)
        if args.quick:
            print("INPUT CHECK ONLY. Runtime regression suite skipped.")
            return
        for name in ("spector-routing", "spector-map-spatial", "spector-maps-delivery", "spector-backend",
                     "examples/maps05_eval", "examples/maps06_eval"):
            check((bins / name).is_file() and os.access(bins / name, os.X_OK), f"missing executable {name}")
        os.environ.update(TMPDIR=str(root.parent), NO_PROXY="127.0.0.1,localhost", no_proxy="127.0.0.1,localhost",
                          PYTHONDONTWRITEBYTECODE="1")
        os.environ.pop("SPECTOR_MAP_GLYPHS_URL", None)
        run(root, sys.executable, "-c", "import PIL.Image, PIL.ImageDraw, PIL.ImageFont")
        routes(root, bins, refs["road-graph"])
        geography(root, bins, refs)
        cartography(root, bins, refs["cartography"])
        spatial(root, bins)
        run(root, sys.executable, HERE / "maps17-smoke.py", "--bin-dir", bins, "--ksa", root, timeout=None)
        print("PASS signed Riyadh V2 HTTP integration")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, TypeError, zipfile.BadZipFile, subprocess.SubprocessError) as exc:
        sys.exit(f"FAIL Riyadh: {exc}")
