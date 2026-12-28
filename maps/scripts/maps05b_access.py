#!/usr/bin/env python3
"""Audit each card doorway via the signed loopback-only V2 pickup endpoint.

True denotes a linked road candidate among the bounded results. False denotes
no such returned candidate, including when search was truncated. Neither value
indicates access, safety or stopping permission.
"""
import argparse
import json
from pathlib import Path
import tempfile
import time

from maps05b_cards import load_cards
from maps18_city import ROOT, require, sha
from maps18_qa import local_server, within

RADIUS_M = 250
LIMIT = 12


def matches(candidate, site, door, bounds):
    node, lon, lat, kind = door
    point = candidate["mapped_point"]
    return (candidate["evidence"] == "nearby_mapped_entrance"
            and candidate["source_place_id"] == node and site in candidate["linked_site_ids"]
            and candidate["entry_kind"] == kind and candidate["requires_local_confirmation"] is True
            and point is not None and within(point, bounds)
            and round(point["lon"], 7) == lon and round(point["lat"], 7) == lat
            and within(candidate["road"]["coordinate"], bounds)
            and 0 <= candidate["passenger_offset_m"] <= RADIUS_M
            and 0 <= candidate["evidence_to_road_m"] <= RADIUS_M)


def audit(fetch, manifest, cards, digest):
    pin, bounds = manifest["pin"], manifest["bounds"]
    region, visual = pin["region_id"], manifest["visual"]
    require("pickup" in manifest["capabilities"] and cards["region"] == region
            and cards["graph_sha256"] == pin["graph_sha256"]
            and cards["archive_sha256"] == visual["version"]
            and visual["access_sha256"], "wrong pickup release")
    base = {k: manifest[k] for k in ("pin", "release_sha256", "mode", "cost_model")}
    path = f'/maps/v2/regions/{region}/releases/{pin["map_release"]}/pickup'
    entries = {}
    total = linked = truncated = 0
    start = time.monotonic()
    for site, doors in cards["entrances"].items():
        by_door = entries[site] = {}
        for door in doors:
            node, lon, lat, kind = door
            coord = dict(lon=lon, lat=lat)
            require(within(coord, bounds) and node not in by_door and
                    kind in ("main_entrance", "entrance"), "unexpected doorway")
            data = dict(site_id=site, coordinate=coord, radius_m=RADIUS_M, limit=LIMIT)
            reply = fetch(path, dict(base, request=data, clock_mode="server_utc", timeout_ms=30000))
            require(reply["status"] == "OK" and reply["pin"] == pin
                    and reply["release_sha256"] == manifest["release_sha256"], "invalid pickup result")
            result = reply["result"]
            require(result["graph_sha256"] == pin["graph_sha256"]
                    and result["gazetteer_sha256"] == visual["gazetteer_sha256"]
                    and result["access_sha256"] == visual["access_sha256"]
                    and result["site_status"] == "linked_entrances"
                    and result["stopping_permission_verified"] is False
                    and result["pedestrian_access_verified"] is False
                    and result["curb_side_verified"] is False
                    and len(result["candidates"]) <= LIMIT, f"bad pickup evidence at {site}/{node}")
            by_door[node] = any(matches(c, site, door, bounds) for c in result["candidates"])
            total += 1
            linked += by_door[node]
            truncated += result["candidate_search_truncated"]
            if total == 25 or total % 250 == 0:
                print(region, total, "queries", round(time.monotonic()-start, 2), "s", flush=True)
    require(total > 0, "no entrance data")
    return dict(schema=1, region=region, cards_sha256=digest, graph_sha256=pin["graph_sha256"],
                access_sha256=visual["access_sha256"], radius_m=RADIUS_M, limit=LIMIT,
                counts=dict(sites=len(entries), entrances=total, linked=linked, truncated=truncated),
                stopping_permission_verified=False, pedestrian_access_verified=False, entries=entries)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--city", type=Path, required=True, help="MAPS-18 city folder")
    parser.add_argument("--cards", type=Path, required=True, help="Card folder for this city")
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/spector-backend")
    args = parser.parse_args()
    digest = sha(args.cards / "cards.json")
    cards = load_cards(args.city, args.cards)
    with local_server(args.city, args.server) as (fetch, manifest):
        result = audit(fetch, manifest, cards, digest)
    require(digest == sha(args.cards / "cards.json"), "cards changed during audit")
    with tempfile.TemporaryDirectory(dir=args.cards) as tmp:
        out = Path(tmp) / "access-audit.json"
        out.write_text(json.dumps(result, separators=(",", ":"), sort_keys=True), encoding="utf-8")
        print(result["region"], result["counts"], out.stat().st_size, "bytes")
        out.replace(args.cards / out.name)


if __name__ == "__main__":
    main()
