# Block 10 validation

All 141 entries in the previous cumulative ZIP were verified byte-for-byte
before editing. Existing paths remain included. The set of external
package names, versions, sources and checksums in Cargo.lock is unchanged.
Rust 1.100.1, disposable PostgreSQL 17.12, actual local executable.
No production or personal data used.

## Automated tests
`cargo test --workspace --locked --offline -- --include-ignored` completed
with **73 passed, 0 failed, 0 ignored**. The previous 65 tests are retained
and tested together. Eight additional substantive tests:

- Five ETA domain tests for partial-edge timing, explicit missing/expired/
  future snapshot fallback, inconsistent generation rejection, observed
  distance coverage, zero travel vs no route, shared pickup snap, summed
  times and rejection of stale, missing, future, low-accuracy or mismatched
  vehicle fixes.
- Existing pathfinding Dijkstra cross-check against traffic-weighted A*
  over every ordered fixture node pair; no new solver.
- Dynamic diamond-graph path switch under slowdown, partial-edge time,
  bounded graph-pinned override validation, unaffected static route and
  shortest objective.
- Ride continuation preserves pinned direction/fraction and mapped
  turn prohibition at the pickup node.

The existing real PostgreSQL traffic contract was extended to verify one
complete aggregate generation for ETA, full velocity values, missing
snapshot, per-tenant and per-graph isolation. All prior routing, matrix,
map catalog, geocoding, telemetry, map delivery, traffic, core REST/gRPC
and storage tests passed.

## Executable validation
A real server was built by the workspace test command.
- `scripts/smoke.sh` confirmed boot, auth, readiness, event/telemetry
  replay, latest/nearby and graceful SIGTERM.
- Extended `scripts/traffic-smoke.sh` prepared the synthetic graph, started
  the native backend, ingested synthetic vehicle fixes via HTTP and
  published a traffic generation from its separate operator CLI.
  Before publication the ETA API used explicit static fallback; afterward
  it returned current traffic-based ETA with approximately 20–21 seconds
  for the synthetic partial-road segment and a continuously pinned
  two-leg ride. Verified read-only credential, unknown/old graph,
  unauthorized requests, cross-tenant vehicle refusal, stale fix refusal,
  no road route, missing tenant traffic fallback and private no-store.
- Formatting, strict `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, and all-features Cargo Deny 0.22.3 advisories, bans, licenses
  and sources checks succeeded. Existing informational dependency/policy
  warnings remain.

## Limits
The example graph and GPS probes are invented, not a real Saudi operator
deployment. There is no measured prediction error, live commercial fleet
coverage, historical or time-of-day forecasting, calibrated uncertainty,
operator permission, release-image performance test or million-user
benchmark. The original CLI and Route Matrix retain static time estimates.
A current-speed generation is frozen across the entire ETA and both ride
legs; dwell is explicitly caller-provided (default zero). No dispatch,
trip lifecycle, fare or availability determination is implied.
