# Block 20 validation evidence — 25 December 2026

All tests below executed in the development **Linux x86_64** sandbox with
Rust 1.100.1 and disposable PostgreSQL 17.12. No customer's remote production
DB, credentials or infrastructure were accessed. Nothing deployed to the
user's MacBook or Cloudflare; no iOS build. Cargo.lock unchanged.

| Check | Evidence |
|---|---|
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | pass |
| `cargo test --workspace --locked` | 127 passed, 0 failed; 16 DB tests ignored |
| `cargo test --workspace --locked -- --ignored` | 16 passed, 0 failed against PostgreSQL |
| `scripts/smoke.sh` | core Sandbox API pass |
| `scripts/mobile-smoke.sh` | passenger pairing, map, route, quote, dispatch, cancellation and replay pass |
| `scripts/reliability-smoke.sh` | actual HTTP read benchmark, observation and SIGTERM pass |
| `scripts/mobility-mode-smoke.sh` | explicit production migration; restricted serving role; synthetic policy rejected, operator-attested policy & enterprise connector/feed accepted; Sandbox routes rejected |
| Production automatic migration, privileged serving role, Sandbox config | startup refused |
| Request auth duplicate HTTP/gRPC metadata | refused in test |
| Private response cache headers | verified on HTTP success and error |
| Digest registry, credential scope and digest-as-token | tested, digest cannot authenticate |
| Production connection URI policy | tested using SQLx parser: remote verify-full accepted as policy; require/verify-ca/disable rejected, host override detected |
| Deliberately incorrect expected graph hash | actual server startup refused using synthetic Riyadh graph |
| Deliberately modified SQLx migration checksum in an isolated restored DB | actual server startup refused |
| Database runtime identity mismatch | actual migration command refused before modifying a production-marked database |
| Credentials helper and archive verifier fixture | passed; duplicate destination refused, modified member rejected |

### Actual role privilege check

For a new dedicated production DB with the installed grants:
`spector_runtime` could INSERT business events, but could not UPDATE the
runtime identity, INSERT migration rows, CREATE in public schema or SELECT
mobile Sandbox booking data. Production API tests exercised the restricted role,
including fare/mobility policy and enterprise feed-trigger writes.

### Actual backup and restore drill

A test production-marked database was backed up to a private PostgreSQL custom
archive (99,829 bytes). Restored into an independent new empty database using
a single transaction, with a SHA-256 check. Verified:

- Production runtime marker preserved.
- All 12 SQLx migration records preserved.
- 1 test mobility policy and 1 enterprise connector preserved.
- A second restore over the already populated target was refused.
- Subsequently deliberately corrupted migration checksum only in the disposable
  restore DB; startup refused.

The disposable database archive is not included in the source delivery.

### Boundaries of validation

The source workspace compiles and tested using development binaries. Native
binary-only release builder and checksum verifier are included; the verifier
was exercised on a small allowlisted fixture including a tampered member.
A clean optimized native package build (especially Intel macOS) and its
hardware-specific performance measurements have **not been run in this block**.
Previous Block 19 measurements are offline synthetic/short Linux HTTP tests,
not live production capacities. The updated CI workflow is a reference when
the repository's extraction workflow protects workflow paths; it was not
installed remotely. Supply-chain/license review, actual regional map and
operator approval, production TLS/ingress configuration, independently scoped
security testing, backup encryption/PITR and partner acceptance remain
deployment gates. No guarantee of universal security, legal compliance or
a million simultaneous users is made.
