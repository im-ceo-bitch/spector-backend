# MAPS-13 — Spatial Zones & Contracts
## Additive source implementation; compile/CI gate pending
This step precedes MAPS-07 so Marketplace Intelligence can share a regional spatial contract. No changes to current dispatch, fleet registration, traffic, API exposure, geocoding or pricing. Implementation is in existing spector-route-matrix: spatial.rs and additional operator CLI spector-map-spatial; the previous CLI remains default-run. Reuses existing GeoRust/rstar, sha2 and MatrixEngine. Dependencies are versions already present in lockfile; direct dependency entries adjusted manually because cargo is missing. The four Rust tests are authored, not executed. Do not deploy as validated until scripts/maps13-check.sh passes on a Rust toolchain.

## Exact artifact and boundaries
Separate Riyadh data ZIP: 144 rectangular analytical grid zones, WGS84 bounds [46.45,24.45,47.05,25.05], step 0.05°, 139 cells with anchors (137 with two), 276 anchors, 5 cells without. Not official administrative or pricing partitions, not equal-area grid. Operator can supply valid simple polygon with holes, explicit layer overlap and up to eight anchors; no implicit exclusive zone. Same coordinate at a shared boundary can return both zones. Caller controls accounting layer/deduplication. Anchors are real graph OSM nodes selected strictly inside cell; not pickup permission. Region/map release and exact graph fingerprint, expected catalog SHA256 and independent configured bounds required. No data source/edge authority inferred from a polygon. Pin MAPS03 graph and current MAPS04 visual coverage; previous graph/gazetteer/access artifacts unchanged.
Exact checked SHA256: a61852f63254b8043f57ae00d6e22af84968f29f322b920cf7eea18c61eb3f0f.
Graph canonical SHA256: fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0.

## Interface
- Inspect: bootstraps ReleasePin (schema_version=1, region,map_release,zone_release,graph_sha256,zone_sha256).
- Lookup: returns all matching interior/boundary memberships and within_bounds. Empty does NOT mean a car is unavailable. Index is R-tree with exact polygon predicate and valid geometry. Raw catalog 16 MiB, max 2048 zones, 100k vertices, 256/ring, 16 rings and 8 anchors/zone.
- Zone matrix: request includes exact ReleasePin and ordered lists of (zone_id,anchor_id), maximum 64 x 64. Directed anchor-to-anchor matrix reuses existing bounded turn-aware route matrix. A reachable result requires the chosen snap's edge endpoint to identify the exact source road node, not an unrelated nearby edge. No route under snap policy, no origin/destination snap or anchor_snap_mismatch explicit. If chosen snap mismatches, do not claim path or attempt heuristic second route. Underlying search stats are before mismatch filter. Static road time only; not all-zone reachability. Costs exclude dwell and unmodeled connector.
- Road-time pilot: at most 128 caller-supplied fixes, unique opaque IDs, explicit scope/mode, as_of_ms, age threshold <=30s and max <=1800s. Stale, low accuracy (>25m), outside regional extent and no-route results stay in response order; no nearest-N prefilter. All eligible provided coordinates routed to caller-supplied pickup with existing model, 25m snap radius, 5m slack; report snap gaps/edge IDs, route_options and threshold status. Not actual matched vehicle direction, no legal curb or current conditions asserted. Candidate_set_complete=false and availability_verified=false: caller not authenticated by this library and full fleet not enumerated. No price/dispatch computation. Whole request fails on search budget exhaustion; no fabricated zero.
- Requests and response units: WGS84 lon/lat, m, s, explicit UTC epoch ms (Lab virtual time allowed). Strict release pins on all CLI operations except Inspect. Rust callers must scope/authenticate and attach engine.pin() on lookup outputs. No public service or tenant authority in local CLI; do not accept arbitrary external fixes as eligible supply. Live authenticated integration is MAPS-16 following 07/14/15/09. Future operator rules/matched edges/traffic snapshots on versioned contract; no breaking existing HTTP schema.

## Local usage, AFTER Rust CI
```sh
./scripts/maps13-check.sh
cargo build --locked --release -p spector-route-matrix --bin spector-map-spatial
target/release/spector-map-spatial \
  --graph /data/riyadh-road-graph.zst \
  --catalog /data/map13/riyadh-zones.json \
  --catalog-sha256 a61852f63254b8043f57ae00d6e22af84968f29f322b920cf7eea18c61eb3f0f \
  --bounds 46.45 24.45 47.05 25.05 --request /data/map13/request-zone-matrix.json
```
Other sample files request-inspect.json, request-lookup.json, request-road-time.json. They are demonstration inputs using source nodes; road-time samples are explicitly synthetic and not real fleet locations. For a reproducible release generation (Python operator helper, not runtime; one graph in memory), validate input graph with existing Rust graph tools first, then:
```sh
python3 scripts/maps-zone-catalog.py --graph /data/riyadh-road-graph.zst \
  --graph-sha256 fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0 \
  --bounds 46.45 24.45 47.05 25.05 --step .05 \
  --release 2026-12-24-map13-grid01 --out /data/riyadh-zones.json --report /data/inventory.json
python3 scripts/maps-zone-audit.py --graph /data/riyadh-road-graph.zst \
  --catalog /data/riyadh-zones.json --out /data/map13-audit
```
Python helpers compare graph envelope pin (not reimplement canonical graph hash); actual Rust boot-time load revalidates graph fingerprint.

## Evidence and remaining gates
Independent Python source audit: 276 strict anchor memberships, 24 weak components represented, 19 zones contain anchors from multiple weak components. 14,134 of 76,176 ordered anchor pairs across disconnected graph components (including self pairs in denominator). This is a necessary topological property at exact graph nodes, not legal directed route/time coverage or verified field access. Same weak component is not a route. Rebuild generated byte-identical. Python syntax, shell syntax and TOML/lock direct dependency name checks passed. No Rust compilation, matrix execution, test execution, clippy or load benchmark this turn (no installed Rust toolchain; official distribution unavailable in environment). All earlier MAPS06 tests were from previous turn, not a regression check on this update. Four new Rust tests for geometry/overlap/hole, invalid input/hash, one-way/disconnected anchors and stale/no-route/source-set road time exist. Need run prior tests and new tests, then real pilot matrix and MacBook profiling, Core/Lab integration via later blocks. No deployment or iOS changes.
