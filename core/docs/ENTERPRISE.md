# 17 — Spector Enterprise Integration Engine v1

A native Rust integration boundary for an existing Saudi taxi operator's
dispatch/CRM/fleet systems, not a replacement UI or a claim of an official
government integration. Existing trip, fleet, fare and mobility databases
remain authoritative; the connector never writes raw database tables.
The same Rust binary and contracts run in sandbox or production against
**different databases**. PostgreSQL is required. Cloudflare free ingress
may front the native HTTPS origin; no new paid Worker, container, queue,
external map, messaging service or external data account is required.

## Contracts

Admin endpoints use the existing operator bearer and tenant scope.
Read-only operators may list/get; read-write operators provision, rotate
or revoke. A connector bearer is separate and cannot use normal operator
routes. Admin configuration is immutable; use another connector for changed
scope. Maximum 128 active connectors per tenant.

| Method | Path (prefix /v1/enterprise) | Credentials |
|---|---|---|
| POST | /connectors | operator write |
| GET | /connectors?limit=50&after_id=UUID | operator read |
| GET | /connectors/{id} | operator read |
| POST | /connectors/{id}/rotate | operator write |
| POST | /connectors/{id}/revoke | operator write |
| POST | /feed/pull | connector |
| POST | /feed/ack | connector |
| POST | /imports | intake-enabled connector |
| GET | /imports/{external_id} | owning connector |
| POST | /imports/{external_id}/cancel | owning connector |

Provisioning:
```json
{
  "config": {
    "id": "c8c8a477-e636-4aca-9df5-ab95f70c7306",
    "label": "Riyadh operator trial",
    "topics": ["trip", "fare"],
    "visibility": "own_trips",
    "trip_intake": true,
    "start_at": "earliest"
  },
  "secret_sha256": "<64 lowercase hexadecimal SHA-256 characters>"
}
```

Generate a **new random** 32-byte secret on the partner side, encoded
as 64 lowercase hex characters (e.g. `openssl rand -hex 32`). Hash the
exact 64 ASCII characters (no newline), e.g. pipe `printf '%s' "$SECRET"`
to `openssl dgst -sha256`. Keep the secret in a private secret manager.
Send only the hex digest when provisioning; send the original secret as
`Authorization: Bearer ...` from a server-side integration over TLS.
Never paste real tokens into source, logs, URLs, shared screenshots or
the passenger app. The operator must not use their normal token as a
connector secret. No plaintext secret or digest is returned by the API.
Rotation uses `{"expected_revision":1,"secret_sha256":"..."}`; revocation
uses `{"expected_revision":2}`. Old credentials stop authenticating after
commit; an already committed in-flight request cannot be undone. Rotation
does not reset the feed or import mappings. Retained digest history prevents
reuse or reassignment. Replays return the current connector descriptor.

- `tenant` grants selected topics across the authenticated tenant only.
  It is appropriate for the operator's internal integration, not for an
  unrelated travel partner.
- `own_trips` requires intake; only trip/fare topics are allowed and only
  trips imported by that connector are visible. External IDs are opaque
  1–80 ASCII characters, scoped to connector; never use passenger names,
  passports or phone numbers.
- `earliest` reads from the initial snapshot plus changes.
  `latest` starts after the committed tenant high-water mark.
- Successful writes: 201 new provision/import; 200 replay, rotation,
  revocation, cancellation and ACK. Error status 400 malformed, 401 bad
  credential, 403 forbidden, 404 missing/out of scope, 409 conflict,
  503 temporarily unavailable. Unknown JSON fields rejected.

## Durable synchronization

Pull: `{"limit":100}` (1–100). A response has schema_version, runtime_mode,
connector_id, acknowledged_through, delivery (null if no events), events,
replayed. Every event has schema_version, tenant-local monotonic sequence,
topic, kind, canonical entity_id, occurred_at_ms, snapshot, payload.
Only one outstanding delivery per connector. Retries return identical
delivery and events (including after key rotation or process restart);
requested limit does not resize an existing pending delivery. Filtered
sequences can have gaps. Do not infer loss from gaps. Acknowledge precisely:
```json
{"delivery_id":"<UUID from delivery.id>","through_sequence":123}
```
Apply the whole package durably first, preferably in a local DB transaction
with an idempotent inbox keyed by tenant + sequence, then ACK. Never ACK
prior to applying. On uncertain response retry pull/ACK. The server does
not accept arbitrary cursor advances or partial ACKs. Delivery is
**at least once**, not exactly once across networks.

Migration 0010 installs allowlisted deferred PostgreSQL triggers and a
per-tenant sequence counter: feed insert and source write commit or roll
back together. Commit serialization avoids out-of-order source transactions
causing permanent cursor gaps. Initial backfill is a consistent **current
state snapshot** (not reconstructed history); migration takes source-table
write locks, plan a maintenance window and backup on large databases.
Initial snapshots have snapshot=true. Source wall-clock timestamps can
differ from commit order; use sequence for ordering.

| Topic | Kind | Contract |
|---|---|---|
| trip | trip.state | revision, state, service class, canonical supply IDs, reason, timestamps |
| fleet | fleet.registry / fleet.session_state | registration/status, canonical IDs, session state and lease on observed change |
| fare | fare.accepted / fare.finalized | quote ID, SAR integer net/VAT/total halalas, timestamps |
| mobility | mobility.policy / airport.ticket_state | version, kind/IATA, active bounds, canonical IDs, queue status |

Payloads exclude coordinates, raw requests, GPS samples, external references,
free-text labels, payment details and credentials. Canonical pseudonymous
IDs are still potentially sensitive operational data. No raw telemetry,
demand forecasts, map tiles, upcoming policy schedules or automatic expiry
event when no source row changes. Read authoritative operator endpoints to
make live supply decisions; the feed is not a live GPS/lease service.
Timestamps are Unix UTC milliseconds; render local Saudi time using
Asia/Riyadh. Currency is SAR; use integer halalas rather than floats.

## Intake

POST /imports:
```json
{"external_id":"demo-booking-42","pickup":{"lon":46.67,"lat":24.7},
 "dropoff":{"lon":46.68,"lat":24.71},"service_class":"comfort",
 "passenger_count":2,"wheelchair_accessible":false}
```
Coordinates use the existing Saudi operating envelope validation, not
proof of service coverage or route accessibility. Server allocates the
canonical trip UUID and stores original mapping, trip and journal atomically.
Identical retry returns original creation receipt even if trip advanced.
Reuse with changed request is 409. GET status exposes only own imported
trip's canonical ID, revision, state and timestamps. Cancel body
`{"command_id":"<UUID>","expected_revision":1}`: only still-requested
trip can be cancelled by partner; once assigned contact the operator.
The normal engine controls dispatch, fare, airport queues and all other
transitions. No partner can assign a driver, override fare or inject GPS
via these endpoints.

## Operating limits / next steps

Use backoff/jitter for empty polls, 429/503 and transient network failures.
Request bounded JSON body and existing global server concurrency/timeouts.
Use TLS, private origin, per-partner network policies and secret management.
Feed, deliveries and credential ledger currently retain data: no automated
pruning, no claims of unlimited storage or million-user performance.
Benchmark retention, tenant sequence contention, recovery and throughput in
Blocks 18–19; do not delete unacknowledged data. No outbound webhooks,
official Saudi TGA/WASL/ZATCA API adapters, flight feeds, real operator
credentials, regulatory certification, automatic billing or production
deployment are implied. Validate operator API contracts, data residency,
retention, privacy, credential ownership and commercial/legal requirements
before production. Never mix sandbox and production data or credentials.
