#!/usr/bin/env python3
"""Independent structural gate for a pinned MAPS-02 private artifact.
Usage: python3 maps/scripts/maps-fusion-verify.py ARTIFACT REPORT [--audit MAPS01_AUDIT]
No network or extra Python dependencies. This does not validate real POI truth.
"""
import argparse
import collections
import hashlib
import json
from pathlib import Path


def require(condition, message):
    if not condition:
        raise ValueError(message)


def sha_file(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify(path, receipt, audit=None):
    require(path.stat().st_size == receipt["artifact_bytes"], "artifact size mismatch")
    require(sha_file(path) == receipt["artifact_sha256"], "artifact hash mismatch")
    data = json.loads(path.read_bytes())
    r = data["report"]
    require(r == receipt["report"], "report not bound to artifact")
    require(r["schema_version"] == 1 and r["algorithm"] == "spector-fusion-v1", "unsupported schema")
    version_input = [r["algorithm"], r["region"], r["release"], r["manifest_sha256"], r["normalized_records_sha256"]]
    if "fusion_policy_sha256" in r:
        digest = r["fusion_policy_sha256"]
        require(isinstance(digest, str) and len(digest) == 64
                and all(c in "0123456789abcdef" for c in digest), "invalid policy digest")
        version_input.append(digest)
    version = "fusion-v1:" + hashlib.sha256(json.dumps(version_input, ensure_ascii=False, separators=(",", ":")).encode()).hexdigest()
    require(r["fusion_version_id"] == version, "version mismatch")
    sources = {i["dataset"]: i for i in r["source_manifest"]["inputs"]}
    if audit is not None:
        for k in ("manifest_sha256", "normalized_records_sha256", "region", "release"):
            require(r[k] == audit[k], f"MAPS-01 audit mismatch: {k}")
        require(r["input_records"] == audit["total_records"], "input records mismatch")
        for k, v in audit["datasets"].items():
            require(r["inventory"][k]["records"] == v["records"], "dataset count mismatch")
            require(r["inventory"][k]["kinds"] == v["kinds"], "source kind count mismatch")
            require(r["inventory"][k]["osm_roads_preserved"] == v["osm_highway_ways"], "OSM road count changed")
    def source(s):
        i = sources[s["dataset"]]
        provider = {"open_street_map": "osm", "overture": "overture"}[i["provider"]]
        ident = json.dumps([provider, s["kind"], s["id"]], ensure_ascii=False, separators=(",", ":"))
        require(s["source_identity"] == "spmap:" + hashlib.sha256(ident.encode()).hexdigest(), "source identity incorrect")
        return provider
    entities = {}
    provider_counts = collections.Counter()
    canonical_counts = collections.Counter()
    for e in data["entities"]:
        s = e["source"]
        provider = source(s)
        provider_counts[provider] += 1
        ident = s["source_identity"]
        require(ident not in entities, "duplicate source entity")
        entities[ident] = e
        canonical_counts[e["canonical_id"]] += 1
    edges = set()
    degrees = collections.Counter()
    links = {}
    reviews = collections.Counter()
    for e in data["decisions"]:
        a, b = e["osm_source_identity"], e["overture_source_identity"]
        require((a, b) not in edges, "duplicate evidence pair")
        edges.add((a, b))
        degrees.update((a, b))
        require(source(entities[a]["source"]) == "osm" and source(entities[b]["source"]) == "overture", "invalid source roles")
        if e["decision"] == "link":
            require(e["reason"] == "mutual_unique_exact", "invalid link reason")
            require(e["evidence"]["name"] == "normalized_exact" and e["evidence"]["category"] == "compatible"
                    and not e["evidence"]["observed_inside_area"]
                    and e["evidence"]["point_distance_mm"] <= r["auto_radius_m"] * 1000, "invalid link evidence")
            require(a not in links and b not in links, "non one-to-one link")
            links[a] = a
            links[b] = a
        else:
            require(e["decision"] == "review", "unknown decision")
            reviews[e["reason"]] += 1
    for ident, e in entities.items():
        require(e["canonical_id"] == links.get(ident, ident), "incorrect canonical identity")
        if ident in links:
            require(degrees[ident] == 1, "ambiguous auto-linked entity")
            require(e["resolution"] == ("linked_anchor" if links[ident] == ident else "linked_alias"), "incorrect link state")
        else:
            require(e["resolution"] == ("unlinked_review" if degrees[ident] else "unlinked"), "incorrect review state")
    s = r["stats"]
    require(len(links) == s["auto_linked_pairs"] * 2, "link count mismatch")
    require(len(edges) == s["evidence_pairs"] and sum(reviews.values()) == s["review_pairs"], "evidence count mismatch")
    require(dict(reviews) == s["review_reasons"], "review reason mismatch")
    require(provider_counts["osm"] == s["osm_points"] + s["osm_review_areas"], "OSM entity count mismatch")
    require(provider_counts["overture"] == s["overture_points"], "Overture entity count mismatch")
    require(s["osm_unlinked"] + s["overture_unlinked"] + len(links) == len(entities), "unlinked count mismatch")
    require(len(canonical_counts) == s["unique_canonical_entities"], "canonical entity count mismatch")
    require(all(1 <= n <= 2 for n in canonical_counts.values()), "invalid canonical cardinality")
    groups = collections.Counter()
    group_records = collections.Counter()
    for g in data["duplicate_reviews"]:
        require(g["decision"] == "review_only", "duplicate group was merged")
        require(len(g["sources"]) >= 2, "empty duplicate group")
        for ref in g["sources"]:
            require(source(ref) == "osm", "non-OSM duplicate group")
        groups[g["kind"]] += 1
        group_records[g["kind"]] += len(g["sources"])
    ds = r["duplicate_stats"]
    for t, n, m in (("same_structured_address", "address_review_groups", "address_records_in_groups"), ("same_closed_building_node_ring", "building_topology_review_groups", "building_ways_in_groups")):
        require(groups[t] == ds[n] and group_records[t] == ds[m], "duplicate group count mismatch")
    return {"integrity_gate":"passed", "artifact_sha256":receipt["artifact_sha256"], "fusion_version_id":r["fusion_version_id"],
            "input_records":r["input_records"], "entities":len(entities), "canonical_entities":len(canonical_counts),
            "accepted_one_to_one_links":s["auto_linked_pairs"], "review_pairs":s["review_pairs"],
            "duplicate_review_groups":sum(groups.values()), "maps01_audit_compared":audit is not None,
            "not_validated":["ground-truth POI identity", "address or building correctness", "routing legality", "license rights beyond source declarations"]}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("artifact", type=Path)
    p.add_argument("receipt", type=Path)
    p.add_argument("--audit", type=Path)
    args=p.parse_args()
    print(json.dumps(verify(args.artifact,json.loads(args.receipt.read_bytes()),
                            json.loads(args.audit.read_bytes()) if args.audit else None),ensure_ascii=False,indent=2))

if __name__ == "__main__":
    main()
