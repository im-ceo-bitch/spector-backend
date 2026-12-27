# Block 08 validation

Validated the existing project source against all 122 entries of the previous
Block 01–07 ZIP before editing. No prior file deleted. External crate name,
version, source and checksum sets are identical to Block 07; new workspace
dependencies reference only existing packages and new internal crate.

Toolchain: Rust 1.100.1. A freshly provisioned, disposable local PostgreSQL
17.12 database was used for the actual SQL migration, all database contracts
and executable smoke. No production account, fleet or real driver data used.

## Final cumulative result

`cargo test --workspace --locked --offline -- --include-ignored`: **58 passed,
0 failed, 0 ignored**, including four actual PostgreSQL tests. The final
executable smoke and local operator retention CLI also exited successfully.

## Test coverage

- Domain tests: 7 new tests (Saudi envelope and finite values, device time
  range, duplicate IDs and chronological ordering, quality/speed/recovery
  policy, freshness boundaries, exact nearby ranking/budget, history cursor,
  and a pinned road candidate check using the existing invented OSM fixture).
- PostgreSQL integration: one new substantive contract covering ordered
  batch receipts, retry after expiration, atomic rollback of conflicting
  batch including a new insert, same UUID isolated by tenant, late/poor
  accuracy/jump records, 20 concurrent distinct sample writes, 8 concurrent
  idempotent retries, latest pointer, complete tuple pagination, native
  spatial selection, stale exclusion, persistence on a fresh connection pool,
  and bounded retention cleanup.
- REST integration: one new database-backed test covering missing and
  read-only credentials, actual replay 201/200, conflict 409, invalid
  coordinate 400, private no-store responses, tenant isolation, history,
  nearby and capability advertisement.
- Previous 47 standard tests from Blocks 01–07 and both existing
  PostgreSQL contract tests were retained.
- Native debug workspace build, format check, strict Clippy and full
  Cargo Deny audit (advisories/bans/licenses/sources) succeeded.
  Cargo Deny still emits informational duplicate-version and unused-policy
  license warnings inherited from the earlier workspace.
- The core executable boot/authentication/health HTTP smoke including
  new telemetry ingest/replay/current/nearby and SIGTERM succeeded.
  Block 07 vector map origin smoke also passed after the update.

## Scope

Synthetic GPS samples verify functional correctness and concurrency, not real
Saudi taxi movement, national map completeness or production throughput.
This block does not claim a driver location is authentic, an eligible car is
available, or a candidate is a completed map match. Production deployment,
Docker release build, streaming transport, per-device enrollment, ingress and
GPS-spoofing protection are not tested/implemented here. Real operator data,
load capacity, privacy and retention review are required before commercial
launch.
