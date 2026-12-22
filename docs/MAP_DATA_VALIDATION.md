# Block 02 validation report

Environment: Rust 1.100.1. Local debug builds and import tests; no deployment.

| Check | Result |
|---|---|
| `cargo test -p spector-map-data --locked` | PASS — 5 integration tests (repeated successfully) |
| `cargo fmt --all -- --check` | PASS |
| `cargo-deny check` | PASS — advisories, bans, licenses, sources; duplicate-version warnings |
| Actual Riyadh OSM sample | PASS — imported, activated, paginated |
| Actual Monaco Geofabrik OSM extract | PASS — imported, activated |
| Invented 3-feature Overture-style demo | PASS — imported and activated |
| GeoParquet WKB | PASS — local generated Parquet test; invalid CRS rejected |

The tests cover PBF topology, checksum/size and schema checks, geographic
validation, license validation, idempotence, duplicates/conflicts, stable
pagination, pinned readers, activation/rollback, source isolation, Overture
connector references and real WKB decoding through Apache Parquet.

Actual map validation (boundary-incomplete extracts, strict_references=false):

| Sample | Records | Nodes | Ways | Relations | Missing way nodes | Missing relation member references |
|---|---:|---:|---:|---:|---:|---:|
| Riyadh, 46.674/24.695 to 46.679/24.700 | 1,705 | 1,391 | 313 | 1 | 0 | 189 |
| Monaco Geofabrik extract | 48,572 | 41,911 | 6,307 | 354 | 0 | 36,712 |

Riyadh source: OpenStreetMap API `/api/0.6/map` bbox extract, encoded as PBF for
verification with an external test-only pyosmium tool. PBF SHA-256:
`fdfc9bea005dc6f2f3092bf8229f27a63e3fa6694e7afd402ae4e6d4221141c8`.
Monaco PBF source: https://download.geofabrik.de/europe/monaco-latest.osm.pbf
(2026-12-20T21:21:20Z snapshot), SHA-256:
`31693c5f7b49a68eb79acaa2336cbb26c8b02cb37e58821ee75687d7c23acc6f`.
These real samples are not packaged or needed for repeatable offline tests.
OpenStreetMap data © OpenStreetMap contributors, ODbL-1.0.
The large number of unresolved relation-member references is reported, not
silently removed; these are partial extracts, not validated routing graphs.

The previous Block 01 report remains in VALIDATION.md and reflects testing of
that version. Whole-workspace integration, Clippy warnings-as-errors, release
and Docker builds are configured in CI and are not claimed by the targeted
Block 02 results above. Full Saudi Arabia, actual upstream Overture datasets,
network downloader against all providers, large-scale import throughput,
production deployment, and concurrent rider load are not yet validated.
