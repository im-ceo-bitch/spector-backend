# Block 05 validation record

Validation date: 2026-12-22. Rust/Cargo 1.100.1. All dataset fragments used
below are from the previous blocks' pinned OpenStreetMap verification snapshots.
They are not bundled in this archive; the synthetic fixture is bundled.

## Automated tests

- 31 passing workspace tests, including 6 new Block 05 tests; zero failures.
  Two existing PostgreSQL integration tests remain ignored locally because
  no disposable PostgreSQL service was available; configured CI provisions one.
- 3,872 matrix cells cross-checked with existing individual A* results
  (22 points including partial-edge, off-road and unsnappable cases; both
  objectives, toll and U-turn option combinations). Checked optimum integer
  cost, reachability, metric/sign/quantization invariants and snap bounds.
- Separate turn-restricted directed diamond checks compare full metric totals
  against single routes, including partial edges and exact zero.
- Rectangular order, duplicate row/column identity, asymmetric reachability,
  no-snap status precedence, provenance, zero-search rows and work counters.
- Limits: each kind of per-origin search/output budget, total budgets,
  invalid coordinates/options/dimensions, no partial CLI output on exhaustion.
- Maximum 8,192-cell request with one unique origin and destination verified
  correct expansion of duplicated cells. This is a contract/output-limit
  test, not a distinct 8,192-pair load benchmark.
- Existing Block 04 independent A* vs Dijkstra reference checks and
  3,600-node synthetic graph smoke continued to pass.
- Format check, Clippy workspace all targets with warnings denied,
  locked dependency checks (cargo-deny advisories, bans, licenses, sources).
- Both routing and matrix operator binaries built; synthetic CLI integration
  returned 6 reachable, 3 unreachable and 3 destination-no-snap cells with
  2 actual searches for a 3×4 matrix.

## Local real-OSM cross-check

Run against separately acquired and verified immutable graph artifacts:
```sh
cargo run --locked -p spector-route-matrix --example verify_graph -- \
  data/graphs/riyadh.json data/graphs/makkah.json \
  data/graphs/madinah.json data/graphs/jeddah.json
```

Eight sampled nodes per graph, 64 ordered cells per objective, both static
fastest/shortest. Each compared against the existing A* engine on the exact
same graph. Cost and reachability exactly matched for all 512 cells.

| Fragment | Pair checks (two objectives) | Reachable | Unreachable | Mismatches |
|---|---:|---:|---:|---:|
| Riyadh | 128 | 58 | 70 | 0 |
| Makkah | 128 | 34 | 94 | 0 |
| Madinah | 128 | 48 | 80 | 0 |
| Jeddah | 128 | 128 | 0 | 0 |
| Total | 512 | 268 | 244 | 0 |

A separate dense smoke per graph used 64 distinct sampled origin nodes
and 64 distinct destination nodes. One-to-many Dijkstra instead of 4,096
individual route queries per region:

| Fragment | Cells | Searches | Reachable | Expanded states | Examined transitions | Local elapsed |
|---|---:|---:|---:|---:|---:|---:|
| Riyadh | 4,096 | 64 | 2,225 | 21,802 | 52,576 | 86 ms |
| Makkah | 4,096 | 64 | 1,053 | 7,419 | 11,309 | 31 ms |
| Madinah | 4,096 | 64 | 812 | 11,230 | 17,127 | 36 ms |
| Jeddah | 4,096 | 64 | 4,096 | 14,389 | 20,214 | 44 ms |

These times are single executions in the local development profile,
after graph loading and Router construction, without JSON serialization,
network, concurrency, or live traffic, and are not an SLA or throughput
measurement. Coverage is limited to small extracts; disconnected cells often
reflect extract boundaries or selected road policy, not absence of a real
road connection. Agreement with the prior engine verifies integration and
cost optimality under the shared model; not independent ground truth of
real driving duration, turn restrictions or Saudi coverage.

## Not certified in this block

No production deployment, whole-country routing index, independent
road/traffic field audit, measured live ETA, high-concurrency benchmark,
million-user simulation, release container build or external transport
performance claim. Docker/release build and disposable database tests are
configured in CI but not executed in this local validation. Before a partner
pilot use licensed current regional datasets, independently measured
trip times, route correctness audits and production security/load validation.
