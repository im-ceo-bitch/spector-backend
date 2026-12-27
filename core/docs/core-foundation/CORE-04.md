# CORE-04 — Advanced Dispatch & Matching

Mobility Core only; cumulative CORE-01–04 on the supplied Block 20 source. Reuses the locked Rust Pathfinding Hungarian solver, existing Fleet, Trip, ETA/traffic/road routing, SQLx/PostgreSQL, Axum and Tokio. No new Rust dependency, route engine, broker, cloud product or parallel lifecycle. Maps and Mobility Lab own their independent releases.

## Runtime pipeline

- Opt-in ordinary digital order is enrolled in the durable PostgreSQL queue through the operator API (or optional sandbox mobile path below). The original trip and quote remain authoritative. Exact enrollment retries return the same queue; changed payload/ID conflicts. Cap 10,000 enabled active queue rows per tenant, with serialized admission. Each queue has an operator-selected regional partition and graph release hash, not a validated geofence.
- Native server wakes at bounded configurable intervals. Picks oldest due region/tenant/graph, then up to a configured number of oldest ready orders. Due index contains only enabled requested trips; an additive trigger follows real trip states and removes active/terminal orders from scheduling. Tenant and graph generations are never combined.
- PostgreSQL row leases (30 s) with SKIP LOCKED coordinate replicas. A repeatable-read transaction takes one supply snapshot and authoritative UTC timestamp. Existing census uses GPS freshness, service class, seat and accessibility constraints, channel availability, active claims, airport waiting tickets. Each previously offered driver is excluded for that trip before top-K truncation. Bounded supply errors return planning unavailable; no invented supply.
- Reuse Maps/ETA's directed origin-to-pickup + passenger-route evaluation on the pinned graph; one traffic generation per batch. No feasible road, over-limit ETA, missing/expired traffic vs static baseline are separately attributable. Route costs are produced by the existing trusted engine (not supplied by clients). Current ETA engine evaluates route pairs for each bounded shortlist; a faster shared multi-origin matrix and ETA calibration are later Maps/CORE-05 work, not a second implementation.
- Shared Hungarian solver maximizes feasible count, minimizes total pickup seconds, then prefers older request rows among equal cardinality/ETA. Stable row/vehicle ordering ensures replay; oldest-ready admission and retry backoff mitigate starvation, not a global optimum/fairness guarantee. Greedy nearest ETA over exactly the same ranked plans provides a comparator; batch metrics are **planned** not committed.
- Revalidate each selected claim on commit using existing trip, version, GPS, lease/session, street/airport availability and control deadline guards. Commit trip, original dispatch decision, lifecycle journal, enterprise trip event/outbox, queue attempt and lease completion transactionally. One car/driver/session cannot be double claimed, even while legacy immediate dispatch/airport commands run. The batch is intentionally NOT one giant all-or-nothing transaction; individual claims may fail and must be replanned. No unreserved nearest fallback can take another matched trip's car.
- No supply/route, competition and changed supply are bounded retry with 3–15 s backoff; graph or planner unavailable/airport policy uses 15 s. Expired worker leases are reclaimed on next tick (no in-memory source of truth). Queue attempts may have sequence gaps from expired/paused leases; the trip journal remains complete. CORE-03 limits original order to 15 minutes/3 assignments (pilot defaults). Driver decline or offer timeout reopens the same enrolled trip; it is automatically eligible again without offering previously used drivers. Active onboard rides are not released by this scheduler.

Airport protection: existing FIFO engine remains authoritative. Ordinary queue rejects pickups in active airport policy pickup zones and trips with prior FIFO claims. It rechecks at scheduling and before claim, and all actual claims also use existing reserved-supply lock/guard. This is policy-driven, not exhaustive real-world airport/geofence coverage. Regional corridor-specific mobile offers and airport bookings remain on existing policy-specific flow. Production needs the operator's active validated policies and real driver acknowledgments; no new driver notification provider was invented.

## API

Private tenant-scoped no-store routes (same existing operator read/write credentials):

- POST /v1/trips/{id}/dispatch/queue — opt in existing requested trip.
- GET /v1/trips/{id}/dispatch/queue — queue enrollment, enabled, trip state/revision, oldest/next/lease times, attempt count and last decision.
- POST /v1/trips/{id}/dispatch/queue/control — pause/resume via `{"queue_id":"...","enabled":false}`. Pause invalidates lease, not existing assignment. Resume respects original policy, deadline and tenant cap.
- GET /v1/trips/{id}/dispatch/queue/history?after_sequence=0&limit=50 — append-only audit with sequence, policy, graph hash, revision, batch ID, planned vs greedy metrics, evaluated/committed times, actual outcome, full candidate plan, selected index (committed only) and prior offer exclusions.
- GET /v1/trips/{id}/dispatch/{attempt_id} — existing decision receipt for committed assignment or recorded no-match plan. Contended/blocked/unavailable cases use queue history, not a fabricated successful dispatch receipt.

Example enrollment (graph hash must be actual active graph; existing revision must be used):
```json
{
  "queue_id": "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
  "expected_revision": 1,
  "graph_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "region": "riyadh",
  "radius_m": 3000,
  "candidate_limit": 8,
  "max_pickup_seconds": 900,
  "avoid_tolls": false
}
```

Capability: `dispatch_queue_rest_v1` appears only when graph/ETA/store are configured. Existing direct dispatch and v1 native iOS DTOs unchanged. Existing enterprise trip intake can create a trip and then enroll it; this stage does not automatically subscribe every enterprise-created trip. Queue policy/graph is immutable for an enrolled trip: after a graph change, the old job visibly waits with graph_unavailable if a new graph is loaded; if no graph is loaded the scheduler is idle and capability is absent. Pause and use an explicitly approved direct dispatch with new graph or issue a new booking under a revalidated quote. No silent graph re-pin or HTTP-provided matrix.

## Runtime configuration

`SPECTOR_DISPATCH_BATCH_SIZE=8` (1–16); `SPECTOR_DISPATCH_WINDOW_MS=1000` (250–5000). Scheduler shares existing operation/ETA CPU semaphores, skips when busy, uses one bounded native task/window, 20 s outer timeout and durable 30 s lease. CPU blocking work retains permit until actually finished. PostgreSQL serving statement and lock limits remain in force. No Cloudflare configuration changes.

Optional existing native iOS backend sandbox path: `SPECTOR_MOBILE_BATCH_DISPATCH=true`. Ordinary unbound mobile booking enrolls one queue with stable trip ID; reply can be requested while worker assigns and passenger status reads current state. Default false preserves immediate v1 mobile behavior. Airport/region policy-bound booking stays on earlier flow. A booking commit before enrollment is not atomic across the two APIs; on transport/DB failure retry the same booking ID, never create a second booking. Server production still rejects sandbox mobile origin settings. iOS source/UI changes are not included; validate requested-state polling before enabling default. No verified external driver push/identity integration yet.

## Migration and cumulative delivery

Additive 0015 creates queue/history tables, due/partition/airport lookup indexes and pending trigger. Original migrations 1–14 remain byte-for-byte unchanged. Existing active trips are not automatically enrolled, cancelled or re-assigned. Backup, rehearse restore, run migration with dedicated role and reapply production grants before serving; production verifies exact schema. No update to workflow/Cargo.toml/Cargo.lock/maps/lab/iOS. Never renumber an already applied SQL migration. Other branches may reserve the same migration; preflight must stop on collision.

This is a cumulative overlay, not a complete project directory. Trusted guard supersedes CORE-01/02/03 manifests (retained for history). It accepts original or prior exact file versions and refuses changed shared paths or migration collisions. Existing Apply workflow does NOT invoke it automatically. Before upload:
```bash
unzip -p /path/to/spector-backend-update-core-04-cumulative.zip scripts/core04-overlay-guard.py > /tmp/core04-overlay-guard.py
python3 /tmp/core04-overlay-guard.py --root . --archive /path/to/spector-backend-update-core-04-cumulative.zip
```
Upload only latest cumulative CORE ZIP at repository root; pull applied commit and repeat guard with --applied. Published Maps 01–02 and Lab 01–02 overlays have no path intersection with this CORE archive. Independently developed releases still need joint semantic compilation and end-to-end reliability qualification before the Saudi pilot.
