# CORE-01 verification record

Date: 2026-12-25. Executed on Linux x86_64, Rust 1.100.1 (repository pin), native disposable PostgreSQL 17.12 on loopback, independent synthetic fixtures. No external Saudi operator data or user's production credentials. The database was stopped after testing. The two input ZIP digests are recorded in CORE-01.md.

| Actual verification | Result |
|---|---|
| cargo test --workspace --locked --no-run | PASS |
| cargo fmt --all -- --check | PASS |
| cargo clippy --workspace --all-targets --locked -- -D warnings | PASS |
| cargo test --workspace --locked | 137 passed, 0 failed, 16 ignored (DB suite below) |
| cargo test --workspace --locked -- --ignored (dedicated test DB) | 16 passed, 0 failed |
| Existing CI HTTP/CLI smoke suite: smoke, fleet-smoke, trip-smoke, maps-delivery-smoke, traffic-smoke, dispatch-smoke, pricing-smoke, demand-smoke, mobility-smoke, enterprise-smoke, simulation-smoke, mobile-smoke, reliability-smoke | 13/13 PASS |
| Extra mobility-mode-smoke (separately provisioned DBs, synthetic/attested mode and production marker) | PASS |
| New core01-contract-smoke.py (actual authenticated HTTP, absent/pinned graph, capability, graceful shutdown) | PASS |
| release-tooling-test.py (credential and package integrity/tamper fixture) | PASS |
| Additional legacy enterprise-upgrade-smoke.sh | NOT RUN: missing trusted native Block 16 executable (SPECTOR_PREVIOUS_BINARY). No SQL migrations changed here. |

Total: 153 Rust tests passed, 0 failed; 10 new Rust tests added (8 shared contracts, 1 dispatch, 1 API). This is not a coverage percentage. Existing unit/DB tests and cross-engine HTTP paths exercise the prior system too. The new contract tests cover fingerprints, invalid schema, policy identity, graph/time validity, traffic expiry edge, invalid provenance and comparable input. API suite checks authorization, private no-store, metadata only and isolation from passenger/observability origins.

The reliability smoke ran 160 actual authenticated loopback requests at concurrency 8; 160 HTTP 200, existing thresholds passed. One synthetic run, not a sustained benchmark, Mac result or SLA. No 100k/1m logical simulation target executed for this stage; those are workloads to validate later. Map tests use synthetic fixtures, not all Saudi roads.

The manifest-based delivery preflight has independent Python regression checks; see instructions in CORE-01.md and scripts/core01-overlay-guard-test.py. ZIP members match the manifest. No dependency or migration change. There is no automatic preflight hook in the unchanged Apply workflow.

Not yet validated: a clean GitHub Actions run after upload, actual Intel macOS native build/deploy, user's Cloudflare configuration or iOS build/device, Hub adoption of experiment contract, independently merged Maps policy, operator replay authorization, external pilot load, economic uplift and production readiness. CORE-01 closes the local contract/build implementation gate, not the integrated release gate.

