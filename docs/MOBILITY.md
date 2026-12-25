# Block 16 — Spector Airport & Regional Mobility Engine

Native Rust, existing SQLx/PostgreSQL, Fleet, Trip, Dispatch, ETA and GeoRust
geodesic implementation. No new external dependency or paid service. The
operator integration remains separate from the public customer-facing app.

## Saudi operating model

Public airport pages demonstrate why a single hardcoded airport pickup is
inadequate. Riyadh's King Khalid airport publishes different terminal pickup
locations for airport taxis and app-based rides; Jeddah's King Abdulaziz
airport identifies taxi service at Terminal 1, North and Hajj/Umrah terminals;
Madinah airport publishes taxi and limousine information. Sources:
- https://www.kkia.sa/en/parking-and-transport/take-a-taxi/airport-taxi
- https://www.kkia.sa/en/parking-and-transport/take-a-taxi
- https://www.kaia.sa/Parking-and-Transport/On-demand-Transportation/Taxi
- https://www.madinahairport.com/en-EN/passenger-guide/to-from-the-airport/page/taxi

These public descriptions are **not** geofence coordinates, concession rights,
driver permissions, licensing approval, a live feed, or authorization for
Spector. Configure the actual pickup and staging areas, fleet allowlists,
validity and limits only from the authorized airport/operator. Airport IATA and
terminal are operator labels. No fabricated operational coordinates, actual
airport rules, tariffs, airport passenger traffic, or event multiplier is shipped.
The same configuration can represent RUH, JED, MED, DMM and other
operator-approved Saudi airports. Model directed corridors for Jeddah–Makkah,
Makkah–Madinah, Jeddah–Madinah and airport-city transfers, subject to actual
map coverage, access permissions and route validation. Reverse directions need
separate policies. Hajj/Umrah restrictions are data supplied by the operator;
the engine cannot infer them from flight schedules or a road graph.

## Authenticated REST v1

All routes use tenant bearer auth, private/no-store; read-only credentials
can inspect or preview but not mutate. Policy JSON uses an immutable UUID,
code/version, graph SHA-256, source, approval_ref, validity UTC milliseconds
and tagged service. Source synthetic is restricted to sandbox; operator_approved
is restricted to production. Approval_ref is a trusted operator assertion,
not independently authenticated authorization; do not populate real production
policy until the operator validates it. Database mode independently binds server.

| Path | Method | Description |
|---|---|---|
| /v1/mobility/policies | POST | Publish immutable version; same exact retry returns original policy record |
| /v1/mobility/policies?after_id=...&limit=50 | GET | Bounded tenant list, max 100 |
| /v1/mobility/policies/{id} | GET | Policy details |
| /v1/mobility/policies/{id}/retire | POST | Irreversible retirement; releases waiting tickets |
| /v1/mobility/airports/{id}/queue | GET | Bounded FIFO snapshot of nonexpired admitted tickets |
| /v1/mobility/airports/{id}/tickets | POST | Admit a currently available vehicle in the staging circle |
| /v1/mobility/airports/{id}/tickets/{ticket}/withdraw | POST | Idempotent release of a waiting ticket |
| /v1/mobility/airports/{id}/claims | POST | Validate FIFO head, route both legs and atomically claim the trip |
| /v1/mobility/airports/{id}/claims/{claim} | GET | Immutable successful decision audit |
| /v1/mobility/regions/{id}/preview | POST | Directed corridor route ETA preview, no reservation or fare |

New publication/ticket/claim returns 201, identical retries 200. Read/write
scope errors 403, missing tenant resource 404, conflicting state/revision/
queue full/supply changed 409, no route 422, malformed request 400,
work budget/storage unavailable 503.

Example **synthetic** airport policy shape (coordinates match the small test
graph, not actual RUH terminals; substitute actual fixture graph SHA, UUIDs
and current valid timestamps before publishing):

    {
      "id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
      "code": "ruh-synthetic",
      "version": 1,
      "graph_sha256": "<active graph sha256>",
      "source": "synthetic",
      "approval_ref": "fixture-only",
      "valid_from_ms": 1797800000000,
      "valid_until_ms": 1797803600000,
      "service": {
        "kind": "airport_queue",
        "airport_iata": "RUH",
        "terminal": "Synthetic terminal",
        "pickup": {"center":{"lon":46.6705,"lat":24.7},"radius_m":30},
        "staging": {"center":{"lon":46.6703,"lat":24.7},"radius_m":40},
        "fleet_ids": ["bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"],
        "service_class": "comfort",
        "capacity": 100,
        "ticket_ttl_seconds": 900,
        "max_pickup_radius_m": 1000,
        "max_pickup_seconds": 300,
        "avoid_tolls": false
      }
    }

A join requires ticket_id, session_id, expected_session_revision. The
server determines membership, admission time, exact position and ordering.
A claim requires claim_id, expected_ticket_id, trip_id, expected_trip_revision.
The caller cannot send vehicle GPS, queue position, client clock, road route,
tariff, or an ETA. The requested trip already exists in Block 12. No
flight/passenger identifiers or passport data are required.

## Airport queue transaction contract

- Policy versions for a code are increasing and nonoverlapping in effective
  time. Retirement is permanent, archive records remain. Policies each
  define service class, staging/pickup circle, allowed fleet providers and
  short validity. Different policy codes are operator-managed queues.
- Admission checks live exclusive fleet session, enabled registry, published
  fresh accurate GPS, staging circle with GPS uncertainty margin, allowed
  provider and service class, and no active trip. Capacity is 1..500, lifetime
  60..3600 seconds (truncated at policy expiration). Durable DB sequence and
  policy row lock serialize FIFO admission; same request replays.
- Partial unique indexes prevent more than one waiting ticket per session,
  driver or vehicle across **all** queues in a tenant. Expired tickets no
  longer reserve supply and are lazily reclaimed on new admission. Policy
  retirement withdraws waiting tickets; completed decisions stay durable.
- Ordinary Fleet/Dispatch/Trip assignment and Demand live supply census
  exclude vehicles reserved by a current active queue ticket. Both standard
  assignment and queue admission lock the same fleet session, so concurrent
  writes cannot bypass airport reservation. Queue claim has only a narrow,
  internal ticket-specific bypass; not exposed via standard trip API.
- FIFO head is selected among unexpired tickets. A caller cannot jump the queue.
  A stale, paused, inaccessible, nonmatching or out-of-zone head is not silently
  skipped; operator can withdraw it or wait for its expiry. Queue snapshot
  means admitted tickets, not verified real-time availability or predicted wait.
- Claim uses the same Block 13 route-pair planner with exactly one FIFO
  candidate, active graph hash, actual GPS fix and policy pickup limits.
  Both vehicle-to-pickup and passenger routes must be feasible. The selected road
  origin snap must stay inside staging and both pickup road snaps inside the
  pickup circle; a snapped route outside these zones is rejected, not rerouted
  by inventing a connector. Shared
  concurrency, ETA CPU and request deadlines apply. Plan proof is valid for at
  most 10 seconds, commit compares latest qualifying fix and session revision.
- A single transaction locks policy then trip then fleet; revalidates head,
  mode, expiration, membership, live session, GPS, trip fit and unclaimed
  vehicle; writes trip assignment, trip journal and claimed ticket plus immutable
  decision. Concurrency/replay cannot claim twice. A failed route or changed
  supply leaves the ticket and trip unchanged. If operator cancels a claimed
  trip, use normal trip lifecycle and explicitly rejoin with a new ticket.
- This is an opt-in airport workflow. It does not globally detect airports
  or prevent an unqueued vehicle from being assigned to an arbitrary coordinate;
  an authorized integration must route airport jobs through this workflow.
  No automatic access to a restricted lane or terminal curb is asserted.

## Directed regional planning

Publish a policy with service kind regional_corridor, origin_label,
destination_label, origin and destination circles (each radius 10 m..50 km),
service_classes array, max_distance_m (1 km..2000 km),
max_driving_seconds (60..86400), avoid_tolls. Origin/destination circles must
not overlap; service class / direction must match the requested trip.
POST preview with trip_id and expected_trip_revision. Server reads the actual
trip and policy, uses existing graph-bound ETA and current traffic generation,
checks both selected road snaps remain in endpoint zones, road distance, duration
and toll constraints, then returns ETA with
geometry and coverage. It does **not** claim a vehicle, set fare, predict
future traffic, create a return booking or guarantee driver eligibility or
intercity transfer regulation compliance. Existing Pricing is used separately
for a supported tariff; do not infer a fare from the regional policy.

Existing regional ETA search budget is intentionally unchanged (100k expanded,
800k examined, 2000 segments). Large national routes may exceed that bound
and fail explicitly. Real regional data, route restrictions, per-corridor
benchmarking and appropriate broader-graph routing are prerequisites for
operating actual long-distance corridors. Synthetic fixture verifies API
and decision logic on a small connected graph, not a real Saudi route.
No live flight API or terminal indoor navigation; prebooking/flight feeds
and airport operating approvals are operator integration work.

## Deployment

Migration 0009 adds policy, queue and claim tables and indexes. Migration 0009
must be applied before new server readiness because prior supply endpoints now
also consult the queue. Native engine and PostgreSQL remain on the hybrid
MacBook/native strategy; Cloudflare may host appropriate free ingress/console
but no new paid service is used. Cloudflare/production/MacBook deployment is
not performed by this archive.
