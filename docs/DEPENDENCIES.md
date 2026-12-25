# Reuse-first engineering policy

Approved strategy: use mature existing Rust technology rather than rebuilding
general-purpose engines, parsers, indexes, networking, or crypto. Implement only
Spector-specific domain/optimization logic and the necessary integration. Before
adding a dependency, check feature scope, transitive licensing, advisories,
maintenance, version pinning, correctness, resource usage, and native linkage.
Prefer stable interfaces and replaceable adapters. Do not select a library merely
because its README claims high performance.

Block 01 integrations:
- Tokio and tokio-util: async runtime, cancellation; not a custom scheduler.
- Axum, Tower HTTP: REST and HTTP middleware; not a custom web framework.
- Tonic, Prost, tonic-build: gRPC and protobuf; no custom serialization protocol.
- SQLx: PostgreSQL client, query mapping, migration and pooling.
- Serde/serde_json: JSON serialization; UUID and time for IDs and timestamps.
- SHA-2 / subtle: standard hashing and digest comparison; not custom cryptography.
- tracing: structured logs; thiserror/anyhow: typed/public vs startup errors.
- protoc-bin-vendored: protobuf compiler build-time dependency (not routing/runtime code).

Future candidates (not yet dependencies): osmpbf for OSM, Apache Arrow/Parquet for
Overture, geo/rstar/h3o for spatial operations, Itinera/Routx for routing, Martin
for tiles, Tantivy for search. Evaluate them against representative Saudi data,
reference baselines and licenses before integrating. Keep licensed map datasets
separate from proprietary code; comply with ODbL attribution/share-alike as
applicable. Avoid Google Maps as a required service.

Cargo.lock pins resolved versions. CI uses cargo-deny for advisory and license
checks; the allowlist is intentionally explicit. A passing audit is not a complete
legal review or a security certification. Never silently suppress an advisory.

Audit decision: Chrono was removed after RustSec reported its unmaintained status.
CDLA-Permissive-2.0 is approved for the webpki-roots trust-store data in SQLx.

Block 02 imports use osmpbf, geojson, Apache Parquet, wkb/geo-traits, redb, ureq/rustls, Clap and tempfile. The Apache Parquet dependency graph currently includes chrono indirectly; Spector does not call chrono directly. Current RustSec audit results are recorded in docs/MAP_DATA_VALIDATION.md.

## Block 03
- petgraph 0.7.1: directed adjacency and UnionFind components; already present in the workspace lockfile before Block 03.
- GeoRust geo 0.31: WGS84 ellipsoidal distance (GeographicLib), local closest-point geometry; no custom geodesic solver.
- rstar 0.12.2: R*-tree bulk load and bounding-envelope search; already in the workspace lockfile.
- serde_json with float_roundtrip: deterministic graph checksum across exact float round-trips.
- Existing libraries: SHA-256, tempfile, Clap, and the Block 02 redb snapshot API.
See Cargo.lock for resolution. No Google APIs, no new native service, no new runtime external credentials.

## Block 04
- pathfinding 4.17.0: library A* and reference Dijkstra; dynamically generated
  edge-state successors avoid allocating all possible turns.
- Existing petgraph/R*-tree/GeoRust graph, coordinate and spatial APIs from
  Block 03; no reimplementation of search queues, spatial index or geodesics.
- Serde, thiserror and Clap: versioned route contracts, typed failures and CLI.
- Graph fingerprint is exposed by the existing SHA-256 graph-envelope helper.
The locked supply chain is checked by cargo-deny. No Google API or external
routing service is used.

## Block 05
- pathfinding 4.17.0 (already locked): `dijkstra_reach` emits settled states and
  their parents in nondecreasing cost order. Spector aggregates road metrics
  on those parents and stops after all requested reachable goals settle.
- Shared Block 04 directed search transitions, policies and cost model;
  Block 03 spatial index/geodesics; Serde/Clap/thiserror operator contract.
- No additional third-party packages or external routing provider.
  No custom priority queue, graph search algorithm, routing protocol or geodesic code.

## Block 06
- Tantivy 0.27.0: built-in full-text inverted index, BM25 scoring, term filters,
  prefix and one-edit fuzzy term automata; no custom search engine.
  Default features disabled; LZ4 store compression enabled. Cargo.lock pins
  the exact transitive supply chain. The index is derived in RAM from a
  checksummed regional OSM gazetteer; rebuild on graph/dataset release.
- unicode-normalization 0.1.26 (already locked): Unicode normalization and
  combining-mark detection. Saudi-specific letter/digit folding only affects
  search keys, not original labels.
- Existing GeoRust interior points, polygon validation and WGS84 geodesics;
  R*-tree nearby search; existing map catalog, road graph, Route Matrix,
  SHA-256/Serde/tempfile/Clap.
- No Google API, proprietary address provider, external service or walking
  routing engine; no inference that an inferred pickup is lawful or safe.

## Block 07
- GeoZero 0.15.1 (geo + MVT): library vector tile command and protobuf
  encoding/decoding, attribute dictionaries. No private tile protocol.
- tile-grid 0.6.2: OGC WebMercatorQuad XYZ grid and WGS84 projection.
- PMTiles 0.28.1 (write, no network backend): standard v3 indexed archive,
  gzip compression, Hilbert tile IDs and content deduplication.
- Existing GeoRust BooleanOps, R*-tree, shared OSM multipolygon assembly
  from Block 06, SHA-256, tempfile, Clap, Axum and Tower HTTP CORS.
- MapLibre v8 style and TileJSON 3 contracts; no Google Maps SDK, map API
  keys, proprietary vector tiles or remote fetches in the origin.
- OSM labels/geometry remain subject to ODbL attribution and derived database
  obligations. Glyph assets are operator-supplied, their licenses separate.

## Block 08
- Existing GeoRust WGS84 geodesic API through Block 03 Coordinate and the
  existing RoadGraph/R*-tree snap candidates; no new spatial library or
  proprietary map service.
- Existing SQLx/PostgreSQL 17: native per-vehicle transactional row locking,
  composite keys, native point/GiST and B-tree indexes, retention batches.
- Existing Axum/Tokio, serde, time, UUID, async-trait and tenant authentication.
  No newly introduced third-party crate, queue broker, PostGIS extension,
  artificial live telemetry feed or custom distance algorithm.

## Block 09
- Existing Block 03 R*-tree and GeoRust projection/geodesics for candidate
  matching; existing Block 08 quality-classified telemetry. No external map
  or live-traffic provider, custom spatial index, or new routing algorithm.
- Existing SQLx QueryBuilder, PostgreSQL transactions and indexes, Axum/Tokio,
  Serde, UUID, async-trait and standard-library sorting/median reduction.
  No new external Rust package compared with Block 08.

## Block 10
- Existing pathfinding A* and Dijkstra reference, GeoRust geodesics, RoadGraph
  and R*-tree endpoint candidates; an immutable sparse speed override changes
  the existing edge costs rather than implementing another shortest-path solver.
- Existing telemetry and traffic libraries, SQLx/PostgreSQL MVCC generation read,
  Serde, Axum, Tokio bounded blocking execution and UUID.
- No new external Rust package, paid maps/traffic provider or fabricated ML
  forecast. Future-condition calibration needs real completed-trip outcomes.

## Block 11
No new third-party packages. Reuse Tokio/Axum for bounded authenticated
requests, SQLx for transactions/migrations, PostgreSQL foreign keys and
partial unique indexes for concurrency invariants, Serde/UUID/thiserror
for contracts, and the existing telemetry bounds and GeoRust GeographicLib
distance implementation. Only mobility-specific state and eligibility
rules are new Rust code.

## Block 12
Reuse Fleet candidate quality/ranking and GeoRust WGS84 distance, SQLx/PostgreSQL locks, foreign keys and partial indexes, Tokio/Axum, Serde, UUID and thiserror. No new third-party crates.

## Block 14
Pricing reuses the existing ETA, trip, fleet and PostgreSQL workspace crates. Integer SAR halala arithmetic uses the standard library; no new external dependency.

## Block 15
Demand reuses existing fleet/telemetry WGS84 candidate qualification, trip creation records, SQLx/PostgreSQL, serde and time; native Rust integer weighted baseline. No additional external dependency.

## Block 16
Mobility reuses existing Fleet, Trip, Dispatch, ETA, telemetry/GeoRust, SQLx/PostgreSQL, async-trait, serde, thiserror and uuid. No additional external dependency.

## Enterprise integration (17)

Block 17 reuses workspace Axum, SQLx/PostgreSQL, serde, UUID, async-trait, thiserror and sha2; no new external dependency is introduced.

## Simulation & Sandbox (18)

Block 18 reuses already locked rand 0.8.8 / rand_chacha 0.3.1, sha2, pathfinding via spector-dispatch, clap, serde and existing routing/pricing crates. No new external package/version.
