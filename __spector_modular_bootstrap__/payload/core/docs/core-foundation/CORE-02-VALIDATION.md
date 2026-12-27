# CORE-02 executed verification

2026-12-26 (user timezone); isolated Linux x86_64 Rust 1.100.1, PostgreSQL 17.12. No user/operator secrets or real trips, only synthetic Riyadh-area fixtures. Temporary PostgreSQL processes stopped after verification.

| Check | Actual result |
|---|---|
| cargo fmt --all -- --check | PASS |
| cargo clippy --workspace --all-targets --locked -- -D warnings | PASS |
| cargo test --workspace --locked | 141 passed, 0 failed; 18 DB tests separately below |
| cargo test --workspace --locked -- --ignored | 18 passed, 0 failed |
| Existing 13 CI smoke scenarios | 13/13 PASS, includes extended fleet HTTP synthetic adapter, mode/auth/tenant/replay and actual candidate filtering |
| mobility-mode-smoke.sh | PASS on separate production-marked disposable DB, prior security checks and CORE-02 synthetic rejection/attested source with unprivileged serving role |
| Journal privilege inspection | PASS: SELECT and INSERT allowed, UPDATE and DELETE denied |
| core02-restart-smoke.py | PASS: actual Rust process gracefully stopped and restarted, persistent physical claim and exact replay, release/reconcile and restored eligibility |
| core02-restart-smoke.py --previous-binary | PASS: original Block 20 binary built from original archive; old 12 migration schema and existing assigned trip upgraded to migration 13, external competing claim rejected |
| release-tooling-test.py | PASS |
| cumulative overlay guard regression | 15/15 PASS against original and CORE-01 applied snapshot; collision, migration order, data tampering and protected workflow checks |

159 executed Rust tests (6 new: 4 pure domain and 2 real PostgreSQL). New DB cases include concurrent replay, mismatched replay, tenant isolation, stale signal, unknown retention, exact release, rebind, historic claim ID conflict/rollback, independent connection pools; 12 competing external-vs-digital or airport allocations yielded exactly one committed winner per scenario. Actual process restart separately exercised via HTTP. Existing reliability smoke: bounded local authenticated loopback requests only; not a capacity claim. All 12 prior migration files and all Cargo manifests/lock and workflows unchanged.

The saved MAPS-01 update ZIP (SHA-256 77e1f9cc744ef5a8c0e8dc9f3b76aecd9717dc0d70a40c7568011f9a71e6ecb6) has no identical root-relative payload paths or SQL migration files overlapping this archive. This is a path comparison only, not a build of the merged branches; newer unpublished changes are not included.

Not tested: actual MacBook/Cloudflare/GitHub deploy, actual Saudi operator adapter and fleet-wide enrollment, iOS client, independently published Maps/Hub changes, production-scale concurrency, loss of external network over an extended time, customer economics. Old Block 16 native binary for **enterprise-upgrade-smoke.sh** still not provided; this is separate from the actual Block 20→CORE-02 additive upgrade that passed. Do not claim production readiness or superiority over incumbent aggregators.
