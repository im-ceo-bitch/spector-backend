# Block 12 delivery validation

Verified on the development execution environment with Rust 1.100.1 and
PostgreSQL 17.12. These checks are functional checks, not load benchmarks.

- The five new lifecycle tests passed (native rustc test binary using the
  Cargo-built locked dependencies), including the 1,000 reproducible
  virtual-time traces. This exercises the actual Rust domain and fleet code.
- Ten existing ETA and map-delivery tests passed, using Cargo-built binaries.
- PostgreSQL: migrations 0001–0005 applied to a fresh database; the schema
  rejected invalid assignment and duplicate environment identities.
- On a separate disposable PostgreSQL instance, two concurrent transactions
  attempting the same active supply claim resulted in exactly one committed
  claim. The competing claim failed with a unique constraint violation. After
  releasing the claim a different trip successfully claimed the same supply.
  This test verified the SQL schema, not the complete Rust repository adapter.
- Dependency audit passed (advisories, bans, licenses, sources).
  No external Cargo package name/version/source/checksum changed from block 11.
- The archive retains all prior archive paths; database migrations 0001–0004
  are not edited. Rust formatting and smoke shell syntax are checked.

## Outstanding verification

A clean full-workspace Rust build and test run was initiated but was not
completed at the time of packaging. Full Rust PostgreSQL integration tests,
HTTP smoke and Clippy are therefore not certified by the checks above.
Run the following on a disposable test PostgreSQL database before promoting
this update. Never point these tests at a customer's database.

```sh
cargo fmt --all -- --check
cargo test --workspace --locked
# TEST_DATABASE_URL must point to a disposable database.
cargo test --workspace --locked -- --include-ignored
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo deny check
```

See the CI workflow and scripts/trip-smoke.sh for the authenticated
end-to-end contract check. MacBook deployment and genuine capacity
benchmarks have not been executed by this delivery.

## Subsequent validation during Block 13
The Block 12 full Rust workspace test run finished with 86 passing tests,
including ignored tests using real PostgreSQL. Executable startup, traffic,
fleet and trip HTTP smoke scripts passed. Prior packaging status above is
retained for traceability.
