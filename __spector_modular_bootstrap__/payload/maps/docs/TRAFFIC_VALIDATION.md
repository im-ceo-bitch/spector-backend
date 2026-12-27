# Block 09 validation

Before editing, all 131 entries from the previous cumulative archive were
compared byte-for-byte with the local source. Every prior path is retained.
The external package name/version/source/checksum sets in Cargo.lock are
unchanged; the new Rust engine is internal to the workspace.

Toolchain: Rust 1.100.1. Database: disposable local PostgreSQL 17.12.
No production infrastructure, actual fleet data or personal data was used.

## Automated tests

`cargo test --workspace --locked --offline -- --include-ignored` completed:
**65 passed, 0 failed, 0 ignored**. This includes the previous 58 tests and
seven new substantive tests:

- Six traffic domain tests: deterministic median-of-medians with unequal
  reporting frequency; minimum distinct-vehicle support; directed speed
  and wrong-way rejection; bridge/intersection and multi-edge ambiguity;
  rejected/duplicate-time/delayed/jittery fixes; graph fingerprint, fallback,
  freshness/future windows, capped cost, query and input bounds.
- Real PostgreSQL test: 0003 migration, tenant and receive-time filtering,
  isolation of same vehicle UUIDs; actual GPS ingestion and derived
  publication; suppression of two-vehicle support; one-generation read,
  graph isolation, metadata-only query, empty-snapshot clearing, rejected
  replay/rollback and concurrent publishers converging to the newer cut.

`cargo fmt --all -- --check` and
`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`
succeeded, as did the Cargo Deny 0.22.3
all-features advisories, bans, licenses and sources checks. Informational
duplicate dependency-version/policy warnings remain from earlier blocks.

## Executable smoke

Native debug server build completed. `scripts/smoke.sh` passed existing
boot, health, auth, event/telemetry replay, latest/nearby and SIGTERM.
`scripts/traffic-smoke.sh` built a fresh invented graph, started the actual
backend with the graph enabled, ingested three vehicle batches over
loopback HTTP, executed the separate operator command and immediately
queried observed and fallback directional edge costs without restarting
the service. Missing credentials, tenant isolation, no-store, graph-hash
mismatch, duplicate/invalid IDs and graceful shutdown were verified.

## Limits

Functional checks use the invented Saudi-area road graph and synthetic
GPS. These do not establish commercial-quality map matching, national
coverage, real taxi fleet accuracy, legally valid road access, proof of
driver identity or a claim of million-user capacity. No live provider,
Saudi taxi customer integration, field trial or production deployment
was performed. The engine deliberately withholds uncertain or stale data.
The existing route and matrix engines still use the static cost model;
Block 10 will consume the proven graph-bound traffic contract.
