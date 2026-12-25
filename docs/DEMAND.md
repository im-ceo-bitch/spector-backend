# Block 15 — Spector Demand Intelligence Engine (Saudi Arabia)

Native Rust, PostgreSQL; no Google API, paid data service, external ML model or
new external dependency. Block 15 consumes actual trip and fleet records from
Blocks 08/11/12, reusing availability and GeoRust WGS84 validation.
It does not mutate dispatch assignments, tariffs, routes or fleet state.

## Operator scenario

A Saudi operator can see where its integrated order intake is concentrated,
how many vehicles are actually available, and whether a shortage is likely in
the next 30-minute slot. Use operator-curated zones in Riyadh, Jeddah, Makkah,
Madinah, Dammam and other Saudi operating regions. No official geofence, taxi
demand distribution, airport access permit, Ramadan/Hajj coefficient or
historical order flow is bundled. Saudi civil time is UTC+03:00; comparable
slots are the same local weekday and time over the previous four weeks.
Special-event/flight factors need validated operator data; airport access
rules remain for Block 16.

## Data and coverage

- A request is counted once from immutable trip creation time and pickup
  coordinate, regardless of cancellation, assignment, replay or completion.
  This measures ingested trip requests, not latent demand, street-hail
  demand, abandoned searches or unintegrated orders.
- Current slot counts are partial and previous-slot counts are observable
  lower bounds unless coverage is attested. Missing historical slots are
  null, never invented zeros. A covered slot with zero orders is a valid zero.
- The tenant's trusted integration must attest that all accepted requests
  for the slot were captured, across service classes and its operating area.
  The server cannot independently verify that business assertion. Do not
  attest incomplete import, outages or late ingest. Correct erroneous
  attestations through a controlled DB audit/correction process, not this API.
- Coverage is immutable per tenant and slot, replayable with the same reference,
  rejected on contradictory reference. Completed 30-minute slots, epoch-aligned
  and within 35 days only. Database mode is independently checked; sandbox and
  production are isolated databases. Reference is an opaque audit ID, not PII.

## Private HTTP REST v1

Bearer token read_write scope for attestations; read_only or read_write
for analysis. Both endpoints return Cache-Control: private, no-store.
The server derives time, tenant and runtime mode; callers cannot supply counts,
supply status, time or mode.

**POST /v1/demand/coverage**

    {"slot_start_ms":1797800400000,"evidence_ref":"intake-complete:batch-123"}

Timestamp illustrative; use an actual completed aligned slot in the allowed
window. 201 create, 200 identical retry, 409 conflict.

**POST /v1/demand/analysis** (read-only preview; 200)

    {
      "market": "riyadh-demo",
      "service_class": "comfort",
      "zones": [
        {"id":"west","west":46.65,"south":24.69,"east":46.67,"north":24.71},
        {"id":"east","west":46.67,"south":24.69,"east":46.69,"north":24.71}
      ],
      "trips_per_vehicle": 1,
      "reserve_vehicles_per_zone": 1
    }

Rectangles are synthetic examples, not official Riyadh taxi zones.
Inputs: max 16 disjoint half-open rectangles in the existing Saudi operational
envelope (not a national boundary), each at least 0.001 degrees wide/high,
radius <= 5 km. Market is an operator label, not a geographic filter.
Service class must match exactly. Response includes mode, schema version,
as-of UTC timestamps, Saudi local forecast start, four historical sample
counts/nulls and sample count, current and previous observed counts, expected
requests in milli-trips, observed historical min/max, available vehicles,
censored flag, planning target, deficit/surplus and projected remaining
deficit. Zone bounds plus these metrics support a heatmap in a separate UI.

## Model and decisions

The next complete 30-minute window uses a transparent weekly seasonal
baseline. Latest comparable slot weight 4, then 3, 2, 1; only attested slots
are included and at least 3 of 4 are required. Mean is rounded to 0.001 trips;
target = ceil(unrounded weighted mean / configured trips per vehicle) + reserve.
Historical min/max and coverage describe the data; not calibrated prediction
intervals. Current partial counts are displayed but not extrapolated. This
conservative baseline is not a trained ML predictor. It can miss sudden events,
seasons and changing demand; compare to actual outcomes in Block 19 before
commercial claims.

One repeatable-read, read-only MVCC transaction provides the DB snapshot
and reference clock. Reuses Block 11 eligibility: enabled provider/driver/vehicle,
available unexpired session, exact service class, GPS freshness/accuracy,
unclaimed vehicle and driver. Census uses the same candidate predicate and
distance as fleet search but does not truncate to the normal public page limit.
Up to 4096 candidate rows per search; overflow yields unknown supply and no
actionable balance. Counts do not assure accessibility or capacity for a specific
rider. Availability is a snapshot, not a reservation or future supply prediction.
GPS data missing from integrated fleets cannot be inferred.

Planning is advisory only: configured trips per vehicle 1..4, reserve 0..20.
Only zones with forecast AND uncensored supply can donate or receive.
Deterministic nearest-centroid transfers up to 10 km geodesic, with 50 vehicles
maximum across the plan, preserving donor reserve and never double allocating.
Not road distance/time, not optimal relocation, never an instruction to drivers.
Use existing Route Matrix/ETA and airport/routing restrictions before authorizing
movement. No automated surge pricing.

## Operational limits and integration

Indexed tenant/class/time/id bounds each of up to six slot reads to 20,000
requests plus one sentinel. Overflow returns explicit invalid-request error,
not an arbitrary sample. Shared concurrency, request-body and timeout
limits apply. A larger fleet/history needs benchmarked precomputed summaries,
not raised limits by default. No claim of million concurrent users or validated
actual Saudi forecasting accuracy.

Native migration 0008 extends existing PostgreSQL in the hybrid MacBook/
Cloudflare approach. Keep analytics native and the free edge for suitable
ingress/console functions; never expose the DB publicly. Separate synthetic
and production databases, credentials and operator-verified input. Retention/
export policy and production integration still require operator agreement.
