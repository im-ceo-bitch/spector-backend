#!/usr/bin/env python3
"""Blinded, paired review of consented observations. No raw trip or place data."""
import argparse
import json
from pathlib import Path
from statistics import mean

from maps18_city import require
from maps20_acceptance import read, REGIONS

PROVIDERS = ("spector", "apple", "yandex")
KINDS = ("address", "building", "poi", "street", "entrance", "airport")


def template(city):
    require(city["pin"]["region_id"] in REGIONS, "unsupported region")
    return dict(schema=1, pin=city["pin"], tiles_sha256=city["objects"]["tiles"]["sha256"],
                independent_review=False, consent_confirmed=False, search=[], trips=[], device=[])


def numeric(value, lo, hi):
    return type(value) in (int, float) and lo <= value <= hi


def average(values):
    return round(mean(values), 2) if values else None


def validate_ids(rows):
    ids = [r["case"] for r in rows]
    require(all(type(n) is int and 1 <= n <= 100000 for n in ids)
            and len(ids) == len(set(ids)), "expected distinct local case numbers")


def paired(rows, key, score):
    def compare(ref):
        pairs = [(score(r[key]["spector"], r), score(r[key][ref], r))
                 for r in rows if r[key]["spector"] is not None and r[key][ref] is not None]
        return dict(cases=len(pairs), spector=average([a for a, _ in pairs]),
                    comparator=average([b for _, b in pairs]))
    return {ref: compare(ref) for ref in PROVIDERS[1:]}


def review(city, data):
    expected = template(city)
    require(set(data) == set(expected) and all(data[k] == expected[k] for k in
            ("schema", "pin", "tiles_sha256")), "different city, tiles or schema")
    search, trips, device = data["search"], data["trips"], data["device"]
    require(all(type(x) is bool for x in (data["independent_review"], data["consent_confirmed"]))
            and (not (search or trips or device) or
                 (data["independent_review"] and data["consent_confirmed"])), "missing attestations")
    for batch in (search, trips, device):
        require(isinstance(batch, list) and len(batch) <= 100000, "invalid rows")
        validate_ids(batch)
    for r in search:
        require(set(r) == {"case", "kind", "rank"} and r["kind"] in KINDS
                and set(r["rank"]) == set(PROVIDERS) and r["rank"]["spector"] is not None
                and all(v is None or (type(v) is int and 0 <= v <= 5) for v in r["rank"].values()),
                "rank 0 means a miss, null means not evaluated")
    for r in trips:
        require(set(r) == {"case", "observed_s", "eta_s", "routing_violation"}
                and numeric(r["observed_s"], 1, 86400) and type(r["routing_violation"]) is bool
                and set(r["eta_s"]) == set(PROVIDERS)
                and all(x is None or numeric(x, 1, 86400) for x in r["eta_s"].values()), "invalid trip")
    for r in device:
        require(set(r) == {"case", "iphone11", "network", "fps", "first_paint_ms"}
                and r["iphone11"] is True and r["network"] in ("offline", "wifi", "cellular")
                and numeric(r["fps"], 0, 60) and numeric(r["first_paint_ms"], 0, 600000),
                "invalid device observation")
    errors = [abs(r["observed_s"]-r["eta_s"]["spector"]) for r in trips if r["eta_s"]["spector"] is not None]
    return dict(region=city["pin"]["region_id"], live_authorized=False, requires_manual_review=True,
                search_count=len(search), search_remaining=max(0, 200-len(search)),
                top5_count=sum(r["rank"]["spector"] > 0 for r in search),
                paired_top5_percent=paired(search, "rank", lambda value, _: 100*int(value > 0)),
                completed_trips=len(trips), missing_eta=len(trips)-len(errors), eta_mae_s=average(errors),
                trips_remaining=max(0, 50-len(trips)), routing_violations=sum(r["routing_violation"] for r in trips),
                paired_mae_seconds=paired(trips, "eta_s", lambda x, r: abs(x-r["observed_s"])),
                device_runs=len(device), device_outside_target=sum(r["fps"] < 55 or
                r["first_paint_ms"] > 2000 for r in device))


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--city", type=Path, required=True)
    ap.add_argument("--observations", type=Path, help="omit to generate a blank form")
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args()
    city = read(args.city / "city.json")
    result = review(city, read(args.observations)) if args.observations else template(city)
    with args.out.open("x", encoding="utf-8") as stream:
        json.dump(result, stream, indent=2, allow_nan=False)
        stream.write("\n")
