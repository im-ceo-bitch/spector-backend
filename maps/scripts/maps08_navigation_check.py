#!/usr/bin/env python3
"""Verify synthetic replay and the read-only pilot service. No GPS or trips."""
from collections import Counter
from hashlib import file_digest
from pathlib import Path
import argparse
import http.client
import json
import math
import re
import subprocess
import time


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def position(p, bounds):
    w, s, e, n = bounds
    require(len(p) == 2 and w <= p[0] <= e and s <= p[1] <= n, "point outside city")


def check(case, cities):
    region = case["region"]
    city = json.loads((cities / region / "city.json").read_bytes())
    require(case["synthetic"] is True and case["graph_sha256"] == city["pin"]["graph_sha256"]
            and region == city["pin"]["region_id"], "graph identity")
    for p in [case["origin"], case["destination"]]:
        position(p, city["bounds"])
    routes = case["routes"]
    detour = case["id"] == "detour"
    require(len(routes) == 1 + detour, "unexpected number of plans")
    for plan in routes:
        require(plan["duration_s"] > 0 and plan["distance_m"] > 0 and plan["time_model"] == "static",
                "bad duration or cost source")
        require(plan["geometry"][-1] == routes[0]["geometry"][-1]
                and plan["dropoff"]["edge_id"] == routes[0]["dropoff"]["edge_id"], "reroute changed destination")
        for key in ("pickup", "dropoff"):
            require(plan[key]["stopping_verified"] is False, "unsupported stopping assertion")
        for key in ("origin", "destination"):
            require(0 <= plan[key + "_offset_m"] <= 80, "bad offset")
        maneuvers = plan["maneuvers"]
        require(maneuvers[0]["kind"] == "depart" and maneuvers[-1]["kind"] == "arrive"
                and maneuvers[-1]["at_m"] == plan["distance_m"], "bad maneuvers")
        require(all(a["at_m"] < b["at_m"] for a, b in zip(maneuvers, maneuvers[1:])), "unordered maneuvers")
        for p in plan["geometry"]:
            position(p, city["bounds"])
        if "alternative" in plan:
            a = plan["alternative"]
            require(a["duration_s"] > 0 and a["distance_m"] > 0 and a["geometry"] != plan["geometry"]
                    and a["geometry"][0] == plan["geometry"][0] and a["geometry"][-1] == plan["geometry"][-1],
                    "invalid alternative")
    frames = case["frames"]
    require(frames and frames[-1]["state"] == "arrived", "incomplete reference replay")
    states = Counter()
    cues = set()
    for i, f in enumerate(frames):
        state, k = f["state"], f["route"]
        plan = routes[k]
        states[state] += 1
        position(f["raw"], city["bounds"])
        if f["matched"] is not None:
            position(f["matched"], city["bounds"])
        require(0 <= f["confidence"] <= 1 and math.isfinite(f["remaining_s"]), "invalid match")
        if i:
            prev = frames[i-1]
            require(prev["t_ms"] < f["t_ms"], "non-monotonic time")
            if k == prev["route"]:
                require(0 <= f["remaining_m"] <= prev["remaining_m"]
                        and 0 <= f["remaining_s"] <= prev["remaining_s"], "regressed")
            else:
                require(k == prev["route"] + 1 and state == "rerouted" and prev["state"] == "off_route",
                        "wrong transition")
        if state != "tracking":
            require(f["next"] is None and f["cue"] is None, "instruction during uncertainty")
        if f["next"] is not None:
            turn = plan["maneuvers"][f["next"]]
            require(f["matched"] is not None and f["to_next_m"] > 0 and
                    abs(f["to_next_m"] + plan["distance_m"] - f["remaining_m"] - turn["at_m"]) < 1e-5,
                    "invalid maneuver distance")
        if f["cue"]:
            cue = (k, f["next"], f["cue"])
            require(cue not in cues and f["next"] is not None, "duplicate cue")
            cues.add(cue)
    require(states["rerouted"] == int(detour), "unexpected reroute")
    require(states["tracking"] > 0, "no tracking")
    return dict(region=region, id=case["id"], states=states, frames=len(frames), cues=len(cues),
                distance_m=round(routes[0]["distance_m"], 2), offset_m=round(routes[0]["origin_offset_m"], 2))


def probe(proc, cases, cities):
    host = proc.stderr.readline().decode().strip()
    m = re.fullmatch(r"Spector Maps • http://127\.0\.0\.1:(\d+)/", host)
    require(m is not None, "failed to start local server")
    port, results = int(m[1]), []
    origin = f"http://127.0.0.1:{port}"

    def post(data, status, *, header=origin, mime="application/json"):
        start = time.monotonic()
        client = http.client.HTTPConnection("127.0.0.1", port, timeout=18)
        try:
            client.request("POST", "/route", json.dumps(data), {"Content-Type": mime, "Origin": header})
            response = client.getresponse()
            body = response.read()
            require(response.status == status, f"unexpected HTTP status {response.status} vs {status}")
            results.append(dict(status=status, ms=round((time.monotonic()-start)*1000, 1)))
            if status == 200:
                require(response.getheader("Cache-Control") == "no-store", "unexpected HTTP cache")
                result = json.loads(body)
                require(result["id"] == "custom" and all(result[k] == v for k, v in data.items()),
                        "request identity changed")
                results[-1]["replay"] = check(result, cities)
            elif status == 422:
                results[-1]["error"] = json.loads(body)["error"]
        finally:
            client.close()

    for c in cases:
        if c["id"] == "city":
            request = {k: c[k] for k in ("graph_sha256", "region", "origin", "destination")}
            post(request, 200)
            post(dict(request, graph_sha256="0"*64), 422)
            post(dict(request, destination=[0., 0.]), 422)
            post(dict(request, origin=request["destination"]), 422)
            if request["region"] == "sa-riyadh-ruh":
                post(dict(request, destination=[46.658, 24.7445]), 422)
                require(results[-1]["error"] == "no_snap", "expected no-snap")
    post(dict(request, region="sa-national"), 422)
    post(dict(request, untrusted=True), 422)
    post(request, 403, header="null")
    post(request, 415, mime="text/plain")
    post(dict(request, padding="x"*2300), 413)
    return results


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("cities", "scenarios", "report"):
        p.add_argument("--"+name, type=Path, required=True)
    p.add_argument("--binary", type=Path)
    p.add_argument("--viewer", type=Path)
    args = p.parse_args()
    pack = json.loads(args.scenarios.read_bytes())
    cases = pack["scenarios"]
    ids = {(r, key) for r in ("uz-tashkent", "sa-riyadh-ruh") for key in ("airport", "city", "detour")}
    require(pack["schema"] == 1 and len(cases) == 6 and {(c["region"], c["id"]) for c in cases} == ids,
            "unexpected replay set")
    report = dict(synthetic=True, cases=[check(c, args.cities) for c in cases])
    if args.binary and args.viewer:
        with args.viewer.open("rb") as file:
            report["viewer_sha256"] = file_digest(file, "sha256").hexdigest()
        with subprocess.Popen([args.binary, "--cities", args.cities, "serve", args.viewer, "--port", "0"],
                              stderr=subprocess.PIPE) as proc:
            try:
                report["service"] = probe(proc, cases, args.cities)
            finally:
                proc.terminate()
    with args.report.open("x", encoding="utf-8") as file:
        json.dump(report, file, indent=2)
        file.write("\n")
