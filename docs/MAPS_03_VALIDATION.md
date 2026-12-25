# MAPS-03 validation — actual Saudi Riyadh/RUH graph
2026-12-26.

## Data and artifact
Pinned MAPS-01 source region sa-riyadh-ruh / 2026-12-24-map01,
OSM upstream Geofabrik GCC 2026-12-24.
Manifest SHA-256 821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268.
Canonical graph SHA-256 fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0.
Compressed file SHA-256 6a31d74faaa19d57ebd593d43784eadc8fa181fd980d3ca90144b67694e31349.
Compressed file size: 21,849,443 bytes. Build: 75.728 seconds,
1,025,269,760 bytes peak child RSS, Linux debug Rust 1.100.1. Independent rerun of final graph builder on the same immutable catalog produced byte-identical compressed graph and build receipt: 75.687 seconds, 1022226432 bytes peak child RSS.

| Actual observation | Count |
|---|---:|
| Source nodes | 1,054,073 |
| Source ways | 232,292 |
| Highway-tagged ways | 122,256 |
| Policy-eligible way candidates before quarantine | 105,318 |
| Graph nodes | 383,061 |
| Directed edges | 769,364 |
| Weak components | 526 |
| Largest weak component nodes | 371,487 |
| Bridge-tagged directed edges | 2,343 |
| Tunnel-tagged directed edges | 659 |
| Roundabout directed edges | 10,017 |
| Source restriction relations | 345 |
| Normalized via-node relations | 241 |
| Supported via-way relations | 16 of 18 |
| Quarantined relations | 88 |
| Quarantined member ways | 61 |
| Quarantined junction IDs | 48 |
| Blocked segments (including other barriers) | 1,653 |
| Explicit forbidden directed turns | 229 |
| Compiled via-way paths | 16: 8 no, 8 only |
| Edges without parsed posted speed | 655,738 |

The source PBF restriction membership was compared by relation ID against
the original GCC snapshot: 345 selected relations, all original memberships
identical; 17 without any way member and 18 via-way relations. Independent
Python topology verification of the compact graph found all 383,061 node
coordinates and all 769,364 directed consecutive way references intact;
no missing graph node or way references. It also checked graph turn/path
adjacency, restriction and highway counts, source PBF SHA-256. No assertion
of completeness or field legality. 97.0% of graph nodes in largest weak
component, not the same as directed or turn-aware reachability.

## Real map algorithm audit (seed 20261224)
200 generated coordinate pairs based on actual graph nodes and deterministic
300m–5km displacements, alternating fastest/shortest. Same request and graph,
A* vs one-target Dijkstra independently traversing the same routing policy.
Not independently field-labeled OD routes.

| Outcome | Cases |
|---|---:|
| Exact matched reachable score | 176 |
| Both explicit no eligible snap | 15 |
| Both unreachable | 2 |
| A* reachable, Dijkstra budget exhausted | 2 |
| Both search budget exhausted | 5 |
| Definitive compared | 193 |
| Disagreements among definitive results | 0 |

Seven budget-limited cases remain inconclusive. 178 A* routes returned,
two unreachable, fifteen no-snap, five search-budget failures. P50/P95
among 176 matching reachable cases: A* 6.12/97.04 ms, Dijkstra
16.02/253.42 ms. Warm in-process debug measurements excluding graph load,
one process per workload, Linux; other QA jobs were active, not a stable
hardware benchmark or SLA. Audit including loading and both searches:
111.568 seconds, 325,636,096 bytes peak child RSS.

## Sample real map alternative routes
Riyadh Railway Station OSM node 492520789 to National Museum bus station
OSM node 12058678251. Primary static fastest 5,121 m / 444 s;
alternatives 4,769 m / 484 s and 5,492 m / 495 s. Seven candidate searches,
no alternative search budget exhaustion. Fixed actual snapped endpoint
coordinates; origin offset ~66.8 m, destination ~9.2 m. Not live ETA or
validated passenger pickup. Full route geometry stays in the separate data
bundle. See central-route-summary.json.

RUH OSM-labelled Terminal 5 point (node 5657161540) to KAFD
(node 11435850923): 29,957.8 m / 1,483.6 s static baseline, 239
directed segments, 22,218 expanded states, 45,787 examined transitions.
Origin snap offset 3.50 m, destination offset 41.20 m. This is a graph
calculation, not an operator-approved pickup location or live journey time.

## Regression gates
Updated synthetic fixture gains four road nodes formerly removed by
via-way quarantine (22 graph nodes total). Pairwise A*/Dijkstra fixture
sweep: 968 objective cases; matrix regression: 5,408 cases including
partial edges. Unit/integration gates cover overlapping via rules, malformed
relations, only/no rules, exact pickup continuation, fixed endpoint
alternatives, topology and compressed/tampered artifact checks.
31 road-graph/routing/matrix tests and 18 dependent geocoding/ETA tests passed: 49 total. Clippy with denied warnings passed for road-graph/routing/matrix. These are package-level checks, not a full workspace test. No production load tests, Mac thermal test, live taxi trip, iOS build,
Cloudflare deployment, Overture transportation or real traffic verification.
