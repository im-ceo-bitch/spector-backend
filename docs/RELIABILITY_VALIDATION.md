# Block 19 — validation evidence

Executed on December 25, 2026, in the development Linux x86_64 environment
with Rust 1.100.1 and a fresh local PostgreSQL 17.12. Existing locked
dependencies retained. Server and simulator measurements use **debug
binaries**, not release or the user's MacBook. This is a functional
reliability exercise, not a controlled hardware benchmark or an SLA.

| Check actually executed | Result |
|---|---|
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | 124 passed, 0 failed, 16 DB tests ignored |
| `cargo test --workspace --locked -- --ignored` with disposable PostgreSQL | 16 passed, 0 failed |
| `scripts/smoke.sh` | pass, REST journal/telemetry/replay and SIGTERM |
| `scripts/mobile-smoke.sh` | pass, pinned maps, pairing, passenger journeys, ordinary/airport dispatch, simulation, cancellation, replay |
| `scripts/simulation-smoke.sh` | pass, isolated job API, bounded capacity, cancellation, pinned route matrix |
| `scripts/reliability-smoke.sh` | pass, 160 successful authenticated DB reads, private metrics and graceful shutdown |
| Backend database interruption / recovery | actual DB stopped; readiness 503, liveness 200; restarted database, server readiness returned 200 without process restart |
| SQL statement timeout regression | actual `pg_sleep(3)` aborted with PostgreSQL SQLSTATE 57014 under 1s session deadline; following query worked |
| Python syntax and shell syntax checks | pass |

### Actual local HTTP measurements

Load tool `scripts/reliability-bench.py`, profile `operator-events`, GET
`/v1/events?limit=1`, authenticated read-only calls; no retries or live trip
writes. Raw JSON under `examples/reliability/reports/`.

- Normal smoke: shared cap 32, DB cap 8, concurrency 8, 160/160 HTTP 200,
  success p95 9.676 ms, elapsed 0.102806 s. Short local sample; not an SLA.
- Deliberate overload: shared cap **4**, DB cap 2, concurrency 32, 2,000 actual
  requests. 1,094 succeeded, 906 rejected with HTTP 503. Local aggregate
  confirmed exactly 906 front-door rejections; p95 successful reads 16.338 ms.
- Recovery immediately after overload: concurrency 2, 200/200 HTTP 200,
  in-flight counter 0. No process restart. Rejection under the artificially
  low cap is expected load shedding, not a production throughput estimate.

### Offline Saudi synthetic workload

`python3 scripts/simulation-bench.py --binary target/debug/spector-simulation`
ran the existing Riyadh million-request seeded fixture and checked both
baseline and Spector report counts. Exact values:

- Logical requests: 1,000,000; two strategies.
- Wall time: 3.262561 s; logical throughput 306,507.68/s.
- Child peak RSS: 9.62 MiB on this Linux environment (offline assumed-route fixture).
- Route evidence: **assumed**; does not load the full real Saudi road graph.
- See `examples/reliability/reports/million-synthetic-debug.json` for hashes
  and actual outcome counts. Not a production traffic or concurrency test.

### Still required before commercial deployment

Build and run release on the Intel MacBook; measure realistic pinned regional
road graphs, actual route matrix workloads, memory under mixed passenger and
operator traffic, production infrastructure and real data quality. Formal
availability/SLOs, soak and distributed load tests, tenant fairness, ingress
limits, backup/restore, security review and operator onboarding are Block 20
and partner deployment activities. iOS is not built or changed in this update.
