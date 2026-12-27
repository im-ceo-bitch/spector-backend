# Spector Mobility Lab — LAB-05 Algorithm Lab & Comparative Benchmark

## Architecture and scope

LAB-05 extends the same single Rust worker, dedicated PostgreSQL run registry,
same-origin authenticated web application, and LAB-01–04 simulation engines.
No new microservice, storage platform, provider, paid service, registry
dependency, production credentials or external data transfer. The native Lab
listener stays private loopback; Cloudflare/partner access is a later gate.

Both coarse and detailed hybrid modes use:
- Greedy reference: arrival-ordered nearest feasible road ETA, stable zone tie.
  Baseline version greedy-nearest-eta-arrival-v1.
- Spector: existing Core optimizer, same bounded pickup matrix. Maximize
  cardinality, minimize total pickup ETA, then prioritize older requests when
  the first two objectives tie (Core-05 contract core05-cardinality-eta-age-v1,
  production queue policy saudi-batch-pickup-v1).
- Both policies get the same deterministic demand stream, initial fleet,
  traffic, road reachability, max pickup, street/airport rules and failure
  draws. Fleet trajectories may diverge as a consequence of decisions.
- Actual Core-05 evaluate_batch and Lab capacity adapter receive five identical
  matrix fixtures; evidence is attached to each report. The shared Pathfinding
  dependency is unchanged. This proves assignment-layer parity, not live GPS,
  fleet eligibility/ETA candidate acquisition, commit/retry or all online
  queue semantics. Full runtime validation remains a LAB-12 gate.
- Compile-time dependency on Core-05 queue API: an older branch will not
  silently build a new benchmark using the previous Spector algorithm.
  LAB-01–04 historical records are not relabeled as Core-05 comparisons.

No approved operator-specific dispatch policy was supplied.
operator_baseline_available is false. Never label the disclosed greedy reference
as the target operator or a competitor. A separately versioned operator policy
requires authorized inputs and replay acceptance.

## Experimental contract

Optional benchmark JSON on the existing POST /v1/lab/runs submission:
version=1, repetitions=5, demand_bps=15000, traffic_bps=11500. JSON null or an
omitted factor disables that arm. The versioned plan fixes the consecutive
seeds before execution: the base scenario seed plus 0..repetitions-1 (3–12).
The original scenario is fingerprinted and its attestation is retained.

One-factor arms (not combined with each other):
- Base: exact scenario, only seed differs after the first pair.
- Demand: multiply phase request counts by 101–200%, rounding each upward.
  Zero phases stay zero; OD weights unchanged. Record exact resulting counts.
- Traffic: multiply phase factors by 101–150%, rounding upward; preserve
  pinned directed corridor plan. Reject factors outside valid scenario
  bounds, never silently clamp. No new edge congestion or live rerouting.
- With both enabled there are three arms, max 36 seed pairs. The original
  generator attestation applies to the base only, not transformed arms.

One logical request visit is simulated for BOTH policies and counted once in
progress, including unmatched requests. Total = sum(arm requests) × seed
count. Max 200,000 paired visits, 10,000 fleet, Core queue batch ≤16, existing
7-day/24-phase limits and 900 s cooperative wall budget; the ordinary single
simulation retains its 1M request admission cap. The worker streams pairs
sequentially and keeps bounded results, not fleets/event logs for all pairs.
Actual Mac performance and million-scale benchmarks remain LAB-07.

Cancellation/failure aborts the complete benchmark: no partial success report.
Idempotency includes the plan. Same UUID and inputs return original result
even when a past map is unavailable, changed plan returns conflict. A queued
benchmark whose submitted build differs from actual worker build fails with
benchmark_build_changed, rather than silently rerunning a different optimizer.
Build with SPECTOR_LAB_BUILD_ID set to the combined revision. An unversioned
local build is not sufficient for partner-grade provenance.

## Metrics and reproducibility

Each pair records seed, scenario / OD / workload / actual full-engine report
SHA-256, paired KPIs and per-arm route evidence (including pinned graph,
matrix/phase, corridor). Store a compact summary instead of all event traces;
full runs can be regenerated from their inputs and compared hashes.
Experiment fingerprint incorporates base scenario, plan, baseline and Core
contract identifiers, twin config, spatial plan incl. network hash. DB
submitted and execution build identities are separate from deterministic
reports.

Metrics: assigned (coarse) or offered (detailed), completed by horizon,
completion rate (integer basis points), no supply, pickup p95, busy share.
Pickup p95 is among assigned requests in coarse or boarded in detailed; if
either side is missing, only that pair's pickup metric is excluded. Coarse
busy share = busy/time capacity; detailed = offering+pickup+occupied /
all fleet horizon time. Busy share is diagnostic, not universally beneficial.
For each arm/metric retain both means, signed S−B paired mean, sample SD,
two-sided 95% Student-t interval (n−1 df for n≥2), favorable/tie/unfavorable
counts; rates stored in basis points and stats in milli-units. n=0 null,
n=1 has no SD/interval; all equal deltas can have a zero-width interval
conditional on those seeds. These exploratory intervals assume reasonably
independent seed replications, do not control multiple comparisons, and
do not establish actual performance in Saudi taxi operations. No selective
removal of negative or null findings.

EN/AR RTL web UI: benchmark designer, total visits guard, arm selector and
sensitivity table, paired stats + intervals, all seeds with metric selector
and hashes, five visible parity fixtures, build/graph/model provenance,
JSON export. Browser validates identities, bounds, every seed, route evidence,
and arithmetic; no client dispatch calculations. Immutable benchmark report
rendering is memoized so polling does not repeatedly close proof controls.
Ordinary reports retain their existing interface.

Pinned Riyadh presets require native graph load:
- LAB-04 Riyadh/RUH pinned synthetic weekday.
- Riyadh controlled contention: deliberately nonrepresentative 30-minute
  artificial burst with 240 requests, 40 initial cars concentrated in north
  and center, equal center→north / south→center OD weights, 80% travel
  time factor, base seed 520. Used to exercise contested capacity; not a
  traffic or demand forecast. Retain both sparse and contention results.
  Other KSA regions use explicitly synthetic matrices from LAB-02.

## Integration and installation

1. Install exact CORE-05 and MAPS-04 source overlays (or explicitly reconcile
   newer versions) before LAB-01–05. MAPS-04 uses the same graph artifact as
   MAPS-03. Lab's cumulative ZIP adds no new Core/Maps source paths; it
   retains only the shared lock entry and LAB-01–04 simulation extensions.
2. Known upstream collision: both CORE-05 and MAPS-04 overwrite
   crates/spector-server/src/main.rs. Core adds mobile batch, recovery and
   scheduler; Maps adds pinned assets/content router. A blind overwrite
   can remove one side. An opt-in exact-SHA three-way merge helper and two
   reviewable patches are provided in scripts/lab05-merge-server.py and
   docs/mobility-lab/lab-05-integration/. From repo root, AFTER both overlays:

       python3 scripts/lab05-merge-server.py
       python3 scripts/lab05-merge-server.py --apply

   The default only inspects; use --apply only on exact known input. Verifies
   patch output in isolation before modifying one file, then final SHA.
   Idempotent on merged file, refuses unknown/newer/custom source. The Lab
   ZIP never auto-applies this patch or overwrites server main. The merged
   server contains both sides; validate the combined revision before deploy.
3. Existing dedicated Lab DB v4: stop Lab service, apply only 005. Older DB:
   apply missing migrations in order. Fresh DB: 001→002→003→004→005.
   Do not rerun prior migrations against v5. No Core production DB change.
   Preserve newer Cargo.lock if integrating newer releases; run
   scripts/lab-merge-lock.py only for compatible augmentation and test locked.
   Keep the pinned graph on local Mac storage; do not put it in Git.
4. With existing dedicated database/token and loopback configuration:

       psql "$SPECTOR_LAB_DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/spector-lab/db/005-paired-benchmark.sql
       cargo check --locked -p spector-server
       cargo test --locked -p spector-dispatch -p spector-simulation -p spector-lab
       npm --prefix spector-mobility-lab run check
       SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)" cargo build --locked --release -p spector-lab
       # Start with existing sandbox env and local graph; see LAB-01/04
       python3 scripts/lab05-smoke.py

No production deployment or actual operator data is inferred from source or
package acceptance. See LAB-05-VALIDATION.md for executed gates.
