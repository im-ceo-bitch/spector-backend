# CORE-03 validation — 2026-12-26 (Tashkent)

Actual local Linux build and test, Rust 1.100.1, disposable PostgreSQL 17.12, existing locked dependencies. No GitHub/Cloudflare/MacBook/real fleet deployment. No million-user or benchmark claim.

| Check | Result |
|---|---|
| Clean cargo test --workspace --locked | 145 passed, 0 failed, 19 intentionally ignored DB cases |
| cargo fmt --all -- --check | passed |
| cargo clippy --workspace --all-targets --locked -- -D warnings | passed |
| cargo test --workspace --locked -- --ignored | 19 passed, 0 failed (actual PG17) |
| cargo build --locked, server and map/simulation binaries | passed |
| 14 existing HTTP/API/CLI smoke suites | passed (smoke, fleet, trip, maps-delivery, traffic, dispatch, pricing, demand, mobility, enterprise, simulation, mobile, reliability, mobility-mode) |
| release-tooling-test.py | passed |
| Native process restart and recovery worker | passed |
| Actual previous CORE-02 binary on empty DB, native migration 13 -> 14 | passed |
| Restricted production-mode role smoke | passed, disposable fixture with attested source |
| Cumulative overlay guard regression | see package test output documented in manifest delivery |

Recovery unit boundaries: exact expiry, attempts exhausted, late accept/assignment, no-show authorization and protection of onboard passenger. Integration: two worker pools race with expired accept; at most one committed recovery. The test runs in its own disposable database (CREATEDB privilege required), because other tests intentionally create expired tenant fixtures. Reassignment preserves trip and receipt; terminal event count compared with journal revision; one review per due event; tenant isolation, concurrent operator replay, regular progression and blocked onboard override. HTTP smoke terminates a native server, moves the fixture deadline into the past using test SQL, then starts a new server and confirms actual automatic recovery, exact receipt, tenant/scope and replay. It does not wait natural 45 seconds or inject clocks into serving API. Migration smoke starts actual CORE-02 and then actual CORE-03, verifies all 14 migrations and prior assigned trip, receipt and claim remain intact. No active legacy assignment is automatically cancelled.

Reproduce:
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
# Dedicated test admin, NOT live DB; CREATE DATABASE needed for global worker isolation.
export TEST_DATABASE_URL=postgres://test_user:test_password@127.0.0.1:5432/spector_core03_test
cargo test --workspace --locked -- --ignored
cargo build --locked -p spector-server
# Use a separate fresh disposable loopback DB for each script:
python3 scripts/core03-recovery-smoke.py
python3 scripts/core03-recovery-smoke.py --previous-binary /path/to/trusted/core02-backend
```
For production-mode smoke use separate disposable admin and restricted role URLs as in scripts/mobility-mode-smoke.sh. Existing CI workflow remains unchanged; the new standalone restart/upgrade scripts are not automatically run there. For the target hardware still measure CPU/RAM, queue backlog, p95/p99 and load using integrated Maps+Core+Hub and realistic KSA traffic. Real provider driver acknowledgment, authorization policy, operation SLAs and financial integration remain prerequisites to production pilot. Deadline worker stops and retries on an error; monitored remediation and stress validation remain necessary.
