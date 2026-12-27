# Block 04 validation report

Environment: Rust 1.100.1, debug-profile development with debug symbols
disabled; cargo-deny 0.22.3. Tests ran locally against the cumulative source
tree. No server deployment, national import or release Docker image build
is claimed.

| Check | Observed result |
|---|---|
| `cargo test --workspace --locked` | PASS — 25 ordinary tests, zero failures, two PostgreSQL tests ignored |
| Block 04 integration | PASS — nine integration tests |
| A* vs Dijkstra | PASS — 648 ordered node-pair/objective cases (including no-route cases) |
| Bounded fictitious 60 × 60 grid | PASS — 3,600 nodes, 14,160 directed edges, 118 route segments |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS |
| `cargo-deny check` | PASS — advisories, bans, licenses, sources (duplicate-version warnings) |
| CLI synthetic route and comparison | PASS |
| CLI work-budget breach | PASS — nonzero exit, no successful JSON on stdout |
| Four actual Saudi graph samples, both objectives | PASS — eight route results independently checked |

The new tests cover fastest vs shortest divergence, avoiding tolls,
mandatory detour around an imported/explicit forbidden turn, endpoint
without fictitious turn, partial same-edge traversal and one-way reverse
failure, zero-distance route, opt-in immediate reversal with explicit
ban still respected, nearby alternate disconnected-road snap candidates,
grade separation, no-snap/invalid/budget failures, graph checksum,
route segment continuity/direction/geometry and score/duration sums.
Synthetic graphs use invented coordinates within the Saudi envelope; no
synthetic road is presented as real. The Dijkstra oracle runs both
objectives on 18 × 18 exact-node pairs from the Block 03 synthetic OSM
fixture. It uses the same legal successor contract; it verifies the
optimisation algorithm/cost, not independent traffic-law interpretation.

The offline example request travels from within synthetic way 100 to
within way 101: 161.91 m, static baseline 11.78 s, two directed segments.
The route graph checksum matches the graph envelope. A CLI max-expanded
limit of 1 rejected the same request with no route returned.

## Actual OSM regional routing checks
Reused the four **real** OSM graph artifacts from the Block 03 validation
(see ROAD_GRAPH_VALIDATION.md for coordinates, OSM source file digests and
attribution). A test-only independent edge-state reachability traversal
selected a reachable pair of geographically separated graph nodes in each
small graph. The final route engine then computed both static objectives.
The independent result checker verified the pinned graph checksum, directed
edge IDs/OSM way and direction, legal adjacency/explicit turns, no exact
immediate reversal, segment fractions, geometry, origin/destination snap
radius, and segment length/time/score sums. Actual route nodes can extend
beyond the bbox because OSM ways include their full node references.

| Region sample | Road distance (m) | Static baseline time (s) | Directed segments | Fastest expanded states | Shortest expanded states |
|---|---:|---:|---:|---:|---:|
| Riyadh | 1,772.53 | 70.90 | 7 | 10 | 13 |
| Makkah | 1,384.73 | 132.86 | 70 | 83 | 73 |
| Jeddah airport-area | 2,381.65 | 571.60 | 29 | 74 | 74 |
| Madinah | 1,496.55 | 106.91 | 30 | 51 | 46 |

Both objectives returned the same road path for these selected four
requests; alternative objective paths differ in the controlled fixture.
The duration values above use the static model and are **not live ETA,
measured travel times, recommended routes or validated legal speeds**.
The requests use 1 m snap radius and exact graph-node positions.
The checked request JSON files are in examples/routing/real-requests/.
The four actual graph source datasets were not redistributed with this
archive. OpenStreetMap data © OpenStreetMap contributors, ODbL-1.0.

The four source samples had no mapped turn-restriction relations in those
particular extracts; turn constraints were proven on synthetic OSM and
controlled graph fixtures. Only 41 of the 1,725 directed source segments
had supported explicit posted speeds (Block 03 report). The remaining
roads use model baselines rather than invented legal speed limits.
These local tests do not imply nationwide map accuracy or coverage.
No Google or external routing provider was used for these results.

## Not run / not implemented
Two existing tests require a disposable PostgreSQL instance and were
ignored here (Block 01 established earlier DB integration). Local release
build and Docker image run were not repeated; CI is configured for both
release build and test services. No full Saudi graph, national cross-tile
routing/stitching, K-shortest distinct alternatives, multi-stop
optimisation, dynamic conditional travel-time/closure model, calibrated
ETA, real GPS map matching, live HTTP/gRPC routing endpoint, million-user
load test or production traffic/legal certification. Work budgets and
a synthetic grid test are correctness/resilience checks, not an SLA.
