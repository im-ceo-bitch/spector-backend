# Block 17 validation

Native Linux Rust 1.100.1; real PostgreSQL 17.12 on isolated disposable
databases. Synthetic Saudi data only. No actual partner or passenger data.

| Verification | Result |
|---|---|
| Full workspace including ignored disposable PostgreSQL tests | 124 passed, 0 failed |
| Enterprise pure domain tests (scopes, token format, opaque IDs, bounds, Saudi operating envelope, cancel action) | 6 passed |
| Dedicated PostgreSQL assertions (tenant isolation, owned intake, credential CAS/revocation, replay, exact ACK, rollback, concurrent commit order, latest cursor) | 2 passed |
| Nine native-server HTTP scenarios (core, traffic/ETA, fleet, trip, dispatch, pricing, demand, mobility, enterprise) | passed |
| Enterprise HTTP auth, idempotent order import, filtered event delivery, exact ACK, rotation, revocation and canonical projection | passed |
| Pricing and mobility HTTP scenarios additionally assert enterprise feed projections | passed |
| Actual native Block 16 binary -> Block 17 on the same disposable DB, initial snapshot, latest cursor, new deltas, pending delivery replay after native restart | passed |
| Separate disposable production-mode marker: enterprise production label and mobility policy source gating; sandbox startup rejected | passed |
| Formatting / workspace Clippy with warnings denied | passed |
| cargo-deny offline (cached advisories), bans, licenses, sources | passed |
| External dependency name, version, source, checksum versus 13–16 archive | 485 unchanged |

Reproduce full suite with `TEST_DATABASE_URL` referencing a disposable
database: `cargo test --workspace --locked -- --include-ignored`.
Build the native server, run `bash scripts/enterprise-smoke.sh` with that
same disposable DB. For upgrade tests, use **new empty** dedicated
`TEST_UPGRADE_DATABASE_URL`, trusted native Block 16 binary via
`SPECTOR_PREVIOUS_BINARY`, then `bash scripts/enterprise-upgrade-smoke.sh`.
For production-mode boundary trial use **new empty** disposable
`TEST_PRODUCTION_DATABASE_URL` and `bash scripts/mobility-mode-smoke.sh`.
Do not run tests on any real production or user DB.

These are functional and transactional checks, not the million-user
benchmark. Per-tenant event sequencing and retention growth require
measurement; no live external government/airport integration, production
data approval, certified Saudi compliance or commercial performance
guarantee is represented.
