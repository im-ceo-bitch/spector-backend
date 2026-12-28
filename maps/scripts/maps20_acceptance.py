#!/usr/bin/env python3
"""Reconcile package QA against both pinned cities. Never grants live service."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import re
import sys

from maps18_city import profile, require, sha

REGIONS = ("uz-tashkent", "sa-riyadh-ruh")


def read(path):
    def unique(items):
        obj = dict(items)
        require(len(items) == len(obj), "duplicate JSON key")
        return obj
    return json.loads(path.read_bytes(), object_pairs_hook=unique,
                      parse_constant=lambda _: (_ for _ in ()).throw(ValueError("nonfinite field")))


def keyed(rows):
    require(len(rows) == 2 and {x["region"] for x in rows} == set(REGIONS), "expected two pilots")
    return {x["region"]: x for x in rows}


def percentile(samples):
    require(samples and all(type(x) in (int, float) and math.isfinite(x) and x >= 0 for x in samples),
            "invalid timings")
    return sorted(samples)[(95*len(samples)+99)//100-1]


def searches(report, pin, mobile=False):
    require(report["pin"] == pin and report["field_verified"] is False and report["user_queries"] == 0
            and report["source_pbf_sha256"] == profile(pin["region_id"])["osm"]["output_sha256"]
            and report["version"] == "maps20-search-1", "foreign search evidence")
    rows = [x for x in report["rows"] if x["task"] != "frozen_label"]
    require(len(rows) >= 200 and [x["index"] for x in rows] == list(range(len(rows)))
            and all(x["status"] == "OK" and 0 <= x["hits"] <= (12 if mobile else 5) and
                    (x["rank"] is None or 1 <= x["rank"] <= min(5, x["hits"])) for x in rows),
            "invalid search records")
    require(len(report["negatives"]) >= (8 if mobile else 14)
            and all(x["passed"] is True for x in report["negatives"]), "failed negative controls")
    summary = report["source_identity"]
    metrics = dict(count=len(rows), top1=sum(x["rank"] == 1 for x in rows),
                   top5=sum(x["rank"] is not None for x in rows),
                   zero_hits=sum(x["hits"] == 0 for x in rows),
                   p95_ms=round(percentile([x["ms"] for x in rows]), 3))
    require(all(summary[k] == v for k, v in metrics.items())
            and summary["first_house_number_among_nonempty"]["different_or_missing"] == 0
            and all(x["different_or_missing_first_number"] is not True for x in rows),
            "house number mismatch or inconsistent totals")
    if mobile:
        a = summary["availability"]
        require(a["card_present"] + a["card_missing"] == a["count"] == len(rows)
                and a["present_without_prefix_key"] + a["has_prefix_key"] == a["card_present"],
                "index audit mismatch")
        metrics.update(offline_index=a)
    return metrics


def road(row, pin):
    require(row["region"] == pin["region_id"] and row["release"] == pin["map_release"]
            and row["pin"] == pin["graph_sha256"], "foreign graph")
    serial, rows, concurrent = row["serial"], row["rows"], row["parallel"]
    require(len(rows) == serial["attempted"] >= 500 and [x["index"] for x in rows] == list(range(len(rows)))
            and len({(x["from"], x["to"]) for x in rows}) == len(rows), "duplicate or missing road pairs")
    counts = Counter(x["status"] for x in rows)
    ok = [x for x in rows if x["status"] == "ok"]
    require(counts == serial["statuses"] and len(ok) == serial["verified"] > 0
            and all(x["segments"] > 0 and x["distance_m"] > 0 and x["static_seconds"] > 0 for x in ok)
            and sum(x["segments"] for x in ok) == serial["checked_segments"], "unverified routes")
    for name, set_rows in (("all", rows), ("success", ok)):
        require(percentile([x["elapsed_us"] for x in set_rows]) / 1000 == serial[name]["p95_ms"],
                "inconsistent route latency")
    require(concurrent["workers"] >= 2 and concurrent["differences"] == 0 and
            [x["index"] for x in concurrent["rows"]] == list(range(0, len(rows), 9)),
            "missing concurrent checks")
    concurrent_p95 = percentile([x["elapsed_us"] for x in concurrent["rows"]]) / 1000
    require(concurrent_p95 == concurrent["summary"]["all"]["p95_ms"],
            "inconsistent concurrent latency")
    for repeat in concurrent["rows"]:
        require(all(rows[repeat["index"]][k] == repeat[k] for k in
                    ("from", "to", "status", "segments", "distance_m", "static_seconds")),
                "nonrepeatable route")
    return dict(attempts=len(rows), statuses=dict(counts), verified_segments=serial["checked_segments"],
                p95_all_ms=serial["all"]["p95_ms"], p95_success_ms=serial["success"]["p95_ms"],
                repeats=len(concurrent["rows"]), workers=concurrent["workers"], p95_parallel_ms=concurrent_p95,
                process_peak_kib=row["process_peak_kib"])


def lifecycle(report, city):
    pin = city["pin"]
    require(report["pin"] == pin and report["region"] == pin["region_id"] and report["mode"] == "sandbox"
            and report["published"] is False and report["production_authorized"] is False
            and report["strategy"] == "whole_region" and report["changed"] == ["tiles"]
            and report["candidate"] == {k: x["sha256"] for k, x in city["objects"].items()}
            and set(report["previous"]) == set(report["candidate"])
            and [k for k, v in report["previous"].items() if v != report["candidate"][k]] == ["tiles"],
            "wrong release rehearsal")
    history = report["steps"]
    require([x["action"] for x in history] == ["init", "activate", "rollback", "restart"]
            and [x["generation"] for x in history] == [1, 2, 3, 3]
            and [x["stale_rejected"] for x in history] == [False, True, True, True]
            and all(x["snap"] == "OK" for x in history), "missing release steps")
    refs = [x["release_sha256"] for x in history]
    require(all(re.fullmatch("[0-9a-f]{64}", x) for x in refs) and len(set(refs[:3])) == 3
            and refs[2] == refs[3], "unexpected generation reuse")
    return "sandbox_tiles_rollback_restart_verified"


def assess(folder, cities):
    roads, eta = read(folder/"road-acceptance.json"), read(folder/"eta.json")
    require(roads["field_truth"] is False and eta["scope"] == "operator_preview_without_inputs",
            "this evidence profile only accepts lab measurements")
    results = {}
    routes, forecasts = keyed(roads["regions"]), keyed(eta["regions"])
    for region in REGIONS:
        city = read(cities/region/"city.json")
        pin = city["pin"]
        require(pin["region_id"] == region and city["quality"] == "engineering_only", "invalid scope")
        for entry in city["objects"].values():
            root = (cities/region/"objects").resolve()
            path = root/entry["path"]
            require(path.is_relative_to(root) and path == path.resolve(strict=True)
                    and sha(path) == entry["sha256"], "city object mismatch")
        server = read(folder/(region+"-search.json"))
        local = read(folder/(region+"-atlas.json"))
        require(server["corpus_sha256"] == local["corpus_sha256"], "different search corpora")
        api, atlas = searches(server, pin), searches(local, pin, True)
        routing = road(routes[region], pin)
        release = lifecycle(read(folder/(region+"-release.json")), city)
        forecast = forecasts[region]
        require(forecast["graph_sha256"] == pin["graph_sha256"] and forecast["time_model"] == "static"
                and forecast["reason"] == "no_verified_probes" and forecast["promotion"] is False
                and forecast["mae_seconds"] is None and forecast["coverage"] == 0
                and forecast["supplied_probes"] == forecast["supplied_field_outcomes"] == 0,
                "invalid empty-input ETA")
        gaps = ["independent_search_queries_0_of_200", "consented_field_trips_0_of_50",
                "physical_iphone_11_not_measured", "live_eta_unverified", "external_comparison_missing"]
        if api["p95_ms"] > 200:
            gaps.append("search_p95_above_200_ms")
        if routing["p95_all_ms"] > 500:
            gaps.append("routing_p95_above_500_ms")
        if routing["p95_parallel_ms"] > 500:
            gaps.append("parallel_routing_p95_above_500_ms")
        if routing["statuses"].get("ok", 0) != routing["attempts"]:
            gaps.append("unresolved_directed_pairs")
        if atlas["offline_index"]["card_missing"]:
            gaps.append("offline_card_gaps")
        if forecast["airport_request"] != "static":
            gaps.append("airport_eta_"+forecast["airport_request"])
        results[region] = dict(pin=pin, release=release, source_search=api, atlas_linux=atlas,
                               directed_core=routing, eta=forecast["time_model"],
                               airport_eta=forecast["airport_request"], blockers=gaps)
    return dict(schema=1, verdict="lab_only", live_authorized=False,
                independent_comparison=False, national_scope="overview_only", regions=results)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("evidence", "cities", "out"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--require-live", action="store_true", help="return 2 when field sign-off is absent")
    args = parser.parse_args()
    require(not args.out.exists() and not args.out.is_symlink(), "use a fresh output path")
    result = assess(args.evidence, args.cities)
    with args.out.open("x", encoding="utf-8") as output:
        json.dump(result, output, indent=2, sort_keys=True, allow_nan=False)
        output.write("\n")
    print(result["verdict"])
    return 2 if args.require_live and not result["live_authorized"] else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (KeyError, ValueError, OSError, TypeError) as error:
        sys.exit("Invalid or incomplete evidence: "+str(error))
