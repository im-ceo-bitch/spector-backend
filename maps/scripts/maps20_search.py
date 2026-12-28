#!/usr/bin/env python3
"""MAPS-20 search acceptance on a private, signed, loopback-only Maps V2 server.

Synthetic probes from a pinned OSM PBF, generated without reading the produced
search index, are scored by original object ID. These are source-recovery
regressions, not independent user queries. Frozen label checks are separate.
See maps/scripts/maps20_search.md. Uses Python 3.11+ and pyosmium 4.x.
"""
import argparse
from collections import Counter, defaultdict
from hashlib import sha256
import json
import math
from pathlib import Path
import re
import resource
import sys
import time

from maps18_city import ROOT, load, profile, require, sha, write
from maps18_qa import CASES, local_server, normalize, rank, within

VERSION = "maps20-search-1"
DIGITS = str.maketrans("0123456789", "٠١٢٣٤٥٦٧٨٩")
TAGS = {"uz-Cyrl": ("name:uz-Cyrl",), "uz-Latn": ("name:uz-Latn", "name:uz"),
        "ru": ("name:ru",), "ar": ("name:ar",), "en": ("name:en",)}
SCRIPT = {"ru": "[А-Яа-яЁё]", "uz-Cyrl": "[А-Яа-яЁёҒғҚқЎўҲҳ]",
          "uz-Latn": "[A-Za-z]", "ar": "[ء-ي]", "en": "[A-Za-z]"}
PUBLIC = ("amenity", "shop", "tourism", "leisure", "public_transport", "railway", "aeroway", "historic")
FROZEN = CASES / "search-cases.json"


def key(*parts):
    return sha256("\0".join([VERSION, *parts]).encode()).hexdigest()


def eligible(s):
    return bool(s and 5 <= len(s) <= 64 and 1 <= len(normalize(s).split()) <= 7
                and not re.search(r"[\x00-\x1f@]|https?://|\d{6}", s, re.I))


def raw_pool(pbf, bounds, locales, uz):
    import osmium as osm
    source = (osm.FileProcessor(pbf).with_locations()
              .with_filter(osm.filter.EntityFilter(osm.osm.NODE | osm.osm.WAY))
              .with_filter(osm.filter.KeyFilter("addr:housenumber", *[k for l in locales for k in TAGS[l]])))
    pool = defaultdict(list)
    w, s, e, n = bounds
    for obj in source:
        point = obj.location if obj.is_node() else obj.nodes[0].location if obj.nodes else None
        if not point or not point.valid() or not (w <= point.lon <= e and s <= point.lat <= n):
            continue
        tags = obj.tags
        if tags.get("access") == "private" or tags.get("construction") or tags.get("disused") == "yes":
            continue
        ident = ("node:" if obj.is_node() else "way:") + str(obj.id)
        house, street = tags.get("addr:housenumber"), tags.get("addr:street")
        if house and eligible(street):
            if re.fullmatch("[0-9]{1,5}", house):
                pool["number"].append((ident, street, house))
            elif uz and re.fullmatch("[0-9]{1,5}[a-zA-ZА-Яа-я]", house):
                pool["suffix"].append((ident, street, house))
        if not any(tags.get(t) for t in PUBLIC):
            continue
        for locale in locales:
            label = next((tags.get(t) for t in TAGS[locale] if tags.get(t)), None)
            if eligible(label) and re.search(SCRIPT[locale], label):
                pool[locale].append((ident, label, ""))
    return pool


def corpus(folder):
    city = load(folder / "city.json")
    region = city["pin"]["region_id"]
    locales = profile(region)["policy"]["locales"]
    pbf = folder / "inputs" / (region + ".osm.pbf")
    digest = sha(pbf)
    manifest = load(folder / "inputs/manifest.json")
    require(manifest["region"] == region and manifest["release"] == city["pin"]["map_release"]
            and any(f["file"] == pbf.name and f["sha256"] == digest for f in manifest["inputs"]),
            "OSM source pin mismatch")
    uz = region == "uz-tashkent"
    pool = raw_pool(pbf, city["bounds"], locales, uz)
    prior = load(FROZEN)[region]
    seen = {normalize(q["query"]) for q in prior}
    used, cases = set(), []

    def select(source, count, task, language=None):
        picked = 0
        for ident, text, number in sorted(pool[source], key=lambda v: key(region, task, source, v[0])):
            if ident in used:
                continue
            query, structured = text, None
            if number:
                language = ("ru" if re.search(SCRIPT["ru"], text) else "uz-Latn") if uz else (
                    "ar" if re.search(SCRIPT["ar"], text) else "en")
                query = text + " " + (number.translate(DIGITS) if task == "arabic_digits" else number)
                if task == "address_structured":
                    structured = {"street": text, "building_number": number}
            elif task == "prefix":
                if not re.search(r"[^\W\d_]{5}$", text):
                    continue
                query = text[:-2]
            token = normalize(query.translate(str.maketrans("٠١٢٣٤٥٦٧٨٩", "0123456789")))
            if not token or token in seen:
                continue
            seen.add(token)
            used.add(ident)
            req = dict(query=query, language=language, limit=5)
            if structured:
                req.update(query="", structured_address=structured, fuzzy=False)
            cases.append(dict(task=task, request=req, query=query, expected_id=ident,
                              number=number or None, label=None if number else text))
            picked += 1
            if picked == count:
                break
        require(picked == count, f"not enough {source} / {task} controls ({picked}/{count})")

    # One distinct object and normalized query per source probe. No near
    # coordinate hints. Reserve the smallest language strata first.
    for lang in sorted(locales, key=lambda t: (len(pool[t]), t)):
        select(lang, 48 // len(locales), "prefix", lang)
        select(lang, 112 // len(locales), "localized_name", lang)
    select("suffix" if uz else "number", 16, "house_suffix" if uz else "arabic_digits")
    select("number", 32, "address_structured")
    select("number", 48, "address_text")
    require(len(used) == 256, "source set size")
    cases.sort(key=lambda c: key(region, c["query"]))
    labels = [dict(task="frozen_label", request=dict(query=c["query"], language=c["language"], limit=5),
                   query=c["query"], expected_any=c["expected_any"]) for c in prior]
    require(len(labels) == 50, "unexpected reference set")
    return cases, labels, digest


def negatives(region):
    empty = [dict(query="spectorabsent" + key(region, str(i))[:16], fuzzy=False) for i in range(8)]
    invalid = [dict(query="", structured_address={"street": "test", "building_number": n})
               for n in ("12/4", "12AB", "12 4")]
    invalid += [dict(query="example", language="zz"), dict(query=""), dict(query="a" * 257)]
    return [(req, "OK") for req in empty] + [(req, "INVALID_REQUEST") for req in invalid]


def percentiles(values):
    ordered = sorted(values)
    return {name: round(ordered[math.ceil(q * len(ordered)) - 1], 3)
            for name, q in (("p50_ms", .50), ("p95_ms", .95), ("p99_ms", .99), ("max_ms", 1.))}


def stats(rows):
    return dict(count=len(rows), top1=sum(c["rank"] == 1 for c in rows),
                top5=sum(c["rank"] is not None for c in rows),
                zero_hits=sum(c["status"] == "OK" and c["hits"] == 0 for c in rows),
                failures=sum(c["status"] != "OK" for c in rows),
                statuses=dict(Counter(c["status"] for c in rows)),
                **percentiles([c["ms"] for c in rows]))


def comparison(before, current):
    """Pair identical probes by ordinal, keeping missing responses in the denominator."""
    for field in ("version", "pin", "source_pbf_sha256", "corpus_sha256", "labels_sha256"):
        require(before[field] == current[field], "baseline changed: " + field)
    old, new = before["rows"], current["rows"]
    require(len(old) == len(new) == 306, "baseline size")
    for i, (a, b) in enumerate(zip(old, new)):
        require(a["index"] == b["index"] == i and a["task"] == b["task"]
                and a["locale"] == b["locale"], "baseline row mismatch")

    def compare(pairs):
        return dict(count=len(pairs),
                    gained_top1=sum(a["rank"] != 1 and b["rank"] == 1 for a, b in pairs),
                    lost_top1=sum(a["rank"] == 1 and b["rank"] != 1 for a, b in pairs),
                    gained_top5=sum(a["rank"] is None and b["rank"] is not None for a, b in pairs),
                    lost_top5=sum(a["rank"] is not None and b["rank"] is None for a, b in pairs),
                    no_longer_empty=sum(a["status"] == "OK" and a["hits"] == 0 and b["hits"] > 0
                                        for a, b in pairs),
                    newly_empty=sum(a["hits"] > 0 and b["status"] == "OK" and b["hits"] == 0
                                    for a, b in pairs))

    pairs = list(zip(old, new))
    return dict(server_sha256=before["server_sha256"], source_identity=compare(pairs[:256]),
                prior_label_controls=compare(pairs[256:]))


def measure(folder, server):
    cases, labels, digest = corpus(folder)
    city = load(folder / "city.json")
    pin = city["pin"]
    region = pin["region_id"]
    probe_hash = sha256(json.dumps(cases, ensure_ascii=False, sort_keys=True).encode()).hexdigest()
    start = time.perf_counter()
    with local_server(folder, server) as (fetch, manifest):
        startup_s = round(time.perf_counter() - start, 2)
        require(pin == manifest["pin"], "wrong scope")
        base = {k: manifest[k] for k in ("pin", "release_sha256", "mode", "cost_model")}
        api = f'/maps/v2/regions/{region}/releases/{pin["map_release"]}/search'

        def call(req):
            t = time.perf_counter_ns()
            r = fetch(api, dict(base, request=req, clock_mode="server_utc", timeout_ms=30000))
            latency = (time.perf_counter_ns() - t) / 1e6
            require(r["pin"] == pin and r["release_sha256"] == base["release_sha256"], "release changed")
            if r["status"] != "OK":
                require(r["result"] is None, "unexpected error contents")
                return r["status"], [], latency
            result = r["result"]
            visual = manifest["visual"]
            require(result["graph_sha256"] == pin["graph_sha256"]
                    and result["gazetteer_sha256"] == visual["gazetteer_sha256"]
                    and result["overlay_sha256"] == visual["search_overlay_sha256"], "stale index")
            hits = result["hits"]
            require(len(hits) <= req.get("limit", 10)
                    and all(not h["address_verified"] and within(h["place"]["coordinate"], city["bounds"])
                            for h in hits), "unsafe search result")
            return "OK", hits, latency

        # Only the prior controls are used to warm the service. Timings include
        # serialization, authorization, HTTP and response decoding on loopback.
        for warm in labels[:10]:
            call(warm["request"])
        rows = []
        for i, case in enumerate(cases + labels):
            req = case["request"]
            status, hits, ms = call(req)
            if "expected_any" in case:
                position = rank([h["label"] for h in hits], case["expected_any"])
            else:
                position = next((j for j, h in enumerate(hits, 1)
                                 if h["place"]["id"] == case["expected_id"]), None)
            label_ok = None
            if position and case.get("label"):
                label_ok = normalize(hits[position - 1]["label"]) == normalize(case["label"])
            wrong_number = None
            if case.get("number") and hits:
                actual = hits[0]["place"]["address"]["building_number"]
                wrong_number = (actual or "").casefold() != case["number"].casefold()
            rows.append(dict(index=i, task=case["task"], locale=req["language"], status=status, rank=position,
                             hits=len(hits), label_ok=label_ok, different_or_missing_first_number=wrong_number,
                             ms=round(ms, 4)))
        controls = []
        for req, expected in negatives(region):
            status, hits, _ = call(req)
            controls.append(dict(expected=expected, status=status, passed=status == expected and not hits))
    maximum = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    source = rows[:len(cases)]
    labels_checked = [r for r in source if r["label_ok"] is not None]
    house_checked = [r for r in source if r["different_or_missing_first_number"] is not None]
    summary = stats(source)
    # Inspect availability only after all HTTP requests and after collecting
    # the child peak. Unknown and missing identities remain in the denominator.
    gazetteer = load(folder / "objects/gazetteer.json")["gazetteer"]
    require(gazetteer["graph_sha256"] == pin["graph_sha256"], "gazetteer scope")
    ids = {p["id"] for p in gazetteer["places"]}
    present = sum(case["expected_id"] in ids for case in cases)
    summary["availability"] = dict(count=len(cases), id_present=present, id_missing=len(cases)-present)
    numbered = [row for case, row in zip(cases, source)
                if case["number"] and row["task"] != "address_structured"
                and any(w.isdecimal() for w in normalize(case["query"].rsplit(" ", 1)[0]).split())]
    summary["text_addresses_with_street_digits"] = stats(numbered) if numbered else dict(count=0)
    summary.update(by_task={name: stats([r for r in source if r["task"] == name])
                            for name in sorted({r["task"] for r in source})},
                   localized_label_among_found=dict(checked=len(labels_checked),
                                                     matching=sum(r["label_ok"] for r in labels_checked)),
                   first_house_number_among_nonempty=dict(checked=len(house_checked),
                       different_or_missing=sum(r["different_or_missing_first_number"] for r in house_checked)),
                   by_locale={lang: stats([r for r in source if r["locale"] == lang])
                              for lang in sorted({r["locale"] for r in source})})
    return dict(schema=1, version=VERSION, pin=pin, source_pbf_sha256=digest, corpus_sha256=probe_hash,
                labels_sha256=sha(FROZEN), server_sha256=sha(server), user_queries=0, field_verified=False,
                largest_child_peak_mib=round(maximum / (1048576 if sys.platform == "darwin" else 1024), 2),
                startup_s=startup_s, source_identity=summary, prior_label_controls=stats(rows[len(cases):]),
                negatives=controls, rows=rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--city", type=Path, required=True)
    parser.add_argument("--server", type=Path, default=ROOT / "target/release/spector-backend")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, help="pair identical cases with an earlier server report")
    args = parser.parse_args()
    require(not args.output.exists() and not args.output.is_symlink(), "choose a new search report")
    report = measure(args.city, args.server)
    if args.baseline:
        report["compared_to"] = comparison(load(args.baseline), report)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    write(args.output, report)
    print(json.dumps({k: v for k, v in report.items() if k != "rows"}, indent=2))
    require(all(c["passed"] for c in report["negatives"]), "negative controls failed")
