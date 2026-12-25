# Operations

| Variable | Default/requirement |
|---|---|
| DATABASE_URL | required postgres:// or postgresql:// URL |
| SPECTOR_API_KEYS_JSON | required nonempty credential array (max 256 distinct tokens) |
| SPECTOR_HTTP_ADDR | 127.0.0.1:8080 |
| SPECTOR_GRPC_ADDR | 127.0.0.1:50051 |
| SPECTOR_DB_MAX_CONNECTIONS | 16 (1–512) |
| SPECTOR_REQUEST_TIMEOUT_SECONDS | 10 (1–120) |
| SPECTOR_CONCURRENCY_LIMIT | 128 (1–4096) shared business ingress limit and separate data-operation limit |
| SPECTOR_CPU_WORKERS | 2 (1–32, capped by concurrency limit); shared routing/ETA/geocoding blocking pool |
| SPECTOR_OBSERVABILITY_HTTP_ADDR | unset by default; explicit distinct loopback address for private diagnostics |
| SPECTOR_SHUTDOWN_TIMEOUT_SECONDS | 20 (1–120) |
| SPECTOR_AUTO_MIGRATE | true; false for separate migration deployments |
| SPECTOR_ALLOW_INSECURE_BIND | false; true only on a trusted private network behind TLS |
| RUST_LOG | info,tower_http=warn |

Never deploy plaintext public HTTP or gRPC. Local Compose publishes loopback-only
ports and uses a private bridge. Use a TLS ingress supporting HTTP/2 for gRPC.
Require TLS for remote PostgreSQL (appropriate sslmode and CA) and restrict DB
network access. Do not expose health endpoints to arbitrary clients publicly.

Startup checks configuration, connects to database, applies migrations when
enabled, checks schema readiness, binds both sockets, then accepts traffic.
Startup fails closed if database, credentials or listeners are invalid. Use
`spector-backend --migrate-only` with a privileged migration role; configure
`SPECTOR_AUTO_MIGRATE=false` for runtime access with minimal grants. Both modes
require valid core configuration. Keep coordinated schema compatibility when
rolling out new releases. Back up the DB before migrations.

SIGTERM / Ctrl-C initiates graceful shutdown of both listeners and marks gRPC
service not serving, allowing in-flight requests to complete until the configured
deadline. The pool is then closed. Inspect structured stderr for startup problems.
Do not log credentials, event bodies, or connection strings.

For key rotation, stage additional tokens with the same tenant and appropriate
scope, restart with the updated registry, migrate clients, remove old tokens
and restart. Clients must retain idempotency keys across retries.

Block 01 does not yet implement retention or deletion workflows, RLS, external IAM,
service metrics export, production TLS, distributed tracing, HA failover, PII
classification or compliance certification. Use synthetic non-personal payloads.
Do not store real GPS traces or passenger data until retention/privacy/security
requirements are implemented and validated.

Database backups, retention and restore rehearsals are operator responsibilities.
Use separate production and sandbox databases, credentials and ingress; never
execute these tests against a production database.

## Telemetry data operations (Block 08)
Migration 0002 adds telemetry tables; automatic migration or the existing
`--migrate-only` applies them before serving. Readiness checks both tables.
No automatic destructive cleanup. Configure a scheduled private maintenance
job using `spector-backend --prune-telemetry 7 10000` (days 2–90, batch
1–10,000), verify the actual data-retention requirements with the operator,
repeat bounded batches as necessary, and monitor sample-table growth.
A purge affects GPS records across all tenants in the configured database;
do not point a test or test maintenance command at a shared/production DB.
See docs/TELEMETRY.md for privacy and retention semantics. No GPS payload
or vehicle ID/coordinates are logged by the HTTP trace configuration.

## Traffic operations (Block 09)
Migration 0003 adds a tenant/device-time telemetry index plus aggregate
snapshot/edge tables. Applying it to a large populated GPS ledger can
require a maintenance window: test on a realistic copy, plan lock and disk
budgets. Set optional `SPECTOR_TRAFFIC_GRAPH_PATH` to a trusted, read-only
checksummed regional graph artifact to enable the traffic REST surface.
Run `spector-backend --build-traffic TENANT_UUID GRAPH_PATH` from an
authorized worker with DATABASE_URL; schedule 30–60 second runs per
tenant (not built-in), measure actual computation time and coverage and
do not overlap jobs. Read-only API DB role may use SELECT on the aggregate
tables; the operator role additionally needs telemetry SELECT plus
aggregate insert/update/delete. Expired/missing coverage is explicit and
does not fail unrelated backend readiness. Retired graph snapshots need an
explicit operator retention policy. See [TRAFFIC.md](TRAFFIC.md).

## ETA operations (Block 10)
No additional migration: the complete latest traffic generation is read
from Block 09 tables. Enabling the pinned traffic graph also prepares
the shared ETA router. API uses read-only traffic and telemetry queries;
keep the operator worker publishing at 30–60 second intervals.
The regional ETA endpoint limits each leg to 100,000 expanded states,
800,000 examined transitions and 2,000 traversed segments. At most four
ETA jobs per server process (or the configured lower shared concurrency
limit); the permit stays held even if a blocking search outlives the HTTP
timeout. Monitor actual latency, graph size, generation coverage and
failures; no national throughput claim. A full generation read per quote
is intentionally bounded but not yet a distributed cache. Reject corrupt
generations; DB failures return unavailable rather than hiding errors as
normal missing-probe fallback. See [ETA.md](ETA.md).

## Hybrid fleet operations (Block 11)
Migration 0004 creates the registry and availability-session tables with
tenant-qualified unique, foreign-key and pagination indexes. Apply using
the existing migration mechanism before starting the upgraded API. No
existing table is removed or altered. Database credentials need SELECT/
INSERT/UPDATE on the fleet tables; candidate reads need telemetry SELECT.
The clock must remain synchronized across database/server/devices;
published GPS ages and leases are authoritative on the database clock.
Recommended initial lease heartbeat cadence 30 s, lease TTL 120 s.
Monitor session conflicts, expired leases, GPS coverage and candidate budget
responses. For large providers, disabling is a single atomic transaction
with row locks; measure lock duration and batch/operator workflows on a
representative database before national operation. Retain closed shifts
under an approved policy; no automatic fleet retention job is configured.
Do not run test scripts against production. See [FLEET.md](FLEET.md).

## Block 12
Migration 0005 adds trip and journal tables, active-claim indexes and runtime identity. Local MacBook Compose is preferred for Sandbox. Back up existing DB before migration and verify lock budget for the new session identity constraint. Operator must reconcile lost/expired shifts with release/cancel/abort. Do not auto-relabel DBs. See TRIP.md and MACBOOK_SANDBOX.md.

Block 19 adds a serving-only PostgreSQL session timeout, bounded ingress, private
metrics and reproducible local measurements. See [Reliability](RELIABILITY.md).

Block 20 production defaults intentionally differ from Sandbox. See
[Production release](PRODUCTION_RELEASE.md) for mandatory private digest file,
explicit migration command, restricted runtime role, graph pinning and remote
PostgreSQL TLS. The existing auto-migrating container is Sandbox-only.
