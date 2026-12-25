# MAPS-01 validation — 2026-12-25
Actual local Linux validation, from backend archive SHA-256
73352153d642e7225645bcda0a6313cd82d1e1506de7af827d3a29a1fcc6668f.
Rust 1.100.1 (exact repository toolchain), debug profile without debug symbols;
2 cargo build jobs. Not MacBook or production measurements.

| Executed check | Result |
|---|---|
| cargo test --locked -p spector-map-data | PASS: 1 unit + 8 integration tests |
| cargo clippy --locked -p spector-map-data --all-targets -- -D warnings | PASS |
| cargo fmt --all -- --check | PASS |
| cargo check --locked -p spector-road-graph -p spector-geocoding -p spector-maps-delivery | PASS |
| python3 scripts/maps-region-test.py | PASS: 6 offline tests |
| pyosmium packer fixture | PASS: 3 nodes + 1 way exactly encoded, original IDs |
| Verify dated GCC PBF input | PASS: observed 258987906 bytes and pinned SHA-256; header timestamp 2026-12-24T21:21:14Z |
| Overture pinned 2026-12-16.0 TLS regional extraction | PASS: 39,671 CDLA-only places; real data |
| Overture Rust independent catalog import | PASS: 39,671 unique / 0 duplicates |
| Osmium smart, complete_ways and getid on GCC | STOPPED by 3 GiB sampled RSS budget; not suitable default for this Mac |
| Rust sparse OSM selection | PASS: 1,038,072 inside nodes, 1,054,073 requested nodes, 232,292 ways, 851 relations, 345 selected restriction relations |
| pyosmium streaming encode | PASS: exactly matching counts; 10,124,116 bytes |
| Final source bundle hashes and ZIP CRC | PASS: PBF and GeoParquet byte size and SHA-256 match manifest; separate ZIP 14,625,183 bytes |

## Regional prep timings
These are individual **sampled** process-group RSS peaks, not hard caps.
| Stage | Seconds | Peak RSS bytes |
|---|---:|---:|
| Overture regional extraction | 24.854 | 642334720 |
| Rust sparse selection (debug) | 102.950 | 61906944 |
| pyosmium packer | 12.433 | 2052235264 |

Observed OSM source SHA-256:
4b826b1125f85268558a9c3be5adf24f621020177406bd6bc94f33546f8ac0eb.
Prepared regional PBF SHA-256:
c91b93f749d0460839d7a8835bdb762d71a9490ea56186f0e024e296a051345e.
Prepared regional places GeoParquet SHA-256:
3a7de9e03a36f9be5fc85cf0165e70036cbb8b96f2f582407a512060765c3f58.
Separate data ZIP SHA-256:
34e2ce7e8f67c28ae97a1788dac3690f4b790b639332be8892391567c201a6c4.

Data is a real but limited Riyadh/RUH bbox. Geofabrik GCC input is multiple
countries. Overture output is only places records with all sources explicitly
CDLA; the other upstream license categories are excluded. Expected full
candidate: 1,326,887 records before any import deduplication.
No Overture full-theme national dataset, real-world route/pickup correctness,
iOS build, MacBook execution, live Cloudflare service, or data completeness
claim; no deploy or activation in user's environment.

## Real combined catalog import

Import PASS: 1,326,887 unique records, 0 duplicates, 0 missing way-node references. 1,317 unresolved general relation member references under boundary-tolerant import; not all relations are complete.
Manifest fingerprint: `821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268`.

## Real combined catalog audit
Integrity gate: PASS. No activation requested; no active pointer created.
Normalized records digest: `63ac60448841df23e8c92b33260ff44e47689533ef6b58652ee446144b76d57a`.

| Actual source inventory | Count |
|---|---:|
| OSM nodes | 1,054,073 |
| OSM nodes inside pilot rectangle | 1,038,072 |
| OSM nodes outside (reference-complete spillover) | 16,001 |
| OSM ways | 232,292 |
| OSM highway-tagged ways (not a count of driveable edges) | 122,256 |
| OSM relations | 851 |
| Selected turn restriction relations | 345 |
| Missing selected restriction member references | 0 |
| OSM entrance nodes | 614 |
| OSM features with address tags | 71,687 |
| OSM features with explicit name:ar | 7,188 |
| OSM features with explicit name:en | 41,213 |
| Overture CDLA-only places | 39,671 |

The observed OSM coordinate envelope extends west to 38.26878
and east to 49.40841; spillover is retained
for reference integrity, not claimed as usable routing coverage. 1,317 general
relation member references remain unresolved; no selected turn restriction
member or way node is missing. Validate actual restriction semantics and
boundary routing in MAPS-03; verify multipolygons and conflation in MAPS-02.

| Actual combined catalog operation | Seconds | Sampled peak child group RSS |
|---|---:|---:|
| manifest | 0.207 | 1396736 bytes |
| sync | 111.204 | 811814912 bytes |
| audit | 48.114 | 755519488 bytes |

Normalized redb logical file: 1,139,982,336 bytes; allocated disk usage approximately 704 MiB for catalog on the Linux filesystem. MacBook/APFS storage and peak RSS may differ. No national dataset build, real-world routing test, hardware deployment or business KPI validated. Deterministic digest tested with synthetic independent import order; full regional catalog independently re-imported only once (repeat run not measured).
