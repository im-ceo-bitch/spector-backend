# Validation record — CORE-07.1

Validated locally on Linux x86_64, exact workspace Rust 1.100.1, PostgreSQL
17.12 and the repository's directed Saudi-coordinate synthetic fixture.
- Workspace locked tests: 168 passed, 0 failed, 20 PostgreSQL-dependent tests
  intentionally ignored in the normal run; separate actual PostgreSQL run:
  20 passed, 0 failed. The previous CORE-07 normal test count was 161.
- Seven new focused unit tests: one shared car/two markets, maximum cardinality
  before ETA, horizon boundary, unresolved route evidence, protected airport
  pool, seats/wheelchair/prior-driver eligibility, stale and duplicate
  observations, censoring/route budgets, recheck of unmatched supply and
  changed demand. No raw identifiers serialized.
- Cargo fmt all check, Clippy workspace all targets with warnings denied and
  locked native server/map-data/road-graph build passed. No dependency or SQL
  migration changes.
- Actual native HTTP/PostgreSQL graph-backed CORE-07.1 smoke passed on a fresh
  disposable sandbox: one compatible free car reachable by two ordinary
  zones, two eligible open pickups and one ineligible 6-passenger wheelchair
  request; 5-minute union physical supply 1, concurrent exclusive matches 1,
  model residual 2; three route cells evaluated (two actual pickups, one approved
  probe). Separate street-hail-claimed car excluded. Other tenant/class
  excluded. Verified read-only authentication, no-store, graph pin, static
  fallback provenance, observed arrivals, expiry, no raw IDs, no assignment
  mutation, later canonical assignment removes supply, airport policy excludes
  protected demand from ordinary allocation. No real taxi demand.
- During work, a DB server started in a separate command scope was not reachable.
  Repeated with PostgreSQL and test runners in the same scope; all final DB
  tests and native smoke succeeded. Clippy identified a complex tuple projection;
  replaced with named FromRow and repeated build/tests.
- New source changes do not intersect the exact saved Maps-06 and Lab-06
  archives. Inherited overlapping paths still require coordinated merge.
  Cumulative/delta guards include path and digest validation; the regression
  script verifies baseline/prior/merged and rejects conflict/tamper/traversal
  or workflow overwrites. This is path compatibility, not combined runtime
  assurance.

Not verified: real Saudi road-dependent pickup accuracy, operator live demand
or offline street hail coverage, current airport geofences, representative
high-density throughput on MacBook or customer infrastructure, production
deployment, real price elasticity, driver response, or actual iOS integration.
Bounds and null semantics in CORE-07.1.md deliberately prevent false
full-market claims. No automatic price or vehicle mutation.
