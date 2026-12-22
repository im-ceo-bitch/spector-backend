# Block 03 validation report

Environment: Rust 1.100.1, cargo-deny 0.22.3, local debug-profile compilation
with debug symbols disabled. No cloud deployment.

| Check | Observed result |
|---|---|
| `cargo test --workspace --locked` | PASS — 15 ordinary tests, zero failures; 2 PostgreSQL-dependent tests ignored |
| Block 03 pipeline | PASS — all five tests, including direction/access/speed, turn restrictions, spatial snapping, deterministic checksummed storage, corruption rejection and resource budgets |
| Block 02 pipeline | PASS — all five tests, including new dataset-isolated streaming checks |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS — zero warnings/errors |
| `cargo-deny check` | PASS — advisories, bans, licenses, sources, with duplicate-version warnings |
| Synthetic CLI import → graph build → reopen → snap | PASS |
| Four actual Saudi OSM slices: import → graph build → reopen → snap | PASS — details below |

The synthetic fixture has 31 OSM nodes, 26 ways and 10 restriction relations.
It produces 18 graph nodes and 23 directed edges, six forbidden transitions,
five represented restriction relations, two ignored mode-only/excepted
relations, two quarantined unsupported restrictions, one unresolved
restriction, six quarantined candidate ways, and two barrier-blocked segments.
Tests include same-way U-turn, multi-from no_entry, only-turn to an excluded
way, a grade-separated crossing, taxi-specific access, reverse one-way,
implicit roundabout directions, Arabic name, mph conversion and corruption.
The synthetic XML source and PBF are included in examples/road-graph.

## Actual regional samples
OpenStreetMap API `/api/0.6/map` bounding-box extracts, converted to standard
PBF in test setup using external pyosmium, then imported and processed by
unmodified Rust engine commands. Sources were downloaded during this work.
No actual map data files or derived real graphs are included in this source
archive. Copyright OpenStreetMap contributors, ODbL-1.0.

| Sample | Source records | Graph nodes | Directed edges | Included distinct OSM ways | Weak components |
|---|---:|---:|---:|---:|---:|
| Riyadh | 1,705 | 246 | 485 | 57 | 3 |
| Makkah | 1,797 | 256 | 366 | 33 | 5 |
| Jeddah airport-area sample | 778 | 81 | 144 | 3 | 1 |
| Madinah | 2,582 | 586 | 730 | 111 | 6 |
| Total (separate regional graphs) | 6,862 | 1,169 | 1,725 | 204 | — |

For each separate graph the checksum was verified during reopen, graph
topology/statistics were validated, and a 500 m radius query returned three
directed candidate edges at the center of the selected bounding box.
Nearest candidate distances in metres: Riyadh 16.99, Makkah 10.14,
Jeddah 382.47, Madinah 27.21. These distances measure distance from an
arbitrary query point to represented roads, not ground-truth map accuracy.

Each bounding-box input had zero missing OSM way nodes; unresolved relation
member counts: Riyadh 189, Makkah 904, Jeddah 1, Madinah 64 (all relation
types). All four road graphs had zero excluded missing-node ways. No
restriction relations were present in these four specific snapshots; mapped
turn restrictions were tested independently with the synthetic PBF.
Madinah had 17 barrier-blocked segments. Only 41 of 1,725 directed edges
had a supported explicitly mapped posted speed in these samples. This is
a quality gap in these particular extracts, not an estimate of countrywide
OSM coverage. Do not substitute the synthetic baseline for a legal posted
limit. No directional reachability or real-world route validation is claimed.

Coordinates (west,south,east,north) and SHA-256 of exact PBF inputs:
- Riyadh: 46.674,24.695,46.679,24.700 —
  fdfc9bea005dc6f2f3092bf8229f27a63e3fa6694e7afd402ae4e6d4221141c8
- Makkah: 39.820,21.416,39.825,21.421 —
  ffd04c62585e1cc043a50517fe03d48718d7ddc49dcd3265d7666513f3e0cddf
- Jeddah: 39.158,21.666,39.165,21.672 —
  4341ae98a492dd4ab62d394a9336dda3d7c8a070fb031ef69e64f45ab7aacfeb
- Madinah: 39.603,24.462,39.610,24.468 —
  fd05a601ea7626e985f73b2f2e90d5fe02d7b5e52e61ab479035887ba22ecc21

## Boundaries of verification
No full Saudi national import, actual Overture graph adapter, via-way or
time-dependent turn traversal, full routing, actual taxi pickup validation,
real traffic-law certification, nationwide performance testing, or
million-user simulation. PostgreSQL-dependent tests were previously run
for Block 01; no fresh database was provisioned here. Release and Docker
builds are configured in CI, not claimed as locally executed.
