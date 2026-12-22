# Block 01 validation report

Environment: Rust 1.100.1, Cargo 1.100.1; local PostgreSQL 17.12;
cargo-deny 0.22.3. Source-only delivery, repository not deployed.

| Check | Result |
|---|---|
| Workspace compilation and unit tests | PASS — 5 tests |
| Live PostgreSQL integration | PASS — 2 integration tests |
| Executable smoke test | PASS — real HTTP server, readiness, 401, append 201, replay 200, SIGTERM |
| Rust formatting | PASS |
| Clippy (workspace, all targets, warnings as errors) | PASS |
| Supply-chain audit | PASS — advisories, bans, licenses, sources |

The database integration test uses 24 concurrent identical append attempts,
20 concurrent distinct events, a conflicting retry, an independent tenant,
pagination and reconnect persistence. The cross-transport test exercises actual
gRPC network calls against the same store as the in-process REST router, verifies
scope and tenant separation, duplicate handling and public readiness. A separate
smoke test starts the real server executable and tests HTTP over TCP.

The first dependency audit flagged the unmaintained chrono library. Replaced it
with time, regenerated Cargo.lock and reran the audit without ignoring the
advisory. Multiple dependency versions are reported as warnings (including
Axum used by Tonic); no audit findings were suppressed. Root certificate data
from webpki-roots is explicitly allowed under CDLA-Permissive-2.0.

The generated Tonic module has a narrowly scoped result_large_err lint allowance
for the required tonic::Status return type; no global warning suppression is used.

CI is configured to build a release binary, run Clippy with warnings-as-errors,
and repeat integration and supply-chain checks. Release optimization, Docker
image build, cloud deployment, nationwide traffic, and million-user tests
are not claimed by this local verification.
