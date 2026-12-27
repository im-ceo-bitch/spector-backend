# Spector Trip Lifecycle Engine 0.12.0

A tenant-private Rust trip lifecycle. This block does NOT implement automated
dispatch, pricing, passenger accounts, payments, live customer integration or
nationwide simulation. The trusted operator API supplies explicit commands.
The database adapter verifies eligibility and reserves supply atomically.
The domain state transition is pure, taking an explicit timestamp and trusted
assignment evidence, so the later seeded Sandbox can run it without real-time
sleep, GPS network services or Cloudflare.

## States and transition rules

- Requested → Assigned (requires an enabled, available, unexpired fleet
  session at its expected revision, current published accurate GPS, exact
  pickup radius 1..10,000 m, matching class, capacity and accessibility).
  Uses the existing Block 11 candidate quality and geodesic-distance policy.
- Assigned → Accepted → Arrived → InProgress → Completed.
- Release from Assigned/Accepted/Arrived returns to Requested, removes the
  active claim and preserves the previous assignment in journal history.
  Reasons: driver_declined, driver_unavailable, operator_reassign, session_expired.
- Cancel from Requested/Assigned/Accepted/Arrived. Abort only from InProgress.
  Both require a typed terminal reason: rider_cancelled, driver_unavailable,
  no_supply, operator_cancelled, safety_concern, service_interrupted.
- Terminal states are immutable. Pre-pickup accept/arrive/start additionally
  require the original shift to be live and its provider/driver/vehicle still
  enabled. A paused shift may finish an already assigned trip. Closure or
  expiry requires release/cancel; an in-progress trip can still complete or
  abort to reconcile an outage. Reported arrival/start/completion is operator
  attestation, not proof from a GPS geofence or a payment authorization.

An active trip reserves driver, vehicle and shift using tenant-qualified
partial unique indexes at the database level. The fleet/driver/vehicle
identity is also enforced through a composite foreign key to the
specific session. Subsequent shift closure/new shift cannot bypass the
reservation. Fleet candidate reads exclude both actively claimed drivers and
vehicles. Candidates are not promises; concurrent claim attempts may conflict.
No automatic expiry of active trip claims or auto-assignment is performed:
the operator (later dispatch/reconciliation) decides release/cancel/abort.
The historical journal retains the released supply identity.

## REST v1 (authenticated; tenant inferred from token)

| Verb | Endpoint | Body/query |
|---|---|---|
| POST | /v1/trips | NewTrip JSON |
| GET | /v1/trips | state?, after_id?, limit? |
| GET | /v1/trips/{id} | — |
| POST | /v1/trips/{id}/commands | Command JSON |
| GET | /v1/trips/{id}/journal | after_revision?, limit? |

Create example with synthetic locations (generate fresh IDs for each trip):
```json
{"id":"c80cafcc-55cc-4630-914c-16008b50bf20","external_ref":"riyadh-sandbox-1","pickup":{"lon":46.67,"lat":24.7},"dropoff":{"lon":46.68,"lat":24.71},"service_class":"comfort","passenger_count":2,"wheelchair_accessible":false}
```
Create returns `{"trip":{...},"created":true}` HTTP 201; exact same ID
and request returns current snapshot with created=false HTTP 200. Same
ID/different request or duplicate external_ref under different ID → 409.
Reference must be an opaque tenant-unique operator reference, not PII.
Coordinates are in the same conservative Saudi operational envelope, not a
national boundary or proof that pickup/dropoff are legal or reachable.

Command example (use a valid session from Block 11, revision from candidates;
fresh UUID command, retry the same body on unknown outcome):
```json
{"command_id":"da2e2993-ad33-4e19-8332-18c9edca93a2","expected_revision":1,"transition":{"action":"assign","session_id":"a1509bf0-131e-4990-a648-970c95dfcd00","expected_session_revision":1,"max_pickup_distance_m":2000}}
```
The next command uses the new trip revision and a new command ID:
```json
{"command_id":"793194b7-a292-4363-887b-6c548a4c630c","expected_revision":2,"transition":{"action":"accept"}}
```
Other action names: arrive, start, complete, release, cancel, abort; final
three take a reason. Successful commands return
`{"trip":{...},"replayed":false}`. A duplicate command ID **per trip** with
exactly identical typed input returns its original journal snapshot
(replayed=true), not necessarily the latest trip; a changed body returns
409. For current state GET the trip. Failed commands leave no journal
revision or reservation.

Journal includes creation (revision 1, command null), ordered succeeding
revisions, timestamp, action and resulting snapshot. The current state,
claim update and journal are committed in a single transaction. Keyset
pagination returns items, has_more, next_after_id/next_after_revision.
Limit defaults to 50, max 100. Cursor listings are live reads, not frozen
exports. All responses are private,no-store. No unauthenticated, driver- or
rider-scoped endpoints; never embed the operator token in an app.

Errors: 400 malformed, 401 authentication, 403 unauthorized write,
404 not found (including cross-tenant), 409 conflict/expected revision,
422 illegal transition or ineligible supply, 503 timeout/storage failure.
Retry an ambiguous write with the same command ID and request, not a new one.
No request-supplied time, tenant, raw event or execution mode is accepted.

## Sandbox and Production

`SPECTOR_RUNTIME_MODE=sandbox` (default) or `production` is a deployment
property. An immutable singleton database marker is established before
server/maintenance execution. A mismatch refuses startup; first marking an
unmarked populated DB production also fails. Always use separate databases,
credentials, backup/storage roots and deployment instances. A DBA with write
access can still change metadata, so this is an accident-prevention guard,
not virtualization or a security boundary against database administrators.
Do not re-label a filled sandbox database. No live production deployment
or legal/security readiness is asserted by a mode flag. REST and gRPC
info advertise the environment. Database owner must enforce privileges.
A later Simulation Engine should use the same pure Rust state transitions
with a seeded logical clock and separate adapters; no user-controlled
virtual time endpoint is present now.

Trip journals retain operational coordinates and supply identities.
Treat them as sensitive even for operator-private reads; define retention,
export/redaction, audit and access policies before ingesting actual rides.
This block does not introduce a destructive fleet/trip retention endpoint.
