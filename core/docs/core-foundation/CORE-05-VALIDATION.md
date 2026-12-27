# CORE-05 validation — 2026-12-26 (Tashkent)

Test environment: local Linux, Rust 1.100.1, locked crates, PostgreSQL 17.12 disposable loopback databases, directed synthetic Saudi fixture graph. No deployment, no external provider credentials or real driver observations.

| Executed check | Result |
|---|---|
| cargo fmt --all, cargo clippy --workspace --all-targets --locked -- -D warnings | Passed |
| cargo check --workspace --all-targets --locked | Passed |
| cargo test --workspace --locked | 149 passed, 0 failed, 20 DB tests intentionally ignored |
| cargo test --workspace --locked -- --ignored | 20 passed, 0 failed with disposable PostgreSQL |
| cargo build --locked -p spector-server | Passed |
| New native CORE-05 fixture smoke --load | Passed: 32 concurrent orders, 12 cars, 12 distinct assignments, 20 waiting, two native replicas |
| Native previous CORE-04 binary → CORE-05 (15 → 16) | Passed: existing active assignment + journal receipt survive, no invented historical prediction |
| Restricted-role production-mode fixture | Passed using pooled real PostgreSQL/migrated schema/pinned synthetic graph; not production deployment |
| Existing mobile, dispatch, mobility, trip, enterprise, pricing, demand, traffic, simulation, reliability HTTP smoke | 10 passed |
| Modified mobile smoke incl. explicit ETA ownership/allowlist, direct and batch mode | Both passed |
| Overlay guard: baseline + prior cumulative releases, conflict, migration ordering, tamper, protected paths | 21 passed; separate Maps and Lab overlay preflight/postcheck passed |

Initial PG smoke detected a null-handling constraint defect on pending observations; corrected within unreleased 0016 and rerun with fresh disposable databases. No migration was applied to an actual provider/user database. The durable DB test confirms 22 completed assigned-to-arrived observations in one synthetic cohort, cold start below 20, empirical intervals after 20, original promise unchanged through completion, report denominators, tenant boundary, airport queue separation and existing concurrency/replay/recovery tests. Real HTTP smoke confirms route-backed original promise and fresh live leg, queue release/reassignment, state transition milestones and separate route for passenger leg. Missing and expired snapshot evidence and hash mismatch are tested in pure route contract tests; existing traffic HTTP smoke passes. Changing the active real graph with live trips and external traffic/provider observations remains a combined Maps QA gate.

## Chronological synthetic held-out test
Executable: `cargo test --locked -p spector-dispatch --test dispatch core05_calibration_is_bounded_chronological_and_honest`.

One intentionally constructed test cohort: 40 prior residuals repeating 45, 50, 55, 60, 65 seconds; later 20 held-out records with the same explicit synthetic distribution. Original road duration 30 seconds; calibration median +55 seconds, residual P90 10 seconds. No leakage from held-out rows into the calibration calculation. This verifies expected behavior only, not real-world accuracy.

| Metric on 20 held-out synthetic observations | Road-only | Road + operational allowance |
|---|---:|---:|
| Pickup absolute-error MAE | 55 s | 6 s |
| Pickup absolute-error P90 | 65 s | 10 s |
| Empirical prediction-band coverage | not produced | 20/20 |
| Dispatch ranking effect | unchanged | unchanged |

The previous batch matching objective and maximum road pickup limit remain intact. Core now records durable timing and exposes review advice (delay/no route), rather than claiming improved assignment optimization without independent data. Operational calendar currently includes Saudi local four-hour slots and Friday/Saturday; public holidays, Ramadan and Hajj need explicitly versioned and verified calendars. District reports currently use labeled coarse geographic cells, not official boundaries. Live ETA is road-only remaining duration. Calibration is not a probabilistic model or pickup SLA.

## Reproduce
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Only isolated test database with CREATEDB test admin; not live database:
export TEST_DATABASE_URL=postgresql://test_user@127.0.0.1:5432/spector_core05_test
cargo test --workspace --locked -- --ignored
cargo build --locked -p spector-server -p spector-map-data -p spector-road-graph
# Use separate disposable loopback DB per invocation.
python3 scripts/core05-eta-smoke.py --load
python3 scripts/core05-eta-smoke.py --previous-binary /trusted/core04-backend
python3 scripts/core05-eta-smoke.py --production-role spector_runtime
SPECTOR_MOBILE_BATCH_DISPATCH=false bash scripts/mobile-smoke.sh
SPECTOR_MOBILE_BATCH_DISPATCH=true bash scripts/mobile-smoke.sh
```

Branch compatibility: latest saved Maps 01–03 and Mobility Lab 01–03 archives compared by exact member paths; no overlap with cumulative Core 01–05. No combined runtime build performed. Actual Saudi graph/traffic calibration and external provider pilot, MacBook/Cloudflare, iOS UI, real-scale throughput and independently held-out accuracy remain unverified. The unchanged GitHub Apply workflow does not execute the manual guard or these new smoke scripts automatically.
