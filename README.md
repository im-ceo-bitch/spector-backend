# Spector Backend — Modular Architecture 2.0 (permanent CI compatible)

**Development baseline:** CORE-07.1 · MAPS-17 · LAB-01–06 + LAB-M01 foundation. A unified Rust workspace. Sandbox only until authorized production acceptance.

- [Modular development standard (RU)](platform/docs/MODULAR-DEVELOPMENT-STANDARD-2.0.md)
- [Root overlay migration and existing CI](platform/docs/MIGRATION.md)
- [Mobility Lab plan 2.0](labs/docs/mobility-lab/MASTER-PLAN-2.0.md)
- [Core 07.1](core/docs/core-foundation/CORE-07.1.md)
- [Maps plan 2.0](maps/docs/MAPS_MASTER_DEVELOPMENT_PLAN_2_0.md)

The existing Apply workflow is unchanged and only extracts files. The owner packer and independent preflight are mandatory before upload; deletions and shared changes are Git PRs, not ZIPs. This specific reviewed architecture overlay is an exception. After applying it, former moved files remain as inactive copies because the original extractor cannot delete. Only the explicitly listed workspace members and new owner directories are canonical; see platform/contracts/legacy-inactive.json. Do not run, edit, import or package retired copies. Full snapshots and old cumulative ZIPs must never be submitted to the automatic updater. Prior documentation and evidence remain historical; use the path mapping and current standard above.

---

# Spector Backend — Blocks 01–12 · Core, Maps, Routing, Telemetry, Traffic, ETA, Hybrid Fleet & Trips
Core 0.1.0 / Map Data 0.2.0 / Road Graph 0.3.0 / Routing 0.4.0 / Route Matrix 0.5.0 / Geocoding 0.6.0 / Maps Delivery 0.7.0 / Location & Telemetry 0.8.0 / Traffic Intelligence 0.9.0 / ETA 0.10.0 / Hybrid Fleet 0.11.0 / Trip Lifecycle 0.12.0 | Private source distribution | First market: Saudi Arabia

This repository is the native Rust foundation of Spector Maps and Spector Mobility. Block 02 adds a native map ingestion/catalog CLI and immutable dataset library. See maps/docs/MAP_DATA.md for actual map import commands. Block 03 compiles a pinned OSM dataset into a direction-aware Saudi taxi graph with explicit turn restrictions and nearby-road queries. See maps/docs/ROAD_GRAPH.md. Block 04 adds a direction- and turn-aware Rust route engine, static fastest/shortest objectives, endpoint snapping and route geometry. See maps/docs/ROUTING.md. Block 05 adds bounded, directed origin–destination matrices with shared one-to-many searches, deduplication and explicit reachability statuses. See maps/docs/ROUTE_MATRIX.md. Block 06 adds Saudi bilingual geocoding, reverse nearby-place lookup and evidence-based pickup candidates, optionally checked through Route Matrix. See maps/docs/GEOCODING.md. Block 07 publishes source-pinned regional MVT/PMTiles archives and serves immutable XYZ tiles, TileJSON and MapLibre styles through a separate read-only Rust origin. See maps/docs/MAPS_DELIVERY.md. Block 08 adds durable tenant-scoped GPS ingestion, current locations, history and nearby queries; see maps/docs/TELEMETRY.md. Block 09 derives private directional traffic snapshots from persisted fleet GPS, publishes to PostgreSQL, and serves graph-bound speed estimates and explicit unknown/fallback; see maps/docs/TRAFFIC.md. Block 10 adds a graph-pinned, traffic-aware route and two-leg ride ETA engine, with authenticated REST and explicit location/snapshot quality; see maps/docs/ETA.md. Block 11 adds a persistent hybrid fleet registry, exclusive renewable availability sessions and GPS-filtered nearby supply; see core/docs/FLEET.md. Block 12 adds the deterministic trip state machine, transactional supply claims, idempotent commands, ordered journal and deployment mode isolation; see core/docs/TRIP.md. Block 13 adds traffic-aware dispatch, atomic automatic supply claims with decision audit, and reusable optimal batch matching; see core/docs/DISPATCH.md. Block 14 adds SAR-halalas pricing, immutable operator tariff versions, route-based quotes and upfront fare agreements; see core/docs/PRICING.md. Block 15 adds Saudi-time zone-level demand forecasting, coverage attestations, GPS-qualified supply census and advisory redistribution; see core/docs/DEMAND.md. Block 16 adds operator-approved airport FIFO queues, atomic route-checked airport assignment and directed regional ETA planning; see core/docs/MOBILITY.md.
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
cargo run --locked -p spector-map-data -- --root data/maps sync maps/examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-synthetic --release v1 --dataset osm --output data/graphs/saudi-v1.json
cargo run --locked -p spector-routing -- compare data/graphs/saudi-v1.json --request maps/examples/routing/request.json
cargo run --locked -p spector-route-matrix -- data/graphs/saudi-v1.json --request maps/examples/route-matrix/request.json
```
The existing routing CLI and matrix time are static baselines, not live ETA. The ETA service uses the graph-bound current traffic overlay. See maps/docs/ROUTING.md and maps/docs/ROUTE_MATRIX.md.

## Native geocoding example
See [GEOCODING.md](maps/docs/GEOCODING.md) for the build/search/reverse/pickup CLI examples using the bundled invented fixture. The geographic data and graph must match exactly. Results are mapped suggestions, not a verified postal-address or stopping-permission service.

## Native map delivery
See [MAPS_DELIVERY.md](maps/docs/MAPS_DELIVERY.md) for PMTiles publication, map origin setup, bilingual styling and limitations. Run `bash scripts/maps-delivery-smoke.sh` for the invented fixture.

## Fleet traffic
See [TRAFFIC.md](maps/docs/TRAFFIC.md) for the optional pinned graph, operator computation, authenticated REST and automatic expiry semantics. Run `bash scripts/traffic-smoke.sh` with a disposable PostgreSQL and the built binaries.

## ETA planning
See [ETA.md](maps/docs/ETA.md) for traffic-aware point-to-point and two-leg ride planning. Set `SPECTOR_TRAFFIC_GRAPH_PATH` and use the graph SHA-256 from the authenticated traffic manifest.

## Hybrid fleet
See [FLEET.md](core/docs/FLEET.md) for registry, session lifecycle, fresh GPS candidates, status codes and operational limitations. Run `bash scripts/fleet-smoke.sh` against a disposable PostgreSQL with the built server.

## Trip lifecycle and MacBook Sandbox
See [TRIP.md](core/docs/TRIP.md) for durable trip state, explicit operator commands, active claims and journal pagination. [MACBOOK_SANDBOX.md](docs/MACBOOK_SANDBOX.md) describes the preferred local deployment. Run `bash scripts/trip-smoke.sh` against disposable PostgreSQL and the built server.

## Dispatch
See [DISPATCH.md](core/docs/DISPATCH.md) for preview, execution, replay and deterministic batch matching; [HYBRID_INFRASTRUCTURE.md](docs/HYBRID_INFRASTRUCTURE.md) for the free Cloudflare/native MacBook split.

## Airport and regional mobility

See [core/docs/MOBILITY.md](core/docs/MOBILITY.md) for operator policies, queue admission/reservation, route-checked airport claims and regional preview.

## Demand intelligence

See [core/docs/DEMAND.md](core/docs/DEMAND.md) for private coverage and analysis APIs, limits, forecast semantics and integration.

## Pricing and fare
See [PRICING.md](core/docs/PRICING.md) for tariff, tax, quote and fare lifecycle. The new delivery is a cumulative overlay from Block 13; see [UPDATE_FROM_BLOCK_12.md](docs/UPDATE_FROM_BLOCK_12.md).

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
- maps/spector-map-data: verified OSM PBF, GeoJSON/GeoJSONL, GeoParquet import, version catalog, rollback, read API and operator CLI.
- maps/spector-routing: pinned-graph A* route search, static objectives, endpoint snaps and route geometry.
- core/spector-mobility: airport queue and directed regional mobility policy/decision contracts.
- core/spector-demand: coverage-aware seasonal demand analysis and advisory vehicle redistribution.
- core/spector-pricing: exact halala calculations, Saudi tariff versioning, immutable quote and agreement contracts.
- core/spector-dispatch: graph-aware pickup ranking, bounded claims and optimal batch matching.
- core/spector-trip: deterministic lifecycle and versioned assignment commands, durable journal contracts.
- core/spector-fleet: hybrid registry, expiring driver/vehicle sessions, bounded GPS-based candidate selection.
- maps/spector-eta: current-condition route ETA, vehicle-to-pickup and passenger legs, snapshot/quality/coverage contracts.
- maps/spector-traffic: directional fleet probes, per-vehicle robust aggregation, version-pinned dynamic edge costs and freshness policies.
- maps/spector-telemetry: vehicle fix schema, quality and freshness policy, spatial candidate ranking, road candidate adapter.
- maps/spector-maps-delivery: regional MVT compilation, PMTiles storage, versioned HTTP origin and MapLibre styles.
- maps/spector-geocoding: Tantivy bilingual search, GeoRust area anchors, R*-tree reverse lookup, source-pinned gazetteer and conservative pickup suggestions.
- maps/spector-route-matrix: reusable matrix engine, work budgets, input deduplication, operator CLI.
- maps/spector-road-graph: Saudi taxi road topology, restriction normalization, geodesic distances, R*-tree lookup, immutable graph artifacts and operator CLI.
- docs: architecture, APIs, operations, dependency policy and roadmap.
- .github/workflows/: existing permanent ZIP Apply and MacBook/Cloudflare deployment; unmodified.

## Delivery and next block
ZIP paths are relative to the intended repository root (including .github).
Extract into a new repository or inspect before applying to an existing tree.
No deployment, cloud resource or external repository is modified by this archive.
Next: Block 13, Dispatch Engine. Do not add placeholder routing endpoints or claim
production scale before measurement.

## Block 17 — Enterprise Integration Engine

Native Rust partner REST API with scoped credentials, durable transactional pull/ack feed and idempotent owned-trip intake. See [Enterprise integration](core/docs/ENTERPRISE.md). Migration 0010 captures a one-time current-state snapshot; use a separate dedicated sandbox DB.

## Block 18 — Simulation & Sandbox Engine

Deterministic virtual mobility workloads up to one million ride requests; compare greedy ETA against shared exact dispatch assignment with SAR economics. Offline CLI and bounded sandbox-only asynchronous REST jobs. [Scenario specification and report interpretation](labs/docs/SIMULATION.md). No simulated trip is written to production tables.

## Passenger iOS integration

Use [Mobile Integration 1.0](docs/MOBILE_INTEGRATION.md) for the isolated passenger Rust listener, pairing, native iOS flow and synthetic Saudi pilot. Operator APIs and sandbox simulation remain private.

### Mobile integration 2.0
See [MOBILE_INTEGRATION.md](docs/MOBILE_INTEGRATION.md) for attributed native tiles, pinned geocoding, demand/fleet context, airport/corridor policy binding, and isolated simulation.

## Block 19 — Reliability & Performance Engine

Shared fail-fast REST/gRPC admission, a separate map-response budget, bounded
dependency probes, per-connection PostgreSQL deadlines, private loopback
diagnostics and cooperative drain. Native Sandbox launcher defaults to a
32-request budget, 8 database connections and 2 route-computation workers.
No new dependency or migration. See [reliability runbook](docs/RELIABILITY.md)
and [validation evidence](docs/RELIABILITY_VALIDATION.md).

## Block 20 — Production, Security & Commercial Release

Production startup is deliberately fail-closed: digest-file operator auth,
explicit DBA migrations, exact migration checksums and deployment identity,
restricted runtime SQL login, loopback-only backend, verified remote DB TLS,
pinned routing artifact and non-cacheable private API responses. Includes
native release, backup/restore and operator handoff tooling.
See [production release](docs/PRODUCTION_RELEASE.md) and
[validation](docs/PRODUCTION_VALIDATION.md). Sandbox and mobile contracts remain
backward compatible. A partner pilot still needs acceptance and deployment.
