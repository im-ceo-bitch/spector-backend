# MAPS-03 — Saudi Road Graph & Routing Intelligence
2026-12-26 · cumulative over MAPS-01/02 · Riyadh + RUH pilot.

## Architecture and purpose

Extend the original spector-road-graph, spector-routing and
spector-route-matrix crates in the existing Rust workspace. MAPS-02 POI identity
overlay stays separate from road topology. OSM is the graph source; no
unvalidated Overture transportation merge. Existing API/request shapes,
graph-bound traffic speed overlays and route-pair API are retained.
No new service, paid API, external engine or deployment configuration.

- petgraph: directed adjacency and topology; GeoRust geodesic distance and
  projected segment snapping; rstar spatial index; pathfinding A* and
  one-to-many Dijkstra. Each candidate route uses directed edge state.
- Existing taxi profile retains one-way, reverse one-way, roundabouts, mode
  access, bridge/tunnel/links, traffic signal and speed metadata. Baseline
  speeds are estimates, not statutory limits or live ETA.
- Via-node restrictions compile to directed forbidden transitions.
- Via-way restrictions use the ordered via members, unique shared junctions,
  unique legal directed incoming/outgoing segments, and unambiguous simple
  traversable via paths. No rule prohibits completing the exact sequence;
  only rules constrain each next edge after entry. Ambiguous/missing paths are
  quarantined. An automaton over directed edge IDs retains suffix history,
  including overlapping restrictions, in both A* and matrix Dijkstra.
- An incomplete malformed relation with known via node but missing road
  member(s) quarantines that junction, even if no road members exist. The
  builder does not silently discard source restrictions or fail an entire
  region for a localizable case. Conditional access/restrictions remain
  conservatively excluded/quarantined; no calendar evaluator is implemented.
- Route-pair continuation preserves exact snap, incoming turn and via-path
  history, including splitting a partially entered edge at a pickup.
  An independently started trip has no earlier road history; later GPS/map
  matching must supply context when appropriate.
- Alternatives: at most seven additional A* searches suppress different
  internal physical road segments (both directions), with identical primary
  snaps and route policy. Return up to three alternatives; reject detour cost
  above 1.5x primary or physical-segment overlap above 80% with already
  accepted paths. No exhaustive k-shortest-path claim; zero alternatives is
  valid. Do not invent routes when search budget is exhausted.
- Compact binary container: existing JSON graph schema inside a streaming
  checksummed Zstandard frame. Existing JSON files still load. The canonical
  graph fingerprint remains the inner artifact SHA-256, independent of storage
  compression. New graph fields are optional on old graph files; a new artifact
  with path restrictions requires this updated reader/router, not old code.
  This is compressed storage, not a memory-mapped native CSR/CH representation.
  zstd is already present in the workspace's Parquet stack; no C/C++ routing
  backend is introduced. zstd's standard codec uses native library bindings.

## Operator workflow

Use MAPS-01's immutable source release. No activation required. For a fresh
build, use the existing regional source catalog. One heavy operator task at
a time on the 8 GB Intel Mac. Rust code builds standalone; inspect actual
memory, swap and thermal behavior on the Mac before production use.

    cargo build --locked --release -p spector-road-graph -p spector-routing
    mkdir -p data/graphs
    target/release/spector-road-graph build --map-root data/maps --region sa-riyadh-ruh --release 2026-12-24-map01 --dataset osm-riyadh --output data/graphs/riyadh-road-graph.zst > data/graphs/build-report.json
    target/release/spector-road-graph inspect data/graphs/riyadh-road-graph.zst
    target/release/spector-routing audit data/graphs/riyadh-road-graph.zst --count 200 --seed 20261224 > data/graphs/audit.json

Alternatively extract the separate MAPS-03 graph bundle into a private data
directory; do not commit the graph or underlying PBF to Git.
Use a fresh output name to rebuild. The graph publishes atomically, refuses
overwrite, validates node/edge/restriction invariants, caps stored and
decompressed graph data at 2 GiB, and caps zstd decoder window to 128 MiB.
The optional independent Python verification requires Python 3.11+, pyosmium
and zstandard (operator-only; regional 512 MiB decompressed verification
cap; run separately if memory constrained):

    python3 scripts/maps-road-topology-verify.py data/graphs/riyadh-road-graph.zst /private/map01/sources/region.osm.pbf data/graphs/build-report.json docs/maps-01-evidence/manifest.json

Route and alternatives example request (actual QA request files are included
in the separate region bundle):

    target/release/spector-routing route data/graphs/riyadh-road-graph.zst --request request.json
    target/release/spector-routing alternatives data/graphs/riyadh-road-graph.zst --request request.json --count 2

Bounds: original source limits remain; max 4,096 via relations, 256 edges per
compiled path, 64 quarantine propagation passes, 1 million automaton states.
If limits are exceeded, stop safely rather than publish an incomplete graph.
Router default expanded-state/transition/output limits remain. The audit uses
100,000 states and 900,000 transitions per algorithm per case, chosen as
a bounded operator diagnostic; search-budget results are inconclusive.

## Acceptance boundaries
This is a real regional graph plus automated algorithm and raw topology
verification. It is NOT an independently manually/field-verified corpus of
200 real drives, production routing certification or a nationwide coverage
claim. OSM can omit restrictions/access/grade separation and speed data.
The pilot includes reference-complete geographic spillover; a bounding
rectangle or largest weak component does not prove directed reachability.
Road snaps are not confirmed legal pickup/access points; MAPS-06 owns this.
Conditional time rules, ambiguous paths and damaged relation repair require
authoritative data. Quarantine causes possible detours or no route, which is
preferable to falsely accepting unknown maneuvers. ETA here is static road
time; real-time traffic, calibrated ETA, actual driving and device tests
remain later blocks. No CH preprocessing, national graph or production
latency SLA asserted. No Cloudflare deployment or iOS build performed.
Full acceptance additionally needs the approved independently verified 200+
route corpus, representative field checks and target hardware measurements.
See MAPS_03_VALIDATION.md for measured evidence.
