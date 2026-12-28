#!/usr/bin/env python3
"""Exercise selected-object cards through the signed city HTTP API."""
import argparse
import json
from pathlib import Path

from maps18_city import ROOT, require, write
from maps18_qa import local_server, within

# Frozen source references, independent of the response and of the web bundle.
# A changed source object must be reviewed when adopting a newer city extract.
PROBES = {
    "uz-tashkent": {
        "address": ("relation:10463661", 69.35945446, 41.2988076,
                    "Tuzel 1 mavzesi", "37a", "node:6657004277"),
        "alternative": ("relation:13770749", 69.2986541, 41.2554948, "node:9486852885"),
        "overture": ("overture:000221d2-3c63-4320-9555-66e8ac43d8af", 69.26208548, 41.29488635),
    },
    "sa-riyadh-ruh": {
        "address": ("way:334204107", 46.72819295, 24.78519735,
                    "طريق الدائري الشرقي", "6623", "node:14411698500"),
        "alternative": ("way:129620151", 46.85603765, 24.7497385, "node:14508234770"),
        "overture": ("overture:00068b78-df2e-4f89-a836-44d3a144646e", 46.64077, 24.48993),
    },
}


def measure(fetch, m):
    pin, visual = m["pin"], m["visual"]
    region = pin["region_id"]
    cases = PROBES[region]
    path = f'/maps/v2/regions/{region}/releases/{pin["map_release"]}/'
    base = {k: m[k] for k in ("pin", "release_sha256", "mode", "cost_model")}
    require(fetch(path + "manifest") == m, "manifest mismatch")
    counts = {}

    def post(op, payload, expected="OK"):
        request = dict(base, clock_mode="server_utc", timeout_ms=30000, request=payload)
        r = fetch(path + op, request)
        counts[op] = counts.get(op, 0) + 1
        require(r["pin"] == pin and r["release_sha256"] == m["release_sha256"], "foreign response")
        require(r["status"] == expected, f'{op}: {r["status"]}, expected {expected}')
        result = r["result"]
        if expected != "OK":
            require(result is None, "data returned for invalid request")
            return r["status"]
        require(result["graph_sha256"] == pin["graph_sha256"] and
                result["gazetteer_sha256"] == visual["gazetteer_sha256"], "stale geocoding data")
        if op != "pickup":
            require(result["overlay_sha256"] == visual["search_overlay_sha256"], "overlay mismatch")
        return result

    def check_unverified(obj):
        require(obj["stopping_permission_verified"] is False and
                obj["pedestrian_access_verified"] is False and
                obj["access_sha256"] == visual["access_sha256"], "invalid access evidence")

    def select(ident, lon, lat, door=None):
        result = post("reverse", dict(coordinate=dict(lon=lon, lat=lat), selected_place_id=ident,
                                      radius_m=50, limit=1))
        selection = result["selection"]
        require(not result["address_verified"] and selection["status"] == "found", f"lost {ident}")
        card = selection["card"]
        check_unverified(card)
        require(card["id"] == ident and card["label"] and card["anchor_distance_m"] < 1 and
                within(card["coordinate"], m["bounds"]), "selection identity or position mismatch")
        require(card["address_verified"] is False and card["address"].get("unit") is None,
                "address asserted or unit exposed")
        expected = [(door, "main_entrance")] if door else []
        entries = card["mapped_entrances"]
        require(not card["entrances_truncated"] and
                [(e["id"], e["kind"]) for e in entries] == expected and
                all(within(e["coordinate"], m["bounds"]) for e in entries), "wrong site entrances")
        return card

    ident, lon, lat, street, number, door = cases["address"]
    coord = dict(lon=lon, lat=lat)
    address = dict(street=street, building_number=number)
    hits = post("search", dict(query="", structured_address=address, near=coord,
                               radius_m=100, fuzzy=False, limit=10))["hits"]
    require(any(h["place"]["id"] == ident for h in hits) and all(
        not h["address_verified"] and all(h["place"]["address"][k] == v for k, v in address.items())
        for h in hits), "structured search did not return the exact mapped address")
    card = select(ident, lon, lat, door)
    require(card["source"]["license"] == "ODbL-1.0" and
            card["address_evidence"] == "street_and_number" and
            all(card["address"][k] == v for k, v in address.items()), "incorrect selected address")

    plain = post("reverse", dict(coordinate=coord))
    require("selection" not in plain and plain["places"] and not plain["address_verified"],
            "ordinary reverse changed")
    for absent in ("node:9223372036854775807", cases["alternative"][0]):
        result = post("reverse", dict(coordinate=coord, selected_place_id=absent, radius_m=50))
        require(result["selection"] == {"status": "not_found"} and result["places"],
                "nearby object substituted for absent or distant selection")
    malformed = post("reverse", dict(coordinate=coord, selected_place_id="way:001"),
                     "INVALID_REQUEST")
    overture = None
    if visual["search_overlay_sha256"]:
        other = select(*cases["overture"])
        require(other["source"]["license"] == "CDLA-Permissive-2.0" and
                other["source"]["provider_attribution"], "missing Overture provenance")
        overture = dict(id=other["id"], dataset=other["source"]["dataset"],
                        address_evidence=other["address_evidence"])

    pickups = []
    if "pickup" in m["capabilities"]:
        for site in (card, select(*cases["alternative"])):
            entry = site["mapped_entrances"][0]
            answer = post("pickup", dict(coordinate=entry["coordinate"], site_id=site["id"],
                                         radius_m=250, limit=12))
            check_unverified(answer)
            candidates = answer["candidates"]
            require(answer["site_status"] == "linked_entrances" and not answer["curb_side_verified"]
                    and all(c["requires_local_confirmation"] for c in candidates), "unsafe pickup claim")
            linked = [c for c in candidates if site["id"] in c["linked_site_ids"]]
            require(all(c["source_place_id"] == entry["id"] and
                        c["evidence"] == "nearby_mapped_entrance" for c in linked), "foreign pickup")
            pickups.append(dict(site_id=site["id"], entrance=entry["id"], candidates=len(candidates),
                                linked=len(linked), walking=[c["walking"]["status"] for c in linked],
                                fallback_required=answer["fallback_required"]))
        require(any(p["linked"] for p in pickups), "no candidate linked to either mapped site")
    return dict(schema_version=1, pin=pin, release_sha256=m["release_sha256"],
                engineering_only=True, navigation_verified=False,
                summary=dict(region=region, requests=counts, selected_place_id=ident,
                             exact_search_hits=len(hits), mapped_entrance=door, overture=overture,
                             invalid_id=malformed, unknown_and_distant="not_found",
                             linked_pickups=sum(p["linked"] for p in pickups)),
                evidence=dict(address=address, address_verified=False, pickups=pickups,
                              stopping_permission_verified=False, pedestrian_access_verified=False))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--city", required=True, type=Path)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/spector-backend")
    args = parser.parse_args()
    require(not args.report.exists() and not args.report.is_symlink(), "use a new report file")
    with local_server(args.city, args.server) as (fetch, manifest):
        report = measure(fetch, manifest)
    args.report.parent.mkdir(parents=True, exist_ok=True)
    write(args.report, report)
    print(json.dumps(report["summary"], ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
