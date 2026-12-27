# LAB-05 technical validation — 2026-12-26

## Executed gates

- Exact original backend + Core-05 + Maps-04 and cumulative Lab overlay.
  Rust 1.100.1 Linux x86_64, offline locked dependencies. 44 ordinary Rust
  tests: 10 Core dispatch integration, 11 Lab, 15 simulation unit, 8 simulation
  integration. Two opt-in tests excluded by default: PostgreSQL lifecycle
  separately executed, actual graph rebuilt by native Lab HTTP startup.
- Native tests include five exact Core queue/Lab assignment fixtures,
  deterministic paired arms, exact ordinary-engine report hash parity,
  coarse/detailed OD parity, missing metrics, variance/CI and loss/tie
  accounting, bounded workloads, cancellation before work, actual pinned
  matrix test, controlled contention preset and a second actual graph
  two-vehicle planning fixture.
- Clippy for all targets in Lab, Simulation and Dispatch with -D warnings
  passed after preserving behavior and replacing one prior modulo lint.
- PostgreSQL 17.12: isolated dedicated unprivileged-role test DB. Migration
  001–005, legacy record preserved, v5 idempotence, benchmark workload
  accounting, exact duplicate/admission conflict, completed output and
  reread, queued benchmark cancellation and changed-build refusal.
- Actual Lab HTTP on loopback: rebuild actual compressed 383,061-node /
  769,364-directed-edge Riyadh graph (same MAPS-03 graph artifact used by
  MAPS-04); pinned network hash matched LAB-04. Five completed benchmark
  jobs (66 total seed pairs, counting the exact duplicate benchmark),
  63,531 paired logical request visits. Each pair runs both algorithms.
  One additional ordinary single run checked against the first paired
  result. Exact repeat equality, rejected invalid plans/oversized workload/
  wrong graph, generated base attestation, retained all results. Separate
  graph-disabled restart test retained previous report and accepted exact
  retry, refused new spatial experiment.
- Node 14/14 including actual final API receipts and prior LAB-04 receipts.
  Static HTML/JS audit: 131 unique IDs, 82 static references, 122 EN/AR
  markup translation keys. No browser engine installed (wrapper and
  Playwright runtime lacked the browser executable), so no claim of
  visual rendering, responsive interaction or accessibility audit.
- Upstream merge: both exact shared server input variants were patched in
  isolation and SHA matched; helper idempotent, refused modified unknown
  source. After the three-way merge, cargo check --locked --offline
  -p spector-server passed on combined Core-05 + Maps-04 + Lab source.
  No production server runtime or deployment performed. Patches are
  opt-in documentation assets; no automatic overwrite of server main.

## Actual outcomes, including neutral findings

The sparse Riyadh synthetic weekday sample used 1,080 requests per seed,
60 vehicles, 5 seeds, plus demand and traffic sensitivity arms. Base average
completed counts were 598 vs 598 coarse, 533 vs 533 detailed. Both policies
tied on counts and pickup p95 in those arms. The independently constructed
controlled contention sample used 240 requests, 40 vehicles and 5 seeds.
Both policies completed 20 on average in the base arm, with equal p95;
busy-share mean differed by +34.8 basis points for Spector (not a claim of
benefit). The demand stress arm also showed a directional busy difference;
neither arm establishes a completed-trip uplift. The generated scenario
also tied on completion and p95. Do not cherry-pick the objective tests to
represent aggregate operator performance.

The five small Core fixtures demonstrate matching semantics. For an equal
two-match fixture, greedy total pickup duration was 110 seconds, Core 23
seconds; cardinality fixture greedy 1 vs Core 2. Independent pinned real
matrix native test constructed a two-request/two-car hypothetical batch:
center then south pickups, one car each north and center, phase factor 80%,
pickup cap 900 s. Matrix [[840,287],[null,616]] seconds. Actual Core queue
and Lab adapter: greedy chooses center for first and cannot serve second;
optimized chooses north then center, 2 matches, 1456 s aggregate versus
1 match. Constructed case only, not measured live fleet or real traffic.

## Evidence contents

lab-05-evidence/native-qa-summary.json: source and graph SHA-256 identities,
test counters, actual paired statistics (including repeat canonical report
hash), actual pinned toy batch proof, exact receipt hashes. Four compact
actual API receipts (coarse, twin, contention, generated) are included;
repeat report identical to coarse, summarized by its hash. Receipts are
synthetic-only local experiments under build identifier lab05-qa-core05-maps04,
not signed deployment certifications. Full JSON supports the actual
browser contract test via SPECTOR_LAB_TEST_BENCHMARKS (comma-separated paths).

Final source also has memoized rendering and behavior-preserving lint
cleanup after the HTTP run; native tests, Clippy and Node contracts rerun.
Runtime flags/credentials not included. Browser execution, actual Intel
Mac CPU/RSS/latency, Cloudflare, production integration with operator data
and commercial validation remain open. No operator-specific comparison
available. No paid service, new registry dependency or production database
change.
