# Core API v1
Versioned REST and protobuf contracts. Authorization: Bearer <integration-token>.
GET /health/live and GET /health/ready are public (restrict at ingress in production).
Read/Write scope includes read; read_only cannot append.

| HTTP method/path | gRPC CoreService method | Purpose |
|---|---|---|
| GET /health/live | standard grpc.health.v1.Health/Check | Process health |
| GET /health/ready | CheckReady | Journal/schema availability |
| GET /v1/info | GetInfo | Version and implemented capabilities |
| POST /v1/events | AppendEvent | Append or replay tenant event |
| GET /v1/events?after=0&limit=50 | ListEvents | Cursor page |

Standard gRPC health denotes listener lifecycle, not ongoing database health;
use CheckReady for database readiness. The gRPC protobuf is the authoritative
transport contract, checked in under crates/spector-api/proto/spector.proto.

Event input: kind (dotted lowercase names, ≤96 bytes), idempotency_key (1–128
ASCII letters, digits, dash, underscore, dot or colon), payload (JSON object
≤64 KiB serialized; no U+0000). Body limit 128 KiB. Unknown input fields are rejected.
The server generates event_id (UUID v4), sequence (positive 64-bit integer per
tenant), occurred_at (UTC RFC3339), tenant_id (authenticated tenant UUID).
JavaScript applications should consider BigInt/string-safe handling for sequence
values outside Number's safe integer range; gRPC provides int64.

Page input: after nonnegative integer (default 0), limit 1–100 (default 50).
Output: events, next_after, has_more. Persist next_after after processing the page.

Domain errors:
| HTTP | gRPC | Code |
|---|---|---|
| 400 | INVALID_ARGUMENT | invalid_request |
| 401 | UNAUTHENTICATED | unauthenticated |
| 403 | PERMISSION_DENIED | forbidden |
| 409 | ALREADY_EXISTS | idempotency_conflict |
| 503 | UNAVAILABLE | unavailable |
| 500 | INTERNAL | internal |

HTTP errors from application handlers have JSON code and message fields.
Protocol errors, router method errors and infrastructure-level timeout responses
can differ; oversized body returns 413. Never retry invalid/auth/conflict errors
blindly. For timeouts or temporary failures, use bounded exponential backoff
with the same idempotency key and payload. No event may be considered acknowledged
before the append response confirms it.

## Block 07 map origin (separate read-only process)
The native `spector-maps-delivery serve` executable provides immutable XYZ
MVT tiles, TileJSON and MapLibre styles. See [MAPS_DELIVERY.md](MAPS_DELIVERY.md)
for the exact paths and response/cache semantics. It is separate from the
authenticated journal API described above, binds to loopback by default,
requires a trusted checksummed PMTiles release at startup, and does not
expose tenant data or call upstream map providers.

## Block 08: authenticated vehicle telemetry (REST)
| Method | Path | Scope |
|---|---|---|
| POST | /v1/telemetry/fixes | read_write |
| GET | /v1/telemetry/vehicles/{vehicle_id}/location | read_only or read_write |
| GET | /v1/telemetry/vehicles/{vehicle_id}/history | read_only or read_write |
| GET | /v1/telemetry/nearby | read_only or read_write |

Tenant identity comes exclusively from the existing bearer credential.
Location data is returned with Cache-Control: private, no-store. The
response to an unknown/unpublished vehicle is {"location":null}; another
tenant's vehicle is indistinguishable from an unknown one. API v1 core
event contracts remain compatible. Existing gRPC core methods continue
working but telemetry is REST-only for this block. See
[TELEMETRY.md](TELEMETRY.md) for exact GPS fields, quality, freshness,
pagination, limits, retention and sample replay contract.

## Block 09: Traffic Intelligence REST
When `SPECTOR_TRAFFIC_GRAPH_PATH` is configured on the server:
- `GET /v1/traffic/manifest` — active graph, latest tenant snapshot metadata
  and its freshness (no edge observations).
- `GET /v1/traffic/edges/{edge_id}?graph_sha256=...` — one directed edge.
- `GET /v1/traffic/edges?graph_sha256=...&ids=0,1,2` — up to 100 distinct
  valid directed IDs in input order, one atomic generation read.
All require existing tenant credentials (read-only or read-write). No tenant
parameter, no public publish endpoint, no shared cache. Wrong/missing hash or
unknown/duplicate ID: 400. Disabled graph or unavailable store: 503. Missing,
expired or future snapshot returns 200, unknown condition with static
baseline; only a fresh observation supported by at least three distinct
vehicles has `fleet_probes` provenance. Full schema and semantics: [TRAFFIC.md](TRAFFIC.md).

## Block 10: ETA REST
When the same pinned `SPECTOR_TRAFFIC_GRAPH_PATH` is configured:
- `POST /v1/eta/route`: JSON `graph_sha256`, `origin`, `destination`,
  optional `avoid_tolls` (false). Coordinates use WGS84 `lon`, `lat`.
- `POST /v1/eta/ride`: JSON `graph_sha256`, `vehicle_id`, `pickup`,
  `destination`, optional `avoid_tolls` and `pickup_wait_seconds`
  (default 0, 0–600). The latest location is retrieved from the authenticated
  tenant, not supplied by this client. Both methods are read-only and accept
  integration read or write scopes; responses are private/no-store.
- Response: versioned context (graph, evaluation time, snapshot status and
  metadata), one or two leg estimates with full path, durations, coverage,
  departure/arrival times; ride also includes fix age/accuracy and total
  elapsed seconds. Zero road travel is explicit.
- 400 invalid request/graph; 401 missing/bad credential; 413 body too large;
  422 `no_route` or `vehicle_location_unavailable`; 503 disabled,
  busy, storage/timeout or search/output budget; 500 corrupt generation or
  internal invariant. No fake zero ETA for unavailable plans.
No dispatch side effects. See [ETA.md](ETA.md) for limitations.

## Hybrid fleet v1
See [FLEET.md](FLEET.md) for all nine method/path operations, request
examples, lifecycle/CAS, paging, candidate schema, error behavior and
server-to-server auth. Capability `hybrid_fleet_rest_v1` is enabled by
the server's PostgreSQL fleet adapter, independently of the optional
traffic graph. Existing paths remain unchanged.

## Trip lifecycle v1
See [TRIP.md](TRIP.md) for five private REST operations, explicit command schemas, optimistic revisions, replay, journal pagination and active claims. GET /v1/info and additive gRPC info runtime_mode advertise the deployment environment.

## Block 14 — pricing and fare
See PRICING.md for private tenant tariff, quote, acceptance and completed-trip fare endpoints. No money capture or fiscal receipt.

## Block 15 — demand intelligence

- POST /v1/demand/coverage — immutable tenant/slot completed-intake attestation (write scope).
- POST /v1/demand/analysis — bounded private zone forecast, supply census and advisory transfer preview (read scope).

See [DEMAND.md](DEMAND.md) for schemas, coverage semantics, examples and limits.

## Block 16 — airport and regional mobility

Authenticated policy publish/list/detail/retire, airport FIFO queue snapshot/join/withdraw/claim/audit, and directed regional ETA preview. See [MOBILITY.md](MOBILITY.md) for routes, request types, authority model and limits.

## Enterprise integration (17)

The /v1/enterprise API uses distinct operator/connector authentication and versioned pull/ack contracts. See [Enterprise integration](ENTERPRISE.md).

## Simulation & Sandbox (18)

The /v1/sandbox/runs endpoints support native sandbox job submission, status/list, and cooperative cancellation. They are forbidden in Production. See [Simulation specification](SIMULATION.md).
