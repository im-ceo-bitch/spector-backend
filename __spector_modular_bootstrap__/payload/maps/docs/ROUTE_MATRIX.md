# Block 05 — Spector Route Matrix Engine 0.5.0

A local, transport-neutral native Rust engine designed to supply candidate
driver-to-pickup costs to the future Dispatch Engine. It can also support
pickup/drop-off comparison, fleet repositioning and static planning.
It does not perform matching, pricing, demand prediction, live traffic or ETA.

## Design and dependencies

- `spector-route-matrix::MatrixEngine`: immutable pinned graph, reusable
  routing precomputation, bounded rectangular requests, exact-coordinate
  deduplication and ordered output.
- `spector-routing::Router::prepare_targets`: immutable destination snap index
  built once per unique destination for the entire request. Every distinct
  origin is snapped once and searched once.
- Reuses the same edge-state transitions as Block 04 (turn restrictions,
  one-way semantics, partial-edge traversal, toll avoidance, U-turn policy,
  endpoint snap penalties, WGS84 distance). A* remains the single-route engine.
- `pathfinding::dijkstra_reach` performs forward one-to-many Dijkstra search.
  Each target has its own terminal node, incorporating destination snap penalty.
  Only settled terminal states produce reachable cells; search terminates after
  all eligible targets settle or the reachable frontier is exhausted.
- Accumulate distance, baseline duration, quantized road score, snap choices,
  segment counts and toll flags using settled predecessor summaries. No path
  geometry per cell, no independent route call per pair, no fake off-road leg.
- Rows are intentionally sequential within one request: predictable global
  work limits and one live search frontier. The engine can be held behind a
  caller-controlled bounded worker pool; a production service must enforce
  aggregate concurrency/admission and cancellation. No unbounded row fan-out.

## Operator CLI

From the root, use a pinned validated graph:

```sh
cargo run --locked -p spector-map-data -- --root data/maps sync examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-synthetic --release v1 --dataset osm --output data/graphs/saudi-v1.json
cargo run --locked -p spector-route-matrix -- data/graphs/saudi-v1.json --request examples/route-matrix/request.json
```

The JSON request accepts ordered WGS84 `origins` and `destinations` arrays and
the same optional `options` object as Block 04. The default objective is
`fastest`; `shortest`, snap radius/candidates, toll and immediate U-turn
policies are shared. Coordinates must be in the Saudi operational envelope;
the graph may cover only a fragment. No Google credentials are necessary.

## Rust integration

```rust
use spector_road_graph::storage;
use spector_route_matrix::{MatrixEngine, MatrixRequest, TargetCell};

let graph = storage::load(std::path::Path::new("data/graphs/saudi-v1.json"))?;
let engine = MatrixEngine::new(&graph)?; // reuse across requests on this graph
let request: MatrixRequest =
    serde_json::from_str(include_str!("request.json"))?;
let matrix = engine.matrix(request)?;
if let TargetCell::Reachable { metrics } = &matrix.rows[0][0] {
    println!("{} metres, {} static seconds",
        metrics.distance_m, metrics.baseline_duration_s);
}
```

The example is illustrative; supply your own request path. A host can call
`matrix_with_limits` for operator-selected lower work budgets.

## Contract

Schema 1. The pinned SHA-256, provenance, graph profile and static cost model
are included once in the response. `rows[i][j]` is strictly **origins[i] →
destinations[j]**. Coordinates and repeated cells stay in their original order.
Rows and columns need not have the same size. Reverse costs may be different or
unreachable. Each returned cell is one of:

| status | Meaning |
|---|---|
| reachable | Settled best objective under retained snap candidates/policy; metrics present |
| no_origin_snap | No eligible origin road within configured search constraints; entire row affected |
| no_destination_snap | Valid origin snaps exist, but destination has no eligible road snap |
| unreachable | Both sides have candidates, but no directed path in this graph under this policy |

No-snap and unreachable cells have no metrics; never substitute zero,
infinite JSON, or straight-line distance. Zero road distance is legitimate
only when the chosen snaps coincide. If both sides lack snaps, origin status
takes precedence. Distances and static times describe the chosen road path,
not necessarily the network's globally shortest distance when optimizing time.
Integer objective score includes a separate non-driving snap-selection penalty.
Equal-cost ties can select different optimal paths than single-route A*, so
secondary metrics and snap IDs can vary while objective cost is equal.

Stats include unique origin/destination counts, actual searches,
expanded states, examined transitions and status counts over all requested
cells. `origin_row_indices` maps each input row to the real `unique_rows`
work stats; duplicates do not inflate work counters. A zero-search row means
there was no eligible origin or no eligible destination. Source metadata must
travel with any stored results to avoid using stale graph-local edge IDs.

## Resource envelope

- 1–128 positions per axis; at most 8,192 returned cells.
- CLI JSON input up to 64 KiB.
- Default per unique-origin limit: 250,000 expanded states, 2,000,000
  examined transitions, 100,000 road segments per chosen cell.
- Default request-wide limit: 1,000,000 expanded states and 8,000,000
  examined transitions. Absolute operator maxima: 4,000,000 expanded,
  32,000,000 examined per request; 1,000,000/10,000,000 per origin.
- All limits are validated and applied before or during the search. A budget
  breach (including inability to start a later row within remaining budget)
  fails the whole request; no partial successful matrix and no misleading
  unreachable statuses. On search failure CLI writes no result to stdout.
- Limits constrain work, not guaranteed latency, and are not proof of production
  scale. A wide regional search may exhaust them honestly. Graph startup,
  spatial index building, request admission, transport and memory costs must
  be measured before production. Data is open-map-derived, not a national
  verification of all roads or current legal access/closures.

Future stages add pickup access intelligence, live road costs, ETA calibration,
fleet/dispatch, regional load tests, production integration with authentication,
observability and backpressure. No HTTP/gRPC route-matrix endpoint is exposed
by Block 05; the host service can integrate the Rust library after those
contracts are designed.
