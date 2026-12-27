# CORE-06 — Demand Intelligence & Fleet Positioning 2.0

## Boundaries
Rust-only Core, no new dependency or map/routing implementation. Uses the existing 30-minute demand engine (Saudi UTC+03:00), GeoRust coordinates, SQLx/PostgreSQL MVCC, the native Maps ETA router over its prepared graph, and CORE-04's existing pathfinding/Hungarian assignment primitive. No live deployment, external provider connection, iOS UI or changes to Cloudflare; PostgreSQL remains the existing local/provider database. CORE-05 and all v1 API contracts remain intact. v1 centroid transfer suggestions are legacy approximate planning only; use v2 for constrained road-cost advice.

## Operator contracts
All endpoints private, tenant-authenticated and no-store. Read-write credentials required for both immutable writes. Read-only credentials may query their own tenant. The edge passenger listener cannot access these endpoints.
- POST `/v1/demand/v2/policies`: immutable versioned policy. Reference is nested `{"policy_id":"ruh-example","version":1}`. New versions must increase by one; replay exact content returns original receipt, conflicts rejected. Latest version only; valid period, graph SHA, mode and operator approval enforced. Synthetic only in sandbox; operator-approved only in production (attestation by the credential, not external regulator verification). To stop recommendations immediately publish a successor without staging points or with restrictive areas. Old reference cannot plan.
- POST `/v1/demand/v2/offline-observations`: aggregate record for a completed aligned slot; exact tenant/market/class/zone geometry. Source and mode inherited from policy. `coverage:"complete_requests"` means operator attests complete observed disjoint offline **requests including unserved** (exclude any trip already recorded in Spector intake). `coverage:"served_only"` is an observation of fulfilled rides, NOT demand and never used as complete forecasts. Missing data never zero. No external claim event is treated as a count of total demand. 35-day backfill limit for writes; old timely recorded data retained; no passenger identity or raw location in this table.
- POST `/v1/demand/v2/snapshot` with the policy reference: versioned snapshot for operator/Hub. Separate online (recorded Spector trip intake), offline complete and planning-scope forecasts, confidence diagnostics, heatmap of operator-defined non-overlapping pickup rectangles, previous and current observed intake, current pending requests, observable fresh qualified free supply, and privacy-reduced directed destination flows (cells under five suppressed; no individual coordinates/IDs). Destinations outside selected market are null. Current slot is partial; previous slot is complete only with coverage attestation. Online + offline scope only when the aligned offline and online slots both attest completeness and disjointness. No data from another tenant.
- POST `/v1/demand/v2/positioning`: snapshot plus bounded recommendation list, aggregate zone-to-zone transfers, no-relocation comparison and diagnostics. Opaque session references only in private operator recommendation list; Hub consumes snapshot + aggregate transfers. No actual assignment, write, route command, dispatch, fare or financial changes. `valid_until_ms` is short (at most 5 s), not a reservation. All actual claims remain subject to Core's authoritative transactional supply check.

Policy example (synthetic only; geometry and graph hash illustrative placeholders, use actual pinned fixture hash):
```json
{
  "schema_version": 2,
  "reference":{"policy_id":"ruh-demo","version":1},
  "graph_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "source":"synthetic",
  "approval_ref":"fixture-only",
  "valid_from_ms":1798220000000,
  "valid_until_ms":1798230000000,
  "analysis":{
    "market":"riyadh-demo","service_class":"comfort",
    "zones":[{"id":"west","west":46.669,"south":24.699,"east":46.6707,"north":24.701},
             {"id":"east","west":46.6707,"south":24.699,"east":46.6725,"north":24.701}],
    "trips_per_vehicle":1,"reserve_vehicles_per_zone":1
  },
  "demand_scope":"online_only",
  "staging":[{"zone_id":"east","coordinate":{"lon":46.6718,"lat":24.7},"approval_ref":"fixture-staging"}],
  "restricted_areas":[],
  "max_relocations":4,"max_deadhead_seconds":300,"max_deadhead_meters":1000,
  "economics":{
    "fuel_and_vehicle_halalas_per_km":100,"driver_time_halalas_per_minute":100,
    "assumed_incremental_trip_margin_halalas":2000,"max_move_cost_halalas":1000,
    "min_net_benefit_halalas":100
  }
}
```
Use current timestamps and actual local graph hash; this example is not executable as a real Saudi policy. Offline examples:
```json
{"policy":{"policy_id":"ruh-demo","version":1},"zone_id":"east","slot_start_ms":1798220400000,
 "coverage":"served_only","count":8,"evidence_ref":"fixture-served"}
```

## Forecast and quality
- Forecast next full 30-minute local slot. Weekly seasonality matches Saudi weekday and wall-clock time; output local weekday, Friday/Saturday weekend. No official municipal district polygons or current holiday/Hajj/Ramadan/event forecast claimed. External calendar explicitly unused until authorized verified data arrives.
- 8 adjacent comparable half-hours x 5 weeks (up to 40 historical slots per zone); 20,000 intake records per slot, 100,000 total. Bounded queries, no silent sample/truncate. Incomplete slots are None. At least 3 comparable weeks for point forecast.
- Baseline retained exactly: weekly recency-weighted mean (4,3,2,1), integer milli-requests. Candidate = robust weekly median, simple auditable Rust standard library statistics rather than importing ML for a label. Week -2 is model validation, trained on weeks -3..-5 only; at least 5 paired validation samples and >=10% MAE improvement required to choose median, otherwise use baseline. Week -1 held out, trained using weeks -2..-5. Median/baseline selection and empirical P90 absolute residual radius only use validation week. Independent test reports paired MAE/P90 and empirical band hits/samples. No point prediction if less than three live comparable observations.
- Relocation quality gate: at least 5 independent band samples; >=80% observed band coverage in that small test and selected MAE no worse than baseline. Otherwise no relocation advice (even if point forecast exists). Gate does not retroactively reselect model. Empirical bands are not calibrated probabilistic intervals or an SLA. This is a retrospective event-time split using complete final intake/attestations, **not** a replay of historical data availability times. Require true real-world walk-forward validation before pilot, larger cohorts, monitor drift.
- Protect pending unresolved requested trips: bounded current tenant/class pending census uses partial DB index. A donor with any pending order cannot relocate. Recipient demand target includes unresolved backlog as conservative incremental workload, separate from future requests and reserve. If pending census incomplete then no advice. Assigned and in-progress vehicles excluded by existing fleet authority, not promised as future supply.

## Relocation policy and objective
Only eligible observable free vehicles from existing complete census; never digital busy, reserved airport FIFO, claimed street/partner, stale telemetry, disabled driver/provider, expired lease or unknown external state. Conservative zone-level protection excludes any zone overlapping operator restricted areas (including touching boundary) or active airport pickup/staging circles. Airport protection works even with no waiting tickets and applies across service classes; off-map regulatory/stopping constraints must be operator supplied before real use. Approved target staging point must be inside zone; directed route snaps must remain in correct zones and within 30 m. No assertion that a snapped segment is legal parking or that route avoids a restricted area traversed en route.
- Donor spare = observable free supply beyond upper forecast target + reserve (no pending backlog). Recipient need = lower forecast target + reserve + unresolved backlog minus observed free supply. No uncertainty interval, insufficient test evidence, missing staging, unknown supply or protected zone => no recommendation.
- Deterministic bounded subset of actual vehicle fixes to approved staging destinations; geodesic proximity only prioritizes subset, never a substitute for real road travel. Up to 32 vehicles and 64 directed ETA cells. Same active pinned Maps graph and one evaluation time, static baseline avoiding tolls; no future traffic inference or current traffic extrapolation. Matrix calls the existing ETA route engine (not the separate MatrixEngine bulk API) so exact route and snap/cost policy can be checked. Timeouts and CPU admission retain permits; any work-budget failure discards partial plans.
- Exclude unreachable route, invalid snap, arrival at/after next slot start, max road time/distance, scenario cost cap / minimum scenario net benefit. Cost in integer halalas, rounded up per component; explicit operator vehicle cost/km, driver time/min, assumed incremental-trip margin (not observed income/profit). Maximize matched deficits then minimize total road seconds **within bounded selected candidates**, not globally optimal and no profit maximization. Compare modeled known-zone point deficit with/without recommended moves and aggregate deadhead kilometers/seconds/cost. No claim every repositioned taxi will receive an extra trip.
- Recheck same policy, aggregate census, pending counts, protection flags, selected identity/revision and exact fresh GPS after routed planning. Changed inputs suppress entire advice; strict recheck may reduce availability in fast-updating fleet. TTL bounded by snapshot/fix/session/policy validity/route arrival cutoff; advice isn't a claim, new trip may be assigned after return. No automatic repositioning.

## Deployment
Migration 0017 adds immutable policy and offline aggregate tables + bounded pending index; prior schema untouched. Back up DB, stop prior processes, migrate explicitly, reapply DBA grants in production. The restricted runtime role can read/insert but not update/delete/truncate both new tables. Use CORE-06 overlay guard **before** GitHub ZIP apply; the existing GitHub workflow does not automatically invoke it. Exact known cross-branch conflicts and compatibility patch provided separately (see validation / merge instructions). No secrets or real Saudi traces in ZIP.
