# Architecture decision record — Block 01

## Layering
```
spector-server
  -> spector-api -> spector-config -> spector-core
                 -> spector-core
  -> spector-storage -> spector-core -> EventStore trait
```
The transport layer receives a credential, resolves a Principal (tenant and scope),
validates the request and calls the same application service for REST and gRPC.
Only the storage adapter knows SQLx/PostgreSQL. No cycles and no coupling to a map
provider. Future map and mobility crates depend on core contracts where appropriate,
not HTTP, gRPC or database code.

## Durable event journal
Each tenant has an independent monotonic sequence. A transaction takes the tenant
sequence row lock before checking its idempotency key and assigning the next sequence.
The transaction atomically commits both sequence and event. This avoids cursor gaps
caused by interleaved commits for a single tenant. A retry after network failure
must reuse both key and content. Conflicting content is rejected. Poll using the
last returned sequence, not a timestamp. Sequence values are scoped to a tenant.

The event journal is a first durable integration primitive, NOT a general-purpose
high-throughput GPS stream. The per-tenant lock intentionally serializes appends;
measure it and introduce a separate partitioned telemetry path in Block 08.
The core journal does not claim exactly-once execution of external side effects.
Consumers must be idempotent and maintain their own durable cursor. Future business
state mutations and outbox events must be committed in the same DB transaction.
No Kafka/NATS broker is introduced before use cases and throughput measurements.

## Isolation and failures
Tenant identity comes only from credentials, never from caller-provided tenant ID.
Every storage query is tenant-scoped. The shared database role is trusted: PostgreSQL
row-level security, independent tenant encryption keys, tenant lifecycle and external
IAM are not implemented in this block. Test isolation independently before production.
Errors are stable, typed and hide SQL and credential details. Tokens are hashed using
SHA-256 and compared with subtle; the source secrets still live in the process
environment. High-entropy credentials are required. This is integration-key auth,
not end-user authentication, OAuth, or enterprise identity management.

Application data operations are concurrency-limited across both transports and
time-bounded. Database pooling, message limits, bounded event pages and graceful
shutdown prevent obvious unbounded paths. Per-tenant quotas, global ingress rate
limiting, encrypted secret rotation, abuse detection and production observability
are later enterprise requirements. No million-user benchmark has been run.

## Strategic boundary
All owned engine source is Rust. Use audited existing Rust implementations when
appropriate. SQL migration scripts, configuration, Docker/CI and testing scripts
are not engine runtime code. PostgreSQL is a separate infrastructure service.
Some ecosystem dependencies use platform/native code (e.g. crypto, OS, build tools);
no C/C++ routing core is included. Strict dependency/native audits must accompany
new computational engines. Do not claim a purely Rust transitive process while
using such dependencies.

## Block 07: independent map delivery process
`spector-maps-delivery` consumes the already verified regional snapshot,
road graph and gazetteer; neither graph routing nor geocoding depends on the
HTTP origin. The origin opens a checksummed PMTiles archive once using a
pinned local file handle. It is scaled independently from the trip API and
may sit behind an HTTP cache. Map versions are content hashes; changing a
catalog's active release never mutates an existing published archive.
A versioned source adapter controls display layers; established Rust libraries
provide projection, clipping, MVT encoding and archive IO. See the map delivery
documentation for limitations, geographic scope and client font requirements.

## Block 08: durable location ingestion
GPS telemetry is an independent service boundary within the same native Rust
backend executable. It does not use the tenant-serialized event journal.
A PostgreSQL vehicle guard row serializes only that tenant/vehicle pair;
an immutable sample ledger records arrival disposition and a latest pointer
references the last published fix. Read queries use tenant-qualified keys.
GeoRust supplies distance calculations, native GiST accelerates coarse
spatial selection and exact ranking uses the shared telemetry domain.
The existing graph returns release-pinned road candidates, not a path match.
Location responses are private/noncacheable and request traces omit URIs.
Future blocks consume this contract rather than inventing new GPS storage.
See [TELEMETRY.md](TELEMETRY.md) for scope and limitations.

## Block 09: traffic intelligence
The operator runs a separate bounded computation process using the same
backend executable and immutable road graph as routing. It reads one
tenant-scoped, complete five-minute window of the durable telemetry ledger,
runs conservative directed same-segment pair matching with shared R*-tree
and GeoRust, and reduces per-vehicle medians into per-segment fleet medians.
Three distinct vehicles are required; the result contains no GPS points or
vehicle IDs. PostgreSQL replaces the latest per tenant/graph generation in
one transaction, guarded by monotonic cut time. A single MVCC query returns
metadata and requested edge observations. API reads use authenticated tenant
and explicit graph fingerprint; stale or missing observations produce
unknown condition and static speed fallback. No claim of anonymous,
network-wide live traffic, closure detection, dynamic route selection or
calibrated ETA is made. See [TRAFFIC.md](TRAFFIC.md).

## Block 10: ETA planning
One prepared router shares the verified RoadGraph through Arc with traffic.
The existing A* uses immutable graph-pinned sparse speed overrides for
partial and full road segments; the baseline-speed heuristic remains a
lower bound because overrides never increase baseline speeds. Static CLI
and matrix searches retain their existing cost model. A bounded single
PostgreSQL statement reads the complete latest aggregate generation for
the authenticated tenant, not individual edge reads that may mix releases.
ETA validates generation completeness, identities, metadata and counts,
suppresses expired/future observations, selects a path and returns both
baseline and estimated road time on that path. Ride estimates use the
tenant's fresh GPS and preserve the pickup road snap and incoming turn
restrictions across the two legs. Both legs use one frozen evaluation.
No off-road travel is fabricated. A separate four-per-process maximum
blocking-work semaphore and shared application permit are held until
completion even after client timeout. See [ETA.md](ETA.md).

## Block 11: hybrid supply
`spector-fleet` is a transport-neutral domain crate over the existing
core and telemetry contracts. The storage adapter locks provider, driver,
vehicle and session, in that order when needed; active-driver and
active-vehicle uniqueness are enforced by PostgreSQL across replicas.
Registry identities are immutable. Provider status changes serialize
against child session opens; disabling a registry row and closing impacted
sessions commit together. Candidate reads join latest published telemetry,
active sessions and enabled identities in one SQL statement; exact
distance/filters are checked in Rust. The result's session revision is
a concurrency input for later dispatch, not an assignment. No new
external service or dependency.

## Block 12
Pure Trip lifecycle; transactional SQLx adapter locks trip then provider/driver/vehicle/session (never the reverse). One atomic state update + active supply reservation + immutable ordered journal. Fleet queries exclude assigned supply. Deployment database mode prevents accidental Sandbox/Production reuse.

## Block 15 demand intelligence

The portable spector-demand crate uses existing trip/fleet/telemetry primitives. PostgreSQL supplies tenant-scoped immutable creation counts, attestation state and fleet qualification from one read-only repeatable-read snapshot; the bounded model returns zone metrics and advisory transfers. API shares auth/concurrency/timeout and never mutates other engines. Migration 0008 adds coverage and indexed windows.

## Block 16 airport and regional mobility

The spector-mobility domain contains immutable operator policy, zone, queue and corridor contracts. The SQLx adapter serializes queue admission/claim by policy row; shared fleet locking fences airport waiting supply from generic assignments and live census. Existing ETA/Dispatch plan supplies graph-pinned evidence, commit combines FIFO ticket, Trip revision/journal and claim audit atomically. Directed regional preview reuses ETA without mutating business state. 0009 migration is required.

## Enterprise integration (17)

Block 17 adds spector-enterprise (pure Rust domain/port), spector-api private routes, and PostgreSQL transactional source projections via deferred constraint triggers. No external message broker or paid service. See [Enterprise integration](ENTERPRISE.md).

## Simulation & Sandbox (18)

Block 18 adds spector-simulation, a pure streamed virtual-time engine plus CLI, and a bounded process-local background computation manager in spector-api. Shared assignment and fare primitives and optional actual pinned route matrix; no DB writes or promotion of synthetic data.
