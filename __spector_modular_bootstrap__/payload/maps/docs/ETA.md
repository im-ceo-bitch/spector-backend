# Block 10 — Spector ETA Engine 0.10.0

## Purpose

The native Rust route and ride ETA engine combines the verified Saudi taxi
road graph with the newest complete authorized fleet-probe traffic
generation. It is a current-conditions **road traversal estimate**, not a
calibrated predictor of future congestion or a commitment from a driver.

## Implementation

- Same graph object and same existing pathfinding A* as Block 04. A
  graph-pinned, sparse map of capped effective speeds changes the search
  cost itself, including partial first and last segments. The heuristic
  uses the static maximum speed, so it remains admissible. Faster-than-
  baseline probes do not raise the cost speed. No new pathfinding library.
- Baseline route CLI and matrix remain static; the ETA engine computes
  both the baseline duration **on the selected path** and the actual
  estimated duration with the traffic overlay. This difference is not a
  comparison against the independently selected static fastest route.
- One complete PostgreSQL MVCC read of the tenant's active graph
  generation: metadata once, up to 33,333 observation rows (the previous
  block's 100,000 input cap and minimum three vehicles per segment).
  The next extra row triggers a failure rather than incomplete input.
  Validate schema, graph hash, count, edge identifiers, time boundaries
  and observation support. No public full-generation HTTP endpoint.
- Snapshot is fresh only when `as_of_ms <= evaluated_at_ms < expires_at_ms`.
  Missing, expired or future snapshot produces explicit static fallback.
  A malformed generation is an internal error, DB failure is unavailable;
  neither is disguised as healthy traffic. All computation is pinned to
  the evaluation instant and never changes the generation halfway through.
- Point-to-point road ETA: conservative 50 m snap radius, keep only
  candidates within 3 m of the nearest eligible road offset. Restrict
  immediate U-turns, mapped forbidden turns and optional toll avoidance
  using the existing routing policy. No off-road leg or snap penalty in
  driving duration. A road snap is not certified stopping permission.
- Ride planning: read latest accepted location for the tenant + vehicle.
  Require Published, validated fix no more than 30 seconds old, not
  future-dated or received after evaluation, reported accuracy <=25 m.
  This does not establish vehicle identity, online/available status or
  a verified current lane. The driver origin is not supplied by the caller.
  Compute driver→pickup, then pickup→destination, pinning the exact same
  pickup road snap and preserving mapped incoming-turn restrictions at
  graph nodes. Partial-edge continuation retains direction. Legs are not
  a jointly optimized waypoint search; an unreachable pinned continuation
  returns no route instead of jumping to another carriageway.
- Optional caller-supplied pickup wait 0–600 seconds, default 0. Estimate
  arrival at pickup, departure after that assumption and arrival at
  destination. Both legs use the same current frozen speeds, including
  a later departure; no invented future-speed prediction, queue time,
  dwell, driver acceptance delay or calibrated uncertainty interval.
- Distances are in metres, speeds km/h, times UTC Unix ms, duration rounded
  up to whole seconds (full-route road time also provided as f64). The
  total ride duration is the rounded driving legs plus explicit wait.
  The coverage ratio is observed road-distance fraction, not probability
  or an accuracy/confidence score. Basis: no_road_travel, static_baseline,
  mixed, fleet_probes. No travel is separate from no route.
- Search work per leg is limited to 100k expanded states, 800k examined
  transitions and 2k output segments. Concurrent ETA jobs are limited to
  four or the smaller configured shared limit. Slow blocking requests
  retain permits if HTTP times out. This is a bounded regional pilot.

## Application API

Apply all existing migrations and set the same environment used by the
traffic service:

```sh
export SPECTOR_TRAFFIC_GRAPH_PATH=data/graphs/saudi-v1.json
target/debug/spector-backend
```

Use an authorized operator process to publish traffic snapshots via
`spector-backend --build-traffic TENANT_UUID GRAPH_PATH`, refreshing on a
trusted 30–60 second schedule. ETA and traffic endpoints require bearer
authentication. Routine read-only credentials may compute estimates
even though requests use POST; no state changes occur.

Discover the graph SHA-256 from `GET /v1/traffic/manifest`, then:

```sh
curl -fsS -X POST http://127.0.0.1:8080/v1/eta/route \
  -H "Authorization: Bearer $SPECTOR_TOKEN" -H 'Content-Type: application/json' \
  -d "{\"graph_sha256\":\"$GRAPH_SHA\",\"origin\":{\"lon\":46.6702,\"lat\":24.7},\"destination\":{\"lon\":46.6708,\"lat\":24.7}}"
curl -fsS -X POST http://127.0.0.1:8080/v1/eta/ride \
  -H "Authorization: Bearer $SPECTOR_TOKEN" -H 'Content-Type: application/json' \
  -d "{\"graph_sha256\":\"$GRAPH_SHA\",\"vehicle_id\":\"$VEHICLE_UUID\",\"pickup\":{\"lon\":46.6705,\"lat\":24.7},\"destination\":{\"lon\":46.6718,\"lat\":24.7},\"pickup_wait_seconds\":30}"
```

Coordinates are invented fixture examples; use a live tenant vehicle only
with a controlled, authorized pilot. Graph identity is required, graph IDs
are release-specific. Result contains the ETA context and leg geometry,
road baseline, actual effective speed/time per segment, road duration,
coverage and projected times. Ride returns driver fix metadata but never
accesses another tenant's location. Road travel time excludes off-road
connectors; a passenger pickup coordinate may differ from the road snap.
No API keys, coordinates or vehicle IDs in HTTP tracing.

## Limits and next use

No real Saudi regional fleet dataset was provided. No proof of improved
Uber-like accuracy, commercial readiness or million-user capacity.
Historical speed modelling, time-of-day predictions, calibrated error
bounds, route recalculation during actual trip progression, dispatch,
vehicle availability, scheduled/airport constraints and pricing require
later engines and properly authorized ground-truth data. This implementation
lets Hybrid Fleet and Dispatch consume graph-pinned current road costs
without external Google routing. The original Route Matrix continues to
return static times; a dynamic fleet-scale matrix/cache must be validated
before high-throughput dispatch production.
