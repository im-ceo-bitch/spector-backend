# CORE-04 validation — 2026-12-26 (Tashkent)

Actual local Linux execution with pinned Rust 1.100.1, disposable PostgreSQL 17.12 and locked crates. Synthetic Saudi test graph, no Saudi provider/actual trips. No GitHub/Cloudflare/MacBook deployment or million-user throughput claim.

| Check | Result |
|---|---|
| cargo fmt --all -- --check | passed |
| cargo clippy --workspace --all-targets --locked -- -D warnings | passed |
| cargo test --workspace --locked | 147 passed, 0 failed, 20 intentionally ignored DB cases |
| cargo test --workspace --locked -- --ignored | 20 passed, 0 failed on disposable PostgreSQL |
| cargo build --locked, backend and map/simulation binaries | passed |
| Existing 14 HTTP/CLI smoke suites | passed |
| Optional mobile sandbox batch mode | passed with passenger status polling; existing immediate mode and FIFO unchanged |
| Actual native restart / expired durable queue leases | passed |
| Actual HTTP workload, two native replicas | 32 concurrent orders, 12 vehicles, 12 unique assignments, 20 requested (no fabricated supply) |
| Native CORE-03 binary -> CORE-04 migration 14->15 | passed; previous active trip and receipt survive |
| Actual restricted-role production-mode queue with pinned synthetic graph | passed |
| Release tooling | passed |
| Overlay preflight and regression | 19 regression cases + independent branch preflight/postcheck |

The PG integration test's dedicated database (CREATEDB test admin required) uses two independent stores; both lease different orders and intentionally race for the same car. Exactly one commits; other records supply_changed and retries. Tests cover loss/replay, prior driver exclusion, resumed same trip, sequence cursor, expired/replaced lease, pause and resume, tenant isolation and existing recovery budget. Native smoke compares two actual fixture graph trips with constrained accessibility, checks cardinality 2 vs greedy 1, tests lost lease by stopped process and test-only timestamp SQL, and validates real automatic assignment/retry, no route/no supply, FIFO policy rejection, street channel exclusion, read-only and cross-tenant authorization. Separate production fixture runs same logic with restricted DB role and admin-provisioned pinned graph; no real provider credentials.

## Reproducible deterministic synthetic solver evidence

`cargo run --locked -p spector-dispatch --example core04_matching_bench`

One fixed seed (42), 1,000 windows x 16 synthetic orders, 16 possible vehicles (not live traffic). Matrix eligibility and costs generated deterministically; runtime wrapper compared to greedy nearest ETA over identical inputs, and the same shared assignment primitive used by the simulator. No network, DB, route time or hardware extrapolation included in timing.

| Metric | Hungarian batch | Greedy nearest ETA |
|---|---:|---:|
| Matched among 16,000 possible requests | 15,965 | 14,543 |
| Match fraction | 99.78% | 90.89% |
| Total pickup ETA (102 windows where cardinality equal; seconds) | 253,238 | 305,778 |
| Windows where optimized plan serves more | 898 | — |

+1,422 matches (+8.89 percentage points / +9.78% relative to greedy); -17.18% sum ETA only on equal-cardinality windows. Distinct comparison denominators; when batch matches more, sum ETA is not a like-for-like measure. Every one of 1,000 test windows passes objective parity between runtime wrapper and shared simulation primitive; deterministic replay 1,000/1,000. Solver-wrapper debug timings from local execution: p50 249 us, p95 443 us, p99 780 us, max 2,400 us. These timings exclude routing/DB and are not an end-to-end SLA.

## Reproduce
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# dedicated test admin, NOT live DB; CREATEDB needed
export TEST_DATABASE_URL=postgres://test_user:test_password@127.0.0.1:5432/spector_core04_test
cargo test --workspace --locked -- --ignored
cargo build --locked -p spector-server -p spector-map-data -p spector-road-graph
# Fresh disposable loopback DB for each independent scenario.
python3 scripts/core04-queue-smoke.py --load
python3 scripts/core04-queue-smoke.py --previous-binary /path/to/trusted/core03-backend
# Dedicated DB admin and pre-created restricted login; local test trust only.
python3 scripts/core04-queue-smoke.py --production-role spector_runtime
SPECTOR_MOBILE_BATCH_DISPATCH=true bash scripts/mobile-smoke.sh
cargo run --locked -p spector-dispatch --example core04_matching_bench
```

New standalone smoke and benchmark are not automatically run by the unchanged GitHub workflow. Remaining validation includes combined Maps/Lab branches, target Mac/Cloudflare deployment, load at Saudi-region scale, actual traffic quality, external driver push/ack, and production provider access. The test proves bounded synthetic behavior and transactional exclusivity, not superiority over Uber.
