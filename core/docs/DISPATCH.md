# Spector Dispatch Engine 0.13.0 (Block 13)

Private operator dispatch for the Saudi mobility pilot. Its primary objective
is a short **road-network pickup time**, not the nearest straight-line driver.
It reuses Block 11's WGS84 candidate search, Block 10's traffic/ETA and
paired-route snapping, Block 12's atomic claims, PostgreSQL and the existing
Pathfinding crate. The static Route Matrix remains available for offline
analysis; it is not substituted for a traffic-aware route-pair quote.

## Bounded policy
1. Validate trip ID/revision, tenant, class, passenger capacity, accessibility,
   graph SHA, geodesic radius (1..10 km), candidate cap (1..12, default 8)
   and maximum road pickup duration (1..1800 seconds, default 900).
2. Shortlist the closest eligible fresh-GPS fleet sessions across supported
   provider kinds. A bounded shortlist is not a guarantee of global optimality.
3. Use one verified traffic generation and one prepared router for all
   pickup + passenger route pairs. Snapping continuity is checked; impossible
   routes and pickup times above the limit are discarded. Missing/stale
   traffic uses the existing static baseline and is labeled as such.
   A route-search budget failure aborts the request rather than ranking a
   partial set. No straight-line driving-time estimator is invented.
4. Rank by pickup driving seconds, then pickup road distance, geodesic
   distance and stable vehicle UUID. No fare, commission, ethnicity,
   passenger identity or uncalibrated fairness score enters ranking.
5. Execute: lock the trip and selected session via the same hierarchy as
   manual assignment; re-check the class, accessibility, radius, fresh GPS,
   exact planned fix and session revision, live lease and unique active
   driver/vehicle/session claim. The plan expires after 10 seconds.
   Try up to three ranked alternatives in **separate transactions** on
   supply-change conflicts, not while holding multiple session locks.
6. Record the chosen rank, plan, generated trip command and resulting trip in
   the same transaction as the claim and trip journal entry. An identical
   dispatch_id + request for that trip returns its original recorded result.
   A reused ID with changed input conflicts (409). A caller whose request
   timed out may retry the same request. Concurrent successful attempts
   cannot reserve the same driver or vehicle twice.
7. If no eligible or feasible supply was found, record a no-match decision
   with unchanged trip revision. For a new search supply a new dispatch_id.
   If all attempted ranked candidates changed, 409 supply_changed is returned
   with no recorded decision; replan/retry. No auto-retry loop or driver push
   offer is started by this block.

## REST v1

All three routes are tenant-private, bearer authenticated, cache-control
private/no-store. Preview and decision read require read access; execute
requires write scope. There is no client-supplied plan or candidate override.

| Verb | Path | Contract |
|---|---|---|
| POST | /v1/trips/{id}/dispatch/preview | Pure preview; no database decision or claim |
| POST | /v1/trips/{id}/dispatch | Compute + atomically commit with idempotency |
| GET | /v1/trips/{id}/dispatch/{dispatch_id} | Recorded decision, even after trip progresses |

Example request (replace UUID and pinned SHA from the active graph):
```json
{"dispatch_id":"93b6afbf-20d8-4872-a8ee-c200e8895152","expected_revision":1,"graph_sha256":"REPLACE_WITH_ACTIVE_GRAPH_SHA256","radius_m":3000,"candidate_limit":8,"max_pickup_seconds":900,"avoid_tolls":false}
```
Preview returns Plan with ranked compact quotes and disposition ranked,
no_eligible_supply, no_feasible_route, or pickup_limit_exceeded. Execute
returns {decision, replayed}; decision includes original plan, selected_index
(zero-based or null), resulting trip, generated command or null, and timestamp.
An unassigned result is not a failure to save — it is a recorded no-match.
400 invalid request/graph, 401/403 credentials/scope, 404 absent or different
tenant, 409 trip/dispatch/supply conflict, 503 unavailable or search budget.

Dispatch capability is advertised by /v1/info only when the server has fleet,
trip, dispatch store and a verified graph/ETA/traffic setup. A native server
can boot without a road graph but cannot plan a dispatch. Existing decisions
remain readable. Use synthetic graph fixtures for CI. Regional Saudi data
imports, map licensing, quality validation, field testing and calibration
remain separate from an actual live launch.

## Pure batch matching (Sandbox foundation)

`spector_dispatch::match_batch` takes up to 32 internal plans generated at
the same explicit virtual instant and graph/traffic generation. Candidate
identities are checked across plans. The already pinned Pathfinding
Hungarian solver maximizes matched trips first, then minimizes total predicted
pickup seconds among the supplied feasible edges. Dummy columns allow
unmatched trips without assigning an impossible pair. Canonical ordering
makes equivalent input order reproducible. This is a proposal, not an atomic
multi-trip live commit; each real claim must revalidate its supply. A
thousand repeatable matching trials in tests is not a capacity benchmark.
No road routing is reimplemented. No third-party map API, Google key, cloud
compute account or paid routing solver is required.

## MacBook / Cloudflare boundary

The planner is native Rust and has a storage trait, keeping Cloudflare out of
the commercial engine. On the Intel MacBook use native PostgreSQL and
bounded CPU concurrency, compile small regional graphs, run virtual-time
work in bounded batches. See HYBRID_INFRASTRUCTURE.md. Customers may deploy
the same engine on their own Linux servers; real traffic capacity is unproven.
