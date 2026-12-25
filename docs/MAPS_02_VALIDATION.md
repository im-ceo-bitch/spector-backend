# MAPS-02 validation — Saudi Arabia / Riyadh + RUH
2026-12-26. Actual data, not synthetic coverage claims.

## Pinned source and deterministic result
Source catalog: sa-riyadh-ruh / 2026-12-24-map01.
Manifest SHA-256: 821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268.
MAPS-01 normalized-record SHA-256:
63ac60448841df23e8c92b33260ff44e47689533ef6b58652ee446144b76d57a
(unchanged in MAPS-02).
Fusion version:
fusion-v1:b4dce1c59da5d647084a576a0483adf906310f37b9f5a0b3b34b000ba1ecb9c1.
Artifact SHA-256:
cdce9cb7752efeb97373d8479c70d1dcafdf1b0c4d22fd896d8ce73ed543c07d.
Artifact size: 16,835,054 bytes. Full independent second execution on the same
immutable catalog produced byte-identical artifact AND receipt. This is not a
second import with freshly downloaded data.

| Observation | Actual count |
|---|---:|
| Total original records preserved | 1,326,887 |
| OSM records | 1,287,216 |
| Overture CDLA-only places | 39,671 |
| OSM roads (highway-tagged ways) | 122,256 |
| OSM entrance nodes | 614 |
| OSM address-tagged features | 71,687 |
| OSM building-tagged features | 92,144 |
| OSM semantic point candidates | 7,660 |
| OSM named valid simple area candidates | 2,950 |
| OSM named areas invalid/unresolved, not indexed | 3 |
| OSM structured addresses indexed with full exact key | 162 |
| Closed building way rings indexed | 91,770 |
| Spatial candidate evaluations | 55,451 |
| Evidence pairs | 587 |
| Rule-accepted one-to-one POI links | 115 |
| Evidence pairs requiring review | 472 |
| Retained source entity rows | 50,281 |
| Canonical identity rows (distinct IDs) | 50,166 |
| Unlinked OSM entity rows | 10,495 |
| Unlinked Overture entity rows | 39,556 |
| Structured address review groups | 1 (2 records) |
| Exact identical building topology review groups | 0 |

Review reasons: 181 area containment, 159 unknown category, 54 category
conflict, 31 distance, 29 source quality/lifecycle, 13 fuzzy name, 5 ambiguous
competitors. Counts are evidence pairs, not distinct incorrect objects.
No exact duplicate closed building node rings found; this is not a statement
that all building geometries are deduplicated. Overture points without a mapped
crosswalk category: 26,038; OSM eligible places without comparable names:
3,102. These are coverage gaps, not false-positive/false-negative labels.
The 115 links are algorithmically accepted, not field-verified ground truth.

## Executed validation
- Rust 1.100.1 x86_64 Linux, locked offline dependencies.
- cargo fmt -p spector-map-data; cargo test -p spector-map-data --locked
  --offline: 20 tests passed (11 unit + 9 integration).
- cargo clippy -p spector-map-data --all-targets --locked --offline -- -D
  warnings: passed.
- cargo test -p spector-road-graph -p spector-geocoding --locked --offline:
  16 additional tests passed. Total across these invocations: 36 passing
  tests, zero failing. Existing fixture topology, access, directions and turn
  restriction regression tests passed; no field routing validation claimed.
- Independent Python structural verifier: passed; compared MAPS-01 fingerprint,
  raw record count, kind counts and 122,256 highway ways. Verified artifact
  hash/size, source IDs, version, unique mutual link cardinality, all review
  counters and duplicate groups. Deliberately incorrect receipt SHA rejected.
- Full repeat: byte-identical artifact and report (no timestamp in artifact).
- No active release pointer changed, no remote deploy.

| Actual debug run | Time | Peak child RSS (Linux ru_maxrss) |
|---|---:|---:|
| First fusion | 83.186 s | 864,620,544 bytes |
| Repeat | 67.052 s | 866,381,824 bytes |

These are measured Linux debug processes (including redb mappings accounted
by RSS), not Apple Intel release-build results or an SLA. Release build, Mac
execution, Cloudflare integration, iOS, full Cargo workspace test, independent
POI precision/recall, actual road/route acceptance, authorized SPL address
data and external distribution rights were not validated. Cross-provider
building/address/transportation conflation requires additional inputs; see
MAPS_02_SAUDI_FUSION.md.

Evidence JSON in docs/maps-02-evidence. The code ZIP contains no geographic
source-data archive or private fusion entity/decision table; the separate
regional artifact bundle is for local operator evaluation only.
