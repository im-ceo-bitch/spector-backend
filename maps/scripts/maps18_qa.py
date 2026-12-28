#!/usr/bin/env python3
"""Measure a MAPS-18 city via a disposable signed, loopback-only V2 runtime."""
import argparse
from collections import Counter
from contextlib import contextmanager
import hashlib
import http.client
import json
import os
from pathlib import Path
import math
import resource
import runpy
import sys
import secrets
import socket
import subprocess
import tempfile
import time
import unicodedata
import uuid

from maps18_city import HERE, ROOT, load, profile, require, sha, spec, write

CASES = HERE.parent / "regions/maps18"


@contextmanager
def local_server(folder, server):
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp).resolve()
        tenant = str(uuid.uuid4())
        now = int(time.time()*1000)
        selected = spec(folder, tenant, now-60_000, now+3_600_000)
        root = (folder / "objects").resolve()
        signer = runpy.run_path(str(HERE / "maps17-pack.py"))
        key, state, auth = base / "key", base / "state", base / "credentials"
        state.mkdir()
        signer["openssl"]("genpkey", "-algorithm", "ED25519", "-out", key)
        key.chmod(0o600)
        write(base / "spec.json", selected)
        release = signer["prepare"]("init", root, state, key, base / "spec.json")
        token = secrets.token_hex(32)
        write(auth, [dict(tenant_id=tenant, scope="read_only",
                          token_sha256=hashlib.sha256(token.encode()).hexdigest())])
        auth.chmod(0o600)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        addr = f"127.0.0.1:{port}"
        env = dict(PATH=os.environ["PATH"], SPECTOR_RUNTIME_MODE="sandbox",
                   SPECTOR_MAPS_ROOT=str(root), SPECTOR_MAPS_STATE=str(state),
                   SPECTOR_MAPS_BIND=addr, SPECTOR_MAPS_ORIGIN="http://"+addr,
                   SPECTOR_MAPS_KEYS_FILE=str(auth), SPECTOR_MAPS_PUBLIC_KEY_HEX=release["public_key_hex"])

        def fetch(path="/maps/v2/regions", payload=None, code=200, credential=token):
            client = http.client.HTTPConnection("127.0.0.1", port, timeout=45)
            try:
                client.request("POST" if payload is not None else "GET", path,
                               json.dumps(payload) if payload is not None else None,
                               {"Authorization": "Bearer "+credential, "Content-Type": "application/json"})
                response = client.getresponse()
                data = response.read()
                require(response.status == code, f"{path}: {response.status} {data[:200]}")
                require("no-store" in response.getheader("Cache-Control", ""), "unsafe cache policy")
                return json.loads(data) if data else None
            finally:
                client.close()
        proc = subprocess.Popen([server, "--maps-v2"], env=env)
        try:
            end = time.monotonic()+300
            while True:
                require(proc.poll() is None, "runtime exited before ready")
                require(time.monotonic() < end, "runtime did not start in 300s")
                try:
                    fetch(credential="invalid", code=401)
                    break
                except ConnectionError:
                    time.sleep(.15)
            (m,) = fetch()["regions"]
            require(m["pin"] == selected["pin"] and m["release_sha256"] == release["release_sha256"]
                    and m["bounds"] == selected["bounds"], "wrong active city")
            yield fetch, m
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


def normalize(text):
    chars = (c for c in unicodedata.normalize("NFKD", text.casefold())
             if not unicodedata.combining(c))
    return " ".join("".join(c if c.isalnum() else " " for c in chars).split())


def rank(labels, expected):
    # String matching is a diagnostic, never ground truth for identity or entrances.
    terms = [normalize(x) for x in expected]
    require(terms and all(terms), "empty reference label")
    return next((i for i, label in enumerate(labels, 1)
                 if any(" "+t+" " in " "+normalize(label)+" " for t in terms)), None)


def within(coord, bounds):
    w, s, e, n = bounds
    return w <= coord["lon"] <= e and s <= coord["lat"] <= n


def pairs(city, bounds):
    anchors = load(CASES / "route-anchors.json")[city]
    require(len(anchors) == len(set(map(tuple, anchors.values()))) == 10, "need 10 unique anchors")
    points = [(key, dict(lon=lon, lat=lat)) for key, (lon, lat) in sorted(anchors.items())]
    require(all(within(c, bounds) for _, c in points), "anchor outside service area")
    for i, (a, origin) in enumerate(points):
        for offset in range(1, 6):
            b, dest = points[(i+offset) % len(points)]
            yield a, b, dict(origin=origin, destination=dest)


def airport_tests(city, post, graph):
    checks = []
    names = load(CASES / "route-anchors.json")[city]
    destinations = ["central-station", "oybek"] if city == "uz-tashkent" else ["olaya", "kafd"]
    for approach in load(CASES / "airport-approaches.json")[city]:
        origin = dict(lon=approach["lon"], lat=approach["lat"])
        for key in destinations:
            lon, lat = names[key]
            dest = dict(lon=lon, lat=lat)
            for direction, a, b in [("out", origin, dest), ("in", dest, origin)]:
                req = dict(origin=a, destination=b)
                r = post("route", req)
                eta = post("eta", dict(req, graph_sha256=graph))
                check = dict(approach=approach, other=key, direction=direction,
                             route=r["status"], eta=eta["status"])
                if r["status"] == "OK":
                    road = r["result"]
                    require(road["graph_sha256"] == graph and road["segments"], "airport pin")
                    snap = road["origin_snap" if direction == "out" else "destination_snap"]
                    check.update(distance_m=round(road["distance_m"], 1), snap_way=snap["osm_way"],
                                 airport_offset_m=round(snap["distance_m"], 1))
                checks.append(check)
    return checks


def timed(samples, name, fn):
    start = time.monotonic()
    answer = fn()
    samples.setdefault(name, []).append(1000*(time.monotonic()-start))
    return answer


def timing(values):
    ordered = sorted(values)
    return dict(count=len(ordered), p50_ms=round(ordered[math.ceil(.5*len(ordered))-1], 2),
                p95_ms=round(ordered[math.ceil(.95*len(ordered))-1], 2))


def measure(fetch, m):
    p = m["pin"]
    city, bounds = p["region_id"], m["bounds"]
    base = {k:m[k] for k in ("pin", "release_sha256", "mode", "cost_model")}
    path = f'/maps/v2/regions/{city}/releases/{p["map_release"]}/'

    def post(op, data, code=200, **overrides):
        return fetch(path+op, dict(base, clock_mode="server_utc", timeout_ms=30000,
                                   request=data) | overrides, code)
    require(fetch(path+"manifest") == m, "manifest mismatch")
    require(post("route", {}, 409, release_sha256="0"*64)["status"] == "VERSION_MISMATCH", "pin")
    require(post("route", {}, 409, pin=dict(p, region_id="foreign"))["status"] == "REGION_INACTIVE", "region")
    require(post("snap", dict(coordinate=dict(lon=0, lat=0), radius_m=10, limit=2))["status"]
            == "OUTSIDE_COVERAGE", "unsafe boundary")
    visual = "/maps/"+m["visual"]["version"]+"/"
    require(fetch(visual+"tilejson.json")["tiles"], "no tiles")
    for lang in profile(city)["policy"]["locales"]:
        for theme in ("", "-dark"):
            require(fetch(f"{visual}style-{lang}{theme}.json")["version"] == 8, "style")
    times = {}
    searches = []
    for case in load(CASES / "search-cases.json")[city]:
        data = dict(query=case["query"], language=case["language"], limit=5)
        result = timed(times, "search", lambda: post("search", data))
        require(result["status"] == "OK", f"search failed {result['status']}")
        hits = result["result"]["hits"]
        require(len(hits) <= 5 and all(within(h["place"]["coordinate"], bounds) for h in hits),
                "search leaked outside city")
        labels = [h["label"] for h in hits]
        searches.append(dict(data, rank=rank(labels, case["expected_any"]), labels=labels))
    require(len(searches) == 50, "incomplete search corpus")
    routes, extra = [], {}
    for a, b, data in pairs(city, bounds):
        r = timed(times, "route", lambda: post("route", data))
        eta = timed(times, "eta", lambda: post("eta", dict(data, graph_sha256=p["graph_sha256"])))
        entry = dict(origin=a, destination=b, status=r["status"], eta=eta["status"])
        if r["status"] == "OK":
            route = r["result"]
            require(route["graph_sha256"] == p["graph_sha256"] and route["segments"]
                    and len(route["geometry"]) >= 2 and route["distance_m"] > 0, "wrong road route")
            entry.update(bridges=sum(s["bridge"] for s in route["segments"]),
                         tunnels=sum(s["tunnel"] for s in route["segments"]), distance_m=round(route["distance_m"], 1), segments=len(route["segments"]),
                         origin_offset_m=round(route["origin_snap"]["distance_m"], 1),
                         destination_offset_m=round(route["destination_snap"]["distance_m"], 1),
                         outside_rectangle=any(not within(c, bounds) for c in route["geometry"]))
            if not extra:
                loc = dict(coordinate=data["origin"])
                for op in ("reverse", "pickup"):
                    extra[op] = post(op, loc)["status"]
                extra["zones/lookup"] = post("zones/lookup", dict(loc, pin=m["zones"]))["status"]
        else:
            require(r["status"] in ("NO_SNAP", "NO_ROUTE", "BUDGET_EXHAUSTED", "TIMEOUT")
                    and r["result"] is None, f"unexpected route failure {r['status']}")
        routes.append(entry)
    require(len(routes) == 50 and extra, "missing route evidence")
    airport = airport_tests(city, post, p["graph_sha256"])
    return dict(schema_version=1, airport=airport, pin=p, engineering_only=True, navigation_verified=False,
                corpora={f:sha(CASES / f) for f in ("search-cases.json", "route-anchors.json", "airport-approaches.json")},
                summary=dict(searches=len(searches), label_rank1=sum(q["rank"] == 1 for q in searches),
                             label_top5=sum(q["rank"] is not None for q in searches),
                             nonempty=sum(bool(q["labels"]) for q in searches),
                             airport_routes=dict(Counter(r["route"] for r in airport)),
                             airport_eta=dict(Counter(r["eta"] for r in airport)),
                             routes_with_bridge=sum(bool(r.get("bridges")) for r in routes),
                             routes_with_tunnel=sum(bool(r.get("tunnels")) for r in routes),
                             eta=dict(Counter(r["eta"] for r in routes)),
                             timings={k:timing(v) for k,v in times.items()},
                             routes=dict(Counter(r["status"] for r in routes)), other=extra,
                             route_points_outside_count=sum(bool(r.get("outside_rectangle")) for r in routes),
                             isolation=["unauthorized", "wrong_release", "foreign_region", "outside"]),
                searches=searches, routes=routes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/spector-backend")
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    require(not args.output.exists() and not args.output.is_symlink(), "use a new report file")
    with local_server(args.folder, args.server) as (fetch, manifest):
        report = measure(fetch, manifest)
    rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    report["summary"]["largest_child_peak_mib"] = round(rss / (1048576 if sys.platform == "darwin" else 1024), 1)
    write(args.output, report)
    print(json.dumps(report["summary"], indent=2))


if __name__ == "__main__":
    main()
