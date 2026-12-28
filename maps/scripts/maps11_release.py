#!/usr/bin/env python3
"""Rehearse a signed, whole-region change in a disposable maps-v2 sandbox."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import runpy
import secrets
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import uuid

from maps18_city import HERE, load, profile, require, sha, spec, write

PROBES = {"uz-tashkent": (69.2658485, 41.2642196), "sa-riyadh-ruh": (46.7005984, 24.9628409)}


def member(root, relative):
    name = Path(relative)
    require(not name.is_absolute() and ".." not in name.parts, "unsafe member name")
    path = root / name
    require(path.resolve(strict=True) == path and path.is_file(), "expected a regular member")
    return path


def verify_city(folder, tenant, start, end):
    selected = spec(folder, tenant, start, end)
    pin = selected["pin"]
    city = pin["region_id"]
    cfg = profile(city)
    doc = load(member(folder, "city.json"))
    inputs = load(member(folder, "inputs/manifest.json"))
    audit = load(member(folder, "reports/audit.json"))
    graph = load(member(folder, "reports/graph.json"))
    glyphs = load(member(folder, "reports/glyph-coverage.json"))
    require(inputs["region"] == city and inputs["release"] == pin["map_release"]
            and audit["manifest_sha256"] == selected["source_manifest_sha256"]
            and audit["normalized_records_sha256"] == cfg["normalized_records_sha256"]
            and graph["sha256"] == pin["graph_sha256"]
            and graph["stats"]["unresolved_restrictions"] == audit["missing_way_nodes"] == 0,
            "source or topology mismatch")
    require([row["sha256"] for row in inputs["inputs"]] ==
            [cfg["osm"]["output_sha256"], cfg["overture"]["poi_sha256"]]
            and [row["license"] for row in inputs["inputs"]] ==
            ["ODbL-1.0", "CDLA-Permissive-2.0"], "unapproved inputs")
    for row in inputs["inputs"]:
        path = member(folder / "inputs", row["file"])
        require(row["attribution"].strip() and row["bytes"] == path.stat().st_size
                and sha(path) == row["sha256"], "source or attribution missing")
    hashes = {k: obj["sha256"] for k, obj in doc["objects"].items()}
    require(glyphs["coverage_pass"] and glyphs["archive_sha256"] == hashes["tiles"]
            and glyphs["assets_sha256"] == hashes["assets"]
            and set(glyphs["locales"]) == set(cfg["policy"]["locales"]), "visual audit mismatch")
    tree = {name: hashes[role] for role, name in selected["files"].items()}
    for rel, digest in load(member(folder, "objects/assets/assets.json"))["files"].items():
        member(folder / "objects/assets", rel)
        tree["assets/" + rel] = digest
    return selected, hashes, tree


def compare(old, new):
    before, h1, _ = old
    after, h2, _ = new
    require(before["pin"]["region_id"] == after["pin"]["region_id"]
            and before["bounds"] == after["bounds"] and before["country_iso"] == after["country_iso"],
            "cross-region change")
    changes = sorted(k for k in h2 if h2[k] != h1[k])
    require(changes, "unchanged data")
    if before["pin"]["graph_sha256"] != after["pin"]["graph_sha256"]:
        require({"graph", "access", "zones"}.issubset(changes)
                and before["pin"]["map_release"] != after["pin"]["map_release"], "stale graph dependants")
    return changes


def copy_verified(folder, root, prefix, release):
    selected, _, tree = release
    for rel, digest in tree.items():
        src = member(folder / "objects", rel)
        dest = root / prefix / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        require(not dest.exists(), "duplicate object")
        shutil.copyfile(src, dest)
        require(sha(dest) == digest, "staged object mismatch")
    return dict(selected, files={k: prefix + "/" + v for k, v in selected["files"].items()})


def exercise(previous, candidate, server, base):
    tenant, token = str(uuid.uuid4()), secrets.token_hex(32)
    now = int(time.time() * 1000)
    old, new = [verify_city(f, tenant, now-60_000, now+3_600_000) for f in (previous, candidate)]
    changed = compare(old, new)
    region = old[0]["pin"]["region_id"]
    root, state = base / "releases", base / "state"
    root.mkdir()
    state.mkdir()
    key, auth = base / "key", base / "credentials"
    for prefix, folder, release in (("old", previous, old), ("new", candidate, new)):
        write(base / prefix, copy_verified(folder, root, prefix, release))
    signer = runpy.run_path(str(HERE / "maps17-pack.py"))
    signer["openssl"]("genpkey", "-algorithm", "ED25519", "-out", key)
    key.chmod(0o600)
    write(auth, [dict(tenant_id=tenant, scope="read_only",
                      token_sha256=hashlib.sha256(token.encode()).hexdigest())])
    auth.chmod(0o600)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    addr = f"127.0.0.1:{port}"

    def fetch(path="/maps/v2/regions", payload=None, code=200):
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=90)
        try:
            conn.request("GET" if payload is None else "POST", path,
                         json.dumps(payload) if payload is not None else None,
                         {"Authorization": "Bearer "+token, "Content-Type": "application/json"})
            resp = conn.getresponse()
            require(resp.status == code and "no-store" in resp.getheader("Cache-Control", ""),
                    f"unexpected HTTP {resp.status} for {path}")
            return json.loads(resp.read())
        finally:
            conn.close()

    def probe(m, stale=False):
        lon, lat = PROBES[region]
        data = {k: m[k] for k in ("pin", "release_sha256", "mode", "cost_model")}
        response = fetch(f'/maps/v2/regions/{region}/releases/{m["pin"]["map_release"]}/snap',
                         dict(data, clock_mode="server_utc", timeout_ms=30000,
                              request=dict(coordinate=dict(lon=lon, lat=lat), radius_m=80, limit=4)),
                         409 if stale else 200)
        require(response["status"] == ("VERSION_MISMATCH" if stale else "OK"),
                "unexpected snap status " + response["status"])

    def stop(proc):
        if proc is not None and proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()

    history, signed, proc = [], [], None
    try:
        for action, file, expected in (("init", base/"old", old), ("activate", base/"new", new),
                                       ("rollback", None, old), ("restart", None, old)):
            if action != "restart":
                ticket = signer["prepare"](action, root, state, key, file)
            if action in ("init", "restart"):
                stop(proc)
                env = dict(PATH=os.environ["PATH"], SPECTOR_RUNTIME_MODE="sandbox",
                           SPECTOR_MAPS_ROOT=str(root), SPECTOR_MAPS_STATE=str(state),
                           SPECTOR_MAPS_BIND=addr, SPECTOR_MAPS_ORIGIN="http://"+addr,
                           SPECTOR_MAPS_KEYS_FILE=str(auth), SPECTOR_MAPS_PUBLIC_KEY_HEX=ticket["public_key_hex"])
                proc = subprocess.Popen([server, "--maps-v2"], env=env)
            else:
                proc.send_signal(signal.SIGHUP)
            start = time.monotonic()
            while True:
                require(proc.poll() is None and time.monotonic()-start < 300, "activation failed: "+action)
                if hashlib.sha256((state/"active.pack").read_bytes()[64:]).hexdigest() == ticket["release_sha256"]:
                    try:
                        (manifest,) = fetch()["regions"]
                        break
                    except ConnectionError:
                        pass
                time.sleep(.2)
            body, digest = signer["verify"](state/"active.pack", key)
            require(manifest["generation"] == ticket["generation"] == body["generation"]
                    and manifest["release_sha256"] == ticket["release_sha256"] == digest
                    and manifest["pin"] == expected[0]["pin"], "active selection mismatch")
            if action == "restart":
                require(body == signed[-1], "restart changed selection")
            else:
                require(body["parent_sha256"] == (history[-1]["release_sha256"] if history else None),
                        "nonlinear history")
                if action == "rollback":
                    require(body["bundle"] == signed[0]["bundle"], "inexact rollback")
                signed.append(body)
            probe(manifest)
            if history:
                probe(stale_manifest, True)
            if action in ("init", "activate"):
                stale_manifest = manifest
            history.append(dict(action=action, generation=body["generation"], release_sha256=digest,
                                elapsed_s=round(time.monotonic()-start, 3), snap="OK",
                                stale_rejected=bool(history)))
            print(region, action, "OK", flush=True)
    finally:
        stop(proc)
    return dict(schema=1, region=region, mode="sandbox", strategy="whole_region",
                pin=new[0]["pin"], previous=old[1], candidate=new[1], changed=changed, steps=history,
                published=False, production_authorized=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("previous", "candidate", "server", "report"):
        parser.add_argument("--"+name, type=Path, required=True)
    args = parser.parse_args()
    previous, candidate, report = (p.resolve() for p in (args.previous, args.candidate, args.report))
    require(not report.is_relative_to(previous) and not report.is_relative_to(candidate),
            "keep reports outside snapshots")
    with tempfile.TemporaryDirectory() as d:
        out = exercise(previous, candidate, args.server.resolve(strict=True), Path(d).resolve())
    report.parent.mkdir(parents=True, exist_ok=True)
    write(report, out)


if __name__ == "__main__":
    main()
