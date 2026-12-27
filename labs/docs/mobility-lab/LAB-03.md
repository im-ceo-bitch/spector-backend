> Latest cumulative LAB-04 uses schema v4 and the optional pinned Riyadh/RUH road network. See LAB-04.md for compatibility and migration.

# Spector Mobility Lab — LAB-03: Digital Twin & Fleet Simulation

Date: 2026-12-26 (Asia/Tashkent). Cumulative source overlay for LAB-01–03. This stage is **implemented in source, pending native runtime acceptance**. No production or public deployment changes.

## Purpose and architecture

The private Lab now offers two distinct modes from the same scenario:
- **Fast comparison:** the existing aggregate pool simulator and legacy evidence format, unchanged behavior.
- **Detailed hybrid digital twin:** a deterministic discrete-event model of individually identified, synthetic vehicles and exclusive leases. Uses the existing Rust `phase_roads`, route resolver, and `assign_zone` (which uses the shared production minimum-pickup assignment algorithm). No additional registry dependencies, services, containers, frontend frameworks, or external map services.

Lab stays in `spector-mobility-lab/` plus its separate `crates/spector-lab` service and dedicated PostgreSQL database. The reusable detailed simulator lives in `crates/spector-simulation/src/twin.rs`; changes to the existing engine only expose helpers at crate-local visibility and add a progress setter. Existing `run()` and its report contract are not replaced. Core/Maps branches must reconcile shared simulation files and lockfile before combined upload. See LAB-01 and LAB-02 for hybrid Cloudflare + MacBook separation. This stage does not add a public endpoint, production write, or new charge.

## Model and explicit assumptions

| Model item | Definition |
|---|---|
| Workload | Exact same seeded OD sampler and virtual tick/arrival stratification as existing coarse engine. Channel (app/street), rejection, cancellation, failure draws are independently derived from seed, request ID and domain, shared between both policies. Initial offline draw is per vehicle. These are Bernoulli assumptions, not actual market rates. |
| Lease | A car is either idle, offering, pickup, occupied or offline. Only the FIFO head may be leased from a selected zone. A lease persists through offer, pickup and trip; release or failure clears it. Event heap has one outstanding event per non-idle vehicle. |
| Driver acceptance | Offer delay, then rejection releases the car to tail of its origin queue. Acceptance advances to pickup unless cancellation occurs. |
| Passenger cancellation | Sampled change of mind or projected wait greater than patience, evaluated immediately after acceptance and before departure; no travel charged. |
| Pickup failure | Vehicle reaches pickup zone but no boarding; lease ends, car remains offline for configured recovery duration, then joins local idle tail. |
| Successful trip | Pickup completion boards passenger; occupied trip uses the shared phase road duration; on completion car joins destination zone. Regional OD legs use the same rules. |
| Street/app | Within each bounded dispatch chunk, street and airport-origin requests compete first in arrival order for local FIFO vehicles, followed by non-airport app batch. This is a fixed modeling choice, identical in both policies. Not a universal fairness policy. |
| Airports | With airport FIFO enabled, exact zone IDs ruh/jed/med/dmm designate reserved curb pools. Those cars serve only local origins. Street and airport-origin app requests share FIFO vehicle order; queue wait is time since entering idle at airport. Not an official airport rule or measured terminal waiting time. |
| Initial offline | Per-vehicle draw, one recovery timer starting at virtual zero. At 0%/100% endpoint the outcome is exact. No ongoing random offline cycle except pickup failures. |
| No eligible vehicle/no route | Request becomes terminal immediately at dispatch decision; no passenger backlog, reoffer, retry, repositioning or live demand reallocation in LAB-03. |
| Horizon | Events due at or before decision time are processed before dispatch. At final horizon, newly offered requests may be active. No extrapolation beyond horizon. |
| Real traffic and geometry | Assumed synthetic matrix only in Lab service. No live GPS or official rules, no real road geometry. LAB-04 adds pinned regional graph integration. |
| Economics | Deliberately omitted from detailed report until LAB-06; do not compare coarse projected fare to detailed outcomes as real revenue. |

No guaranteed improvement for Spector. Both policies get identical OD and model inputs, but state feedback after assignment can diverge. Exact cost matcher is used only for non-airport app requests; FIFO is common to both.

### Input and API

`GET /v1/lab/config` advertises `twin.version=1`, defaults, trace limit. Existing clients may omit `twin` (or send null). For detailed mode POST the same `scenario` and optional `generation` plus:

```json
{"street_hail_bps":3500,"driver_reject_bps":500,"passenger_cancel_bps":300,"pickup_failure_bps":100,"initial_offline_bps":800,"offer_seconds":15,"patience_seconds":600,"recovery_seconds":300,"airport_fifo":true}
```

Bps bounds 0..10000, offer 1..120s, patience 1..3600s, recovery 1..86400s. UI accepts whole percentages, API accepts basis points. Always preserve run ID on ambiguous submission. Same ID with changed scenario, generation reference **or twin settings** conflicts. Validation and durable fenced worker remain server-side. Schema version 3 adds nullable `twin` JSONB without invalidating legacy rows. The API remains v1.

### Evidence contract

Detailed reports are identified by `report_kind=hybrid_twin`, schema_version 1, `runtime_mode=sandbox`, synthetic true. Include scenario, twin config, workload and OD stream SHA-256; OD hash matches the original coarse workload for identical scenario. The detailed workload hash additionally incorporates request ID, channel and exogenous event flags. Policy reports include:
- App/street counts: requests, offered, accepted, boarded, completed, no_route, no_supply, driver_rejected, passenger_cancelled, pickup_failed, active_at_horizon.
- Terminal partition: requests = completed + no_route + no_supply + driver_rejected + passenger_cancelled + pickup_failed + active_at_horizon.
- Offer / acceptance / boarding milestones checked against corresponding active states.
- p50/p95 wait from request arrival to actual boarding (null if no boardings). No predictions mixed into boarded wait.
- Airport offer count & idle-wait sum (ratio only if denominator nonzero).
- State seconds vector [idle, offering, pickup, occupied, offline], sum = fleet × horizon; occupied utilization = occupied seconds / total fleet seconds.
- Initial and phase-boundary snapshots (max 25) with state counts, airport idle subset, per-zone available counts; at each snapshot verify queue ordering, car ownership, lease identity and one outstanding event per non-idle vehicle.
- First 256 transitions per policy, stamped with virtual second, vehicle ID, request ID (or null), zone index, from/to, reason; event_count covers every transition. Digest covers all transitions with deterministic binary encoding: BE u32 second/id, BE u64 request ID or MAX, BE u32 zone, one byte from/to enum index, BE u32 UTF-8 reason length, reason bytes. Initial allocation is captured by scenario and initial snapshot; trace includes changes only. No full trajectory or passenger record. UI previews first 30, JSON contains full retained prefix.
- Hashes are reproducibility identifiers rather than signatures; frontend checks structure, provenance fields and conservation but does not rerun Rust or recompute the cryptographic hashes.

Memory is bounded by fleet, event heap, request batch, shared matching matrix, histogram and capped summaries; snapshots verify leases with a temporary bounded set. Runtime at 1m logical requests is not asserted; LAB-07 measures actual MacBook performance and limits.

## Interface

English/Arabic (RTL) mode selector, editable assumptions, policy comparison, app/street outcome table, state-time cards, phase timeline with policy selector and bounded event trace. JSON export keeps exact scenario, optional generator attestation, twin settings and evidence. Legacy reports still render the old economics view. Full interactive spatial playback/heatmaps are LAB-08.

## Upgrade / local acceptance

Stop existing Lab service before migrating. If database schema is v1, apply 002 then 003. If v2, apply 003 only; v3 is idempotent with 003. Fresh dedicated Lab DB: 001 → 002 → 003. Do NOT run 002 again against v3; it correctly rejects unsupported schema version.

```sh
psql "$SPECTOR_LAB_DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/spector-lab/db/003-hybrid-twin.sql
npm --prefix spector-mobility-lab run check
cargo test --locked -p spector-simulation -p spector-lab
# Only disposable EMPTY database named spector_lab_test:
cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle -- --ignored --test-threads=1
SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)" cargo build --locked --release -p spector-lab
# Start as directed in LAB-01.md, then:
python3 scripts/lab03-smoke.py
```

Use the same protected local environment/token from LAB-01; no new secrets needed. Native compilation, Rust tests, PostgreSQL migration, browser run and real-machine benchmarks were not executable in the delivery environment. Do not label stage accepted before those gates pass. See LAB-03-VALIDATION.md.

## Cross-branch handoff

Overlay applies to original `spector-backend-main 2.zip` with all prior Lab files. It replaces original Cargo.lock (only previous Lab workspace package change) and exposes shared engine helper visibility in engine.rs/lib.rs; new twin.rs and all other files are Lab owned. If Core/Maps also changed engine.rs/lib.rs or Cargo.lock, merge those changes manually against current branch before uploading ZIP; do not blindly overwrite newer independent work. `scripts/lab-merge-lock.py` can merge Lab package into a compatible newer lockfile, then cargo --locked must pass. No workflows/production deployment files included. Next milestone LAB-04 depends on Maps real regional artifact and provenance.

> LAB-05 successor: current source requires Core-05, uses Lab schema v5
> (migration 005), and gives cross-branch integration instructions in
> LAB-05.md. Prior validation receipts remain historical evidence.
