# Spector Backend — Blocks 01–12 · Core, Maps, Routing, Telemetry, Traffic, ETA, Hybrid Fleet & Trips
Core 0.1.0 / Map Data 0.2.0 / Road Graph 0.3.0 / Routing 0.4.0 / Route Matrix 0.5.0 / Geocoding 0.6.0 / Maps Delivery 0.7.0 / Location & Telemetry 0.8.0 / Traffic Intelligence 0.9.0 / ETA 0.10.0 / Hybrid Fleet 0.11.0 / Trip Lifecycle 0.12.0 | Private source distribution | First market: Saudi Arabia

This repository is the native Rust foundation of Spector Maps and Spector Mobility. Block 02 adds a native map ingestion/catalog CLI and immutable dataset library. See docs/MAP_DATA.md for actual map import commands. Block 03 compiles a pinned OSM dataset into a direction-aware Saudi taxi graph with explicit turn restrictions and nearby-road queries. See docs/ROAD_GRAPH.md. Block 04 adds a direction- and turn-aware Rust route engine, static fastest/shortest objectives, endpoint snapping and route geometry. See docs/ROUTING.md. Block 05 adds bounded, directed origin–destination matrices with shared one-to-many searches, deduplication and explicit reachability statuses. See docs/ROUTE_MATRIX.md. Block 06 adds Saudi bilingual geocoding, reverse nearby-place lookup and evidence-based pickup candidates, optionally checked through Route Matrix. See docs/GEOCODING.md. Block 07 publishes source-pinned regional MVT/PMTiles archives and serves immutable XYZ tiles, TileJSON and MapLibre styles through a separate read-only Rust origin. See docs/MAPS_DELIVERY.md. Block 08 adds durable tenant-scoped GPS ingestion, current locations, history and nearby queries; see docs/TELEMETRY.md. Block 09 derives private directional traffic snapshots from persisted fleet GPS, publishes to PostgreSQL, and serves graph-bound speed estimates and explicit unknown/fallback; see docs/TRAFFIC.md. Block 10 adds a graph-pinned, traffic-aware route and two-leg ride ETA engine, with authenticated REST and explicit location/snapshot quality; see docs/ETA.md. Block 11 adds a persistent hybrid fleet registry, exclusive renewable availability sessions and GPS-filtered nearby supply; see docs/FLEET.md. Block 12 adds the deterministic trip state machine, transactional supply claims, idempotent commands, ordered journal and deployment mode isolation; see docs/TRIP.md. Block 13 adds traffic-aware dispatch, atomic automatic supply claims with decision audit, and reusable optimal batch matching; see docs/DISPATCH.md.
Block 01 is a concrete service: authenticated REST and gRPC interfaces over a
PostgreSQL-backed, tenant-scoped event journal. Routing, matrices and geocoding are provided as local Rust libraries and operator CLIs; authenticated ETA routing REST is delivered in Block 10; general routing gRPC, driver matching, future-condition forecasting and traffic simulation remain later work.

## Start locally
Requirements: Docker with Compose v2, Python 3. If developing natively, use Rust
1.100.1, a C toolchain for native dependency builds, and PostgreSQL 17.
No external Google Maps account, cloud service or API is required.

From the repository root:
```sh
python3 scripts/dev-env.py
docker compose up --build -d
curl -fsS http://127.0.0.1:8080/health/ready
```
Read the generated integration token from the private .env file. Use it as
the Bearer credential in your own shell; do not paste actual credentials into
source, chat, command history, or logs.

```sh
curl -fsS http://127.0.0.1:8080/v1/info -H "Authorization: Bearer $SPECTOR_TOKEN"
curl -fsS http://127.0.0.1:8080/v1/events \
  -H "Authorization: Bearer $SPECTOR_TOKEN" -H 'Content-Type: application/json' \
  -d '{"kind":"core.probe","idempotency_key":"probe-001","payload":{"hello":"Spector"}}'
curl -fsS 'http://127.0.0.1:8080/v1/events?after=0&limit=50' \
  -H "Authorization: Bearer $SPECTOR_TOKEN"
```
The first append returns HTTP 201. Retrying identical content and key returns
200 with the original event. Reusing a key for different content returns 409.

gRPC is available on localhost:50051; use the checked-in definition:
```sh
grpcurl -plaintext -import-path crates/spector-api/proto -proto spector.proto \
  -H "authorization: Bearer $SPECTOR_TOKEN" -d '{}' localhost:50051 spector.core.v1.CoreService/GetInfo
```
Set clients' maximum received gRPC message size to at least 16 MiB for large
event pages. grpcurl is optional and not part of the backend runtime.

## Native routing example
Build the synthetic fixture with the Map Data and Road Graph tools:
```sh
cargo run --locked -p spector-map-data -- --root data/maps sync examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-synthetic --release v1 --dataset osm --output data/graphs/saudi-v1.json
cargo run --locked -p spector-routing -- compare data/graphs/saudi-v1.json --request examples/routing/request.json
cargo run --locked -p spector-route-matrix -- data/graphs/saudi-v1.json --request examples/route-matrix/request.json
```
The existing routing CLI and matrix time are static baselines, not live ETA. The ETA service uses the graph-bound current traffic overlay. See docs/ROUTING.md and docs/ROUTE_MATRIX.md.

## Native geocoding example
See [GEOCODING.md](docs/GEOCODING.md) for the build/search/reverse/pickup CLI examples using the bundled invented fixture. The geographic data and graph must match exactly. Results are mapped suggestions, not a verified postal-address or stopping-permission service.

## Native map delivery
See [MAPS_DELIVERY.md](docs/MAPS_DELIVERY.md) for PMTiles publication, map origin setup, bilingual styling and limitations. Run `bash scripts/maps-delivery-smoke.sh` for the invented fixture.

## Fleet traffic
See [TRAFFIC.md](docs/TRAFFIC.md) for the optional pinned graph, operator computation, authenticated REST and automatic expiry semantics. Run `bash scripts/traffic-smoke.sh` with a disposable PostgreSQL and the built binaries.

## ETA planning
See [ETA.md](docs/ETA.md) for traffic-aware point-to-point and two-leg ride planning. Set `SPECTOR_TRAFFIC_GRAPH_PATH` and use the graph SHA-256 from the authenticated traffic manifest.

## Hybrid fleet
See [FLEET.md](docs/FLEET.md) for registry, session lifecycle, fresh GPS candidates, status codes and operational limitations. Run `bash scripts/fleet-smoke.sh` against a disposable PostgreSQL with the built server.

## Trip lifecycle and MacBook Sandbox
See [TRIP.md](docs/TRIP.md) for durable trip state, explicit operator commands, active claims and journal pagination. [MACBOOK_SANDBOX.md](docs/MACBOOK_SANDBOX.md) describes the preferred local deployment. Run `bash scripts/trip-smoke.sh` against disposable PostgreSQL and the built server.

## Dispatch
See [DISPATCH.md](docs/DISPATCH.md) for preview, execution, replay and deterministic batch matching; [HYBRID_INFRASTRUCTURE.md](docs/HYBRID_INFRASTRUCTURE.md) for the free Cloudflare/native MacBook split.

## Native development
```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# TEST_DATABASE_URL must point to a DISPOSABLE database; tests persist their fixtures.
cargo test --workspace --locked -- --ignored
cargo build --release --locked -p spector-server
```
The ignored integration tests require the database environment variable; regular
unit tests and release compilation do not require a database. CI provisions PostgreSQL.

Run the backend with DATABASE_URL and SPECTOR_API_KEYS_JSON set in its process
environment. The default listeners bind to loopback. Set RUST_LOG to control JSON
logs. Example credential schema (replace UUID and generate a high-entropy token):
```json
[{"tenant_id":"11111111-1111-4111-8111-111111111111","token":"REPLACE_WITH_RANDOM_32_PLUS_CHARACTER_TOKEN","scope":"read_write"}]
```
For production, provision secrets from a secret manager, terminate TLS in a
trusted ingress, isolate network access, create proper database roles and
backup/restore policies. See docs/OPERATIONS.md. Compose is development only.

## Layout
- crates/spector-core: transport-neutral domain types and EventStore contract.
- crates/spector-config: validated startup configuration and credential registry.
- crates/spector-storage: PostgreSQL database, migrations, transactions.
- crates/spector-api: REST, protobuf/gRPC and shared application service.
- crates/spector-server: executable, lifecycle, diagnostics and configuration.
- crates/spector-map-data: verified OSM PBF, GeoJSON/GeoJSONL, GeoParquet import, version catalog, rollback, read API and operator CLI.
- crates/spector-routing: pinned-graph A* route search, static objectives, endpoint snaps and route geometry.
- crates/spector-dispatch: graph-aware pickup ranking, bounded claims and optimal batch matching.
- crates/spector-trip: deterministic lifecycle and versioned assignment commands, durable journal contracts.
- crates/spector-fleet: hybrid registry, expiring driver/vehicle sessions, bounded GPS-based candidate selection.
- crates/spector-eta: current-condition route ETA, vehicle-to-pickup and passenger legs, snapshot/quality/coverage contracts.
- crates/spector-traffic: directional fleet probes, per-vehicle robust aggregation, version-pinned dynamic edge costs and freshness policies.
- crates/spector-telemetry: vehicle fix schema, quality and freshness policy, spatial candidate ranking, road candidate adapter.
- crates/spector-maps-delivery: regional MVT compilation, PMTiles storage, versioned HTTP origin and MapLibre styles.
- crates/spector-geocoding: Tantivy bilingual search, GeoRust area anchors, R*-tree reverse lookup, source-pinned gazetteer and conservative pickup suggestions.
- crates/spector-route-matrix: reusable matrix engine, work budgets, input deduplication, operator CLI.
- crates/spector-road-graph: Saudi taxi road topology, restriction normalization, geodesic distances, R*-tree lookup, immutable graph artifacts and operator CLI.
- docs: architecture, APIs, operations, dependency policy and roadmap.
- .github/workflows/ci.yml: formatting, lint, tests, release build and dependency audit.

## Delivery and next block
ZIP paths are relative to the intended repository root (including .github).
Extract into a new repository or inspect before applying to an existing tree.
No deployment, cloud resource or external repository is modified by this archive.
Next: Block 13, Dispatch Engine. Do not add placeholder routing endpoints or claim
production scale before measurement.
