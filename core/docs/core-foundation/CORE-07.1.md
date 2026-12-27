# CORE-07.1 — Geospatial market balance

## Purpose and boundary
A bounded, read-only regional pilot engine for Saudi taxi demand and effective
idle supply. It answers: "Which currently available compatible cars can reach
observed waiting riders in 5/10/15/30 driving minutes, and how many of these
requests could be served concurrently?" This is a **market snapshot/model**, not
a fare, relocation order, dispatch reservation, predicted future fleet, official
Saudi tariff, or proof of market performance. CORE-06 half-hour coverage-aware
forecasts are unchanged and remain separate. No automatic demand adjustment.

### Canonical data and Rust components
- PostgreSQL/SQLx repeatable-read read-only transaction, DB time, tenant and
  persisted runtime mode guard, latest valid CORE-06 positioning policy. The
  policy controls disjoint zones and approved staging probes, graph digest,
  service class, sandbox/approved source and protected areas.
- Existing fleet census, channel and airport guards, authoritative trip
  lifecycle and journal, current GPS (at most 30 seconds, <=25m accuracy),
  available lease, enabled registry, same service class, seats and wheelchair
  support. Existing dispatch queue's prior-driver-offer exclusion. No duplicate
  vehicle, driver or session across the policy pool.
- Current unresolved requested trips and recent arrivals (all canonical online
  creates, including subsequently cancelled orders). Open demand means request
  deadline not passed and fewer than three assignment attempts; not an assertion
  of immediate queue readiness or rider presence. Outstanding protected demand
  remains visible but is outside the ordinary allocation.
- Existing Spector ETA directed road/route-pair engine, graph SHA-256, immutable
  tenant traffic generation with provenance and current/static basis. Route
  pairs check that a connected passenger leg exists following pickup; origin and
  pickup snaps must be at most 30m away. Probes are operator-approved staging
  points, **not** arbitrary centroids or a claim of legal curbside access.
  Existing graph/taxi restrictions and avoid-tolls policy apply. No conversion
  from geodesic distance to ETA.
- Existing dispatch Hungarian solver (Rust pathfinding): maximize matched
  requests then minimize total driving seconds, one car/driver per request.
  Solve each 5/10/15/30 minute horizon independently on the same confirmed
  edges. Different horizons are alternatives, not successive allocations and
  not cumulative completed trips. Per-zone match counts may change because
  the global objective can reallocate at a longer horizon.
- Read-only aggregate response, no raw rider/driver identifiers, no exact
  personal pickup coordinates, no fare computation, no driver notifications.
  Existing API authentication and private/no-store header. No new crates,
  dependencies, database migrations, credentials or Cloudflare resources.

## Contract for Mobility Lab, Maps and future Pricing
Feature discovery: /v1/info capabilities includes market_balance_rest_v1
when demand, ETA and traffic services are configured.

```http
POST /v1/demand/v3/market-balance
Authorization: Bearer <tenant operator token>
Content-Type: application/json
Cache-Control: no-store

{"policy_id":"ruh-market-pilot","version":1}
```

A read-only or read-write tenant operator can call this endpoint; clients
cannot supply arbitrary vehicle counts, pricing, coordinates or traffic. Use
existing POST /v1/demand/v2/policies to publish an approved policy. Unauthorized,
unknown/outdated policy, invalid JSON and DB failure use existing API errors.
Runtime mode is bound to DB, not client supplied.

Response schema_version=1:
| Field | Semantics |
|---|---|
| runtime_mode, market, policy, service_class, graph_sha256 | Pinned evidence scope |
| as_of_ms, rechecked_at_ms, valid_until_ms | Snapshot/validation/expiry in UTC milliseconds; TTL <=5s |
| status | ready, partial_route_evidence, pool_censored, route_budget, graph_unavailable, graph_changed, evidence_changed, expired |
| route_evaluation | Existing unified graph/traffic contract; null if no route evidence |
| demand_scope, supply_scope, horizon_semantics, matching_semantics | Explicit assumptions; do not silently reinterpret |
| diagnostics | Bounded work counts, unresolved cells, static/mixed/fleet-probe/zero-road basis counts for confirmed route cells |
| zones[].zone_id, protected, has_approved_probe | Geofenced market identity |
| observed_eligible_idle_in_zone, idle_census_censored | Current observation only; null when censored. Protected local vehicles are excluded from ordinary matching |
| unresolved_online_requests, open_online_requests | Separate counts; null when census is censored |
| observed_online_arrivals_last_5m / 15m / 30m | Observed accepted canonical creates over trailing windows; can include cancellation and later completion. Not all underlying consumer intent |
| zones[].horizons | null for protected zones or invalid computation, else four independent records |
| confirmed_reachable_to_probe | Nonadditive count in approved probe catchment, null with no probe; lower bound if uncertain_probe_cells >0 |
| confirmed_reachable_to_open_pickups | Nonadditive unique vehicles with a confirmed eligible route to >=1 open pickup in zone |
| exclusive_confirmed_matches | Count allocated by solver within this horizon, sum across zones valid |
| open_requests_without_confirmed_match | Pending residual after the confirmed-edge model; upper bound on unserved under this model, not measured reality |
| modeled_unmatched_exact | Exact only within bounded model and complete confirmed/ineligible edge evidence; null if any pending edge remains uncertain |
| uncertain_pickup_cells / uncertain_probe_cells | No valid route/snap result; unresolved not fabricated as impossible or zero seconds |
| market_horizons | Union of ordinary zones: unique reachable vehicle count, exclusive matches, upper residual, optional modeled exact residual. Never sum per-zone nonadditive reachability |
| advisory_only, automatic_price_adjustment | true, false |

If a route pair/point cannot be validated, mark that cell unknown; a route
budget or census limit suppresses the whole allocation, never ranks a
convenient subset. A graph or snapshot change, staleness, missing app service
or absent confidence does not fabricate a viable result. Full supply/pending
identity, eligibility, fixes, lease, counts, arrivals and policy are rechecked
after computation, and traffic generation is rechecked. Validity is bounded by
fix, lease, policy, request deadline and traffic generation expiry/activation;
no guaranteed reservation even during validity. When no traffic generation is
available, static baseline is labeled, not real-time congestion knowledge.

## Scaling and restrictions
This first stage is a bounded micro-market pilot:
- CORE-06 policy max 16 nonoverlapping Saudi-envelope rectangles, each within
  5km of center; deliberately include neighboring supply catchment in policy.
  Supply **outside the declared union is not counted**, so do not compare
  unrelated overlapping policies as additive totals.
- Max 32 open general-market pending requests, 128 eligible vehicles, 512
  planned route cells including probes (ineligible cells are conservatively
  budgeted too). Per-tenant-class pending and trailing-arrival census cap
  20,000 rows; existing fleet census cap 4,096. No silent sampling.
- Existing admission/ETA semaphores, wall-clock deadline and route-search
  limits; blocking workers retain permits until work actually completes.
  Current ETA adapter shares the logical generation, but clones and prepares
  it per route/route pair. Maps branch should expose reusable directed
  graph/traffic-bound batched route evidence with distinct no-snap, disconnected
  and exhausted-budget results before high-density production. No false
  million-live-user throughput claim. Micro-market parallelism/partitioning and
  cross-partition ownership remain future work; do not sum overlapping pools.
- No predicted busy-car release, uninstrumented street hail demand, inferred
  consumer willingness to pay, driver acceptance probability, cross-service
  class upgrades, queue-specific provider restrictions beyond the canonical
  general eligibility/previous offer checks, or live pickup curb/access
  validation beyond current Maps support. No extrapolation of 30-minute
  forecasts to 5-minute windows. The Lab should independently simulate these
  uncertainties and later measure calibrated error on actual operator traces.

## Pricing handoff
CORE-07.2 must consume only fresh versioned scoped evidence and explicitly
handle unknown/censored supply, incomplete online/offline demand, historical
forecast quality, static traffic fallback, protected zones, and the
nonadditivity of potential supply. The immutable quote/fare pathway from
CORE-07 remains unchanged. Price response and driver pay/incentives must be
separate, bounded, calibrated and evaluated with counterfactual control;
no assumption that price doubles because supply is half. No controller or
production tariff activation in this release.

## Installation
Two mutually exclusive overlays are provided:
- Cumulative CORE-01 through CORE-07.1 on original or exact previous Core
  checkout. Use trusted core071-overlay-guard.py before uploading.
- CORE-07.1 delta ONLY when CORE-07 already applied, including a previously
  reconciled Maps/Lab checkout. Use trusted core071-delta-guard.py.

The new CORE-07.1 source changes do not intersect the latest downloaded
MAPS-01–06 or LAB-01–06 overlays. The *inherited* cumulative CORE-07 archive
does intersect four paths (mobile intelligence, native server main, mobile
smoke and simulation model). Do not overwrite a reconciled/latest Maps/Lab
checkout with the cumulative core ZIP. Use the delta if CORE-07 is present;
otherwise the three-way merge is required. Existing GitHub extractor accepts
repository-root overlay files and does not run either guard automatically.
No GitHub, Cloudflare or MacBook deployment was executed here.
