# Block 11 validation

All 147 entries from `spector-backend-update-01-10-cumulative.zip` were
verified byte-for-byte before development. No existing source path has
been removed. The set of 485 third-party packages (names, versions,
sources and checksums in Cargo.lock) is identical. One internal Rust
crate, spector-fleet 0.11.0, plus its SQLx adapter and API were added.

## Results

Rust 1.100.1, disposable PostgreSQL 17.12, real local native executable.
Synthetic Saudi-area coordinates only; no real operators or personal GPS.

| Check | Result |
|---|---|
| cargo check --workspace --offline | PASS |
| cargo fmt --all -- --check | PASS |
| cargo test --workspace --locked --offline -- --include-ignored | 79 passed, 0 failed, 0 ignored |
| cargo clippy --workspace --all-targets --locked --offline -- -D warnings | PASS |
| cargo-deny --all-features check | advisories, bans, licenses, sources OK |
| scripts/smoke.sh | PASS: native REST, telemetry, events, readiness, shutdown |
| scripts/traffic-smoke.sh | PASS: previous traffic and ETA integration |
| scripts/fleet-smoke.sh | PASS: real HTTP/PostgreSQL fleet API |

Six substantive tests added over the prior 73 tests:
- Four domain tests for registry/query validation and paging, state
  transitions/CAS/expiry/disabled semantics, fresh GPS and exact
  deterministic ranking, limit/duplicate/budget invariants.
- Real PostgreSQL hybrid registry contract: default disabled, immutable
  create/replay, unique external IDs, tenant and membership isolation,
  driver and vehicle concurrent opens, session expiry/replacement,
  freshness/accuracy/filtering, disable closures and keyset pages.
- Real PostgreSQL mixed-supply contract: owned, partner and independent
  vehicles available together in a single tenant; per-type filtering;
  simultaneous identical open retries; revision races; provider
  disable racing a new session open.

Native HTTP smoke independently verifies read-only versus read-write
scope, missing auth, private cache policy, real creation and replay,
concurrent-session exclusivity constraint, cross-tenant non-disclosure,
GPS ingestion/read, filters, pause/resume CAS, provider disable and
candidate removal. The script is added to CI.

The original 73 tests were rerun unchanged, including routing, map
delivery, telemetry, traffic, ETA and core transport contracts. The
local checks are not national-scale or full load testing; release
optimization, production Docker build and external deployment were
not run. Saudi regulatory compliance, external partner reconciliation,
production security audit and performance guarantees remain open.
