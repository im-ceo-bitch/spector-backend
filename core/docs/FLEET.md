# Spector Hybrid Fleet Engine 0.11.0

## Purpose and scope

A Saudi taxi operator can combine its company-owned supply, partner fleets
and independent drivers inside **one tenant**, using a common availability
contract. This is the supply-side foundation for the later Trip Lifecycle
and Dispatch engines, not a separate marketplace or a rider application.

Rust domain: `spector-fleet`. Real persistent SQLx/PostgreSQL adapter:
`spector-storage/src/fleet.rs`; migration `0004_fleet.sql`. Existing
Axum, Tokio, SQLx, Serde, UUID and Block 08 GeographicLib/GeoRust-based
coordinate utilities are reused. No additional external crate, map SDK,
Google API, or remote mobility provider is required. Internally all
business behavior is Rust; SQL is the existing persistence/index layer.

## Model

- Provider: a canonical UUID, opaque external reference, UTF-8 label,
  and type `owned`, `partner`, or `independent`. Independent means an
  operator-defined independent supply group (can have one driver/vehicle).
- Driver: canonical UUID, provider UUID, opaque external reference.
- Vehicle: canonical UUID, provider UUID, opaque external reference,
  exact class `economy`, `comfort`, `business`, `xl`, or `premium`,
  passenger seats 1–15, wheelchair accessibility flag. These are Spector
  product classes, not Saudi regulatory license classifications.
- Every record starts disabled, with revision 1. Operator must enable
  it explicitly. Creation is immutable/idempotent by tenant+UUID;
  an identical request returns the existing current state. Conflicting
  identity or duplicate external reference within tenant+kind is rejected.
  No deletion, transfer to another provider, or metadata edit in v1.
- A session ties a provider, driver and vehicle belonging to the same
  tenant and provider. Both driver and vehicle must be distinct and
  enabled, and provider enabled. One non-closed session per driver and
  per vehicle; database partial unique indexes enforce this even with
  multiple server replicas. Same session UUID + identity replays without
  starting another shift or extending a lease.

### Shift lifecycle

Open → available ⇄ paused → closed (terminal). Heartbeat preserves
state. Open, pause, resume and heartbeat set a 120-second lease.
Recommended initial heartbeat interval: 30 seconds. The database clock
is evaluated after acquiring relevant locks. Session transitions use
expected revision (compare-and-set), so a late command cannot overwrite
a newer state. Close is idempotent if already closed and revision matches;
retry other commands by reading the revision/state, not guessing.
A heartbeat never revives an expired lease. Open a new session with
a new UUID to return to service.

Provider disabling atomically closes all its non-closed sessions;
driver or vehicle disabling closes its matching session.
Re-enabling a registry entity never reopens earlier shifts. Registry
status uses optimistic revision checks; setting the same value with the
current revision is an idempotent no-op. Expired sessions never enter
candidate results and are closed lazily when their driver or vehicle
is used in a new session. Persisted `open_only=true` lists non-closed
records, **including expired leases**; evaluate lease time before display.

### Available-supply query

1. Join the active session, all enabled registry rows, and **latest
   published** telemetry fix with tenant-qualified keys.
2. Exclude GPS older than 30 seconds, future recorded/received times,
   reported accuracy worse than 25 metres, paused/closed/expired sessions.
3. Filter provider, provider type, exact service class, seat capacity
   and wheelchair-accessible flag if specified.
4. Use existing native PostgreSQL point/GiST bounds, then exact
   GeoRust WGS84 geodesic distance in metres (not road distance/ETA).
5. Stable ordering: distance then vehicle UUID. Max 100 results, radius
   1–10,000 m, exact ranking over at most 4,096 bounding candidates.
   If the prefiltered set exceeds that budget return 503 with a specific
   error; never silently truncate before ranking.

Coordinates use the same Saudi operational envelope (33–57°E, 15–34°N)
as the map/telemetry foundation; this is a conservative rectangle, not a
national-border polygon. Uses the existing telemetry vehicle UUID exactly;
operator is responsible for canonical vehicle ID mapping and device trust.
GPS and registry metadata are operator-supplied assertions.

Candidate results expose session UUID/revision, provider and vehicle/driver
references, vehicle class/capacity/accessibility, lease expiry, coordinate,
recording time, GPS age, reported accuracy and straight-line distance;
`schema_version:1`, `evaluated_at_ms` are included. A result is a
read-time snapshot, **not an offer, assignment, reservation, verified
vacancy, or exclusive conditional claim**. The next Dispatch engine must
choose using road/ETA data and atomically reserve supply with the Trip
Lifecycle engine. An external platform may have already occupied it.

## REST contract

Use server-to-server Bearer credentials from the existing auth registry.
Only read-write scopes may mutate; read-only scopes can read fleet data for
their tenant. No public rider/driver authentication in this block.
All fleet responses use private/no-store. All timestamps Unix ms UTC.

| Method | Path | Input |
|---|---|---|
| POST | /v1/fleet/registry | tagged registration |
| GET | /v1/fleet/registry | kind, fleet_id?, after_id?, limit? |
| GET | /v1/fleet/registry/{kind}/{id} | UUID |
| POST | /v1/fleet/registry/{kind}/{id}/status | expected_revision, enabled |
| POST | /v1/fleet/sessions | id, fleet_id, driver_id, vehicle_id |
| GET | /v1/fleet/sessions | fleet_id?, after_id?, open_only?, limit? |
| GET | /v1/fleet/sessions/{id} | UUID |
| POST | /v1/fleet/sessions/{id}/transition | expected_revision, action |
| GET | /v1/fleet/candidates | lon, lat, radius_m, fleet_id?, provider_kind?, service_class?, min_seats?, require_wheelchair_accessible?, limit? |

Example registry bodies (generate your own UUIDs):
```json
{"kind":"provider","id":"11111111-1111-4111-8111-111111111111","external_ref":"fleet-riyadh-01","label":"أسطول الرياض","provider_kind":"partner"}
```
```json
{"kind":"driver","id":"22222222-2222-4222-8222-222222222222","fleet_id":"11111111-1111-4111-8111-111111111111","external_ref":"driver-01"}
```
```json
{"kind":"vehicle","id":"33333333-3333-4333-8333-333333333333","fleet_id":"11111111-1111-4111-8111-111111111111","external_ref":"vehicle-01","service_class":"comfort","passenger_seats":4,"wheelchair_accessible":false}
```
Enable each with `{"expected_revision":1,"enabled":true}` on its status
endpoint. Registry writes return `{item,created}` on POST create; status
returns the updated registry entry. Opening a session:
```json
{"id":"44444444-4444-4444-8444-444444444444","fleet_id":"11111111-1111-4111-8111-111111111111","driver_id":"22222222-2222-4222-8222-222222222222","vehicle_id":"33333333-3333-4333-8333-333333333333"}
```
Supply fresh GPS through the existing `POST /v1/telemetry/fixes` with
vehicle UUID 3333… (see TELEMETRY.md). Query:
```sh
curl -fsS 'http://127.0.0.1:8080/v1/fleet/candidates?lon=46.67&lat=24.7&radius_m=2000&min_seats=4' -H "Authorization: Bearer $SPECTOR_TOKEN"
```
Transition body `{"expected_revision":1,"action":"pause"}`; actions
`heartbeat`, `pause`, `resume`, `close`. Lists use UUID keyset
pagination, default 50/max 100, with `items`, `has_more`,
`next_after_id`. Optional query fields may be omitted. Invalid UUID
or unknown fields are rejected. Status codes: 201 created, 200 replay/read/
transition; 400 invalid; 401 unauthenticated; 403 read-only mutation;
404 missing or wrong tenant/type; 409 conflicting identity, busy supply
or stale revision; 422 disabled/expired/closed; 503 database/timeout/
candidate-budget; 500 unexpected invariant failure. A 503 never proves
a mutation did not commit: retry create with identical UUID or read
current state before issuing another versioned command.

## Boundaries for commercialization

- No live green-taxi operator API, permit/KYC, vehicle ownership proof,
  device attestation, independent identity reconciliation or driver-level
  authentication yet. Do not place fleet service tokens in public apps.
- No external fleet adapter, pricing, ride reservation, online payment,
  city demand forecast, driver compensation or busy/assigned trip state yet.
- Tenant separation is enforced by adapter SQL and composite constraints;
  operations rely on trusted server credentials, not a per-driver security
  boundary. No append-only regulatory status-transition audit log yet;
  retained session metadata has revision and terminal reason.
- The REST surface is operator-private; expose no GPS or driver details to
  public consumers until the necessary authorization/redaction layer.
- Actual nationwide data, Saudi licensing/integration requirements,
  full load and latency benchmarks, retention/purge workflows and
  deployment approvals remain to be validated. Test coordinates and
  names in this archive are synthetic; no regulatory claims are made.
