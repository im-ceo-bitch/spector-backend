# CORE-06 validation record

## Verified on the local Linux x86_64 build runner
- `cargo fmt --all -- --check`, workspace Clippy and locked offline native workspace build: passed.
- Workspace tests: 155 passed, 0 failed; 20 database-dependent tests were ignored in the ordinary run.
- Separate PostgreSQL integration run: all 20 ignored tests passed.
- Three real HTTP/PostgreSQL/native directed graph fixture variants: fresh database, upgrade from the CORE-05 binary/schema 16 to schema 17 preserving the earlier coverage receipt, and restricted production-mode runtime DB role. All passed. Production-mode testing used synthetic fixture data and a local isolated database, not a Saudi production deployment.
- Ten existing HTTP smoke suites passed: demand, dispatch, mobility, mobile, trip, enterprise, traffic, pricing, simulation, reliability.
- The fixture intentionally contrasts a stable synthetic demand pattern with an outlier; selected robust median has zero held-out MAE vs 19 requests for the baseline on this contrived cohort (8 comparable cells). This is not market forecast accuracy. Separate validation/holdout, selection gate, missing data, served-only exclusion, disjoint complete offline records, tenant/auth/mode/version/graph pin, privacy-reduced OD, route costs, no-route, pending backlog, busy/street/airport exclusions were exercised.
- In the synthetic directed graph scenario, the existing ETA route engine and actual free vehicle fixes produce two advisory moves reducing modeled point deficit from five to three. No ride revenues, extra trips or actual relocations are implied. No trip or assignment written.
- The final implementation additionally protects zones with pending unassigned orders and rechecks the pending census after route computation.
- Separate exact versions of Maps-04 and Lab-04 were merged with CORE-06 in a test checkout, using three-way merges on the two inherited shared files, `crates/spector-server/src/main.rs` and `Cargo.lock`. Combined locked offline workspace check (all targets) passed. Combined runtime, iOS and deployment tests have not been conducted. A separate narrowly scoped merge archive supplies the coordinated shared files for these exact versions only; never apply it over newer revisions without reconciliation.

## Release procedure and remaining evidence
Run the read-only guard shipped with this overlay **before** upload (extract its trusted script to a separate location):
```sh
python3 core06-overlay-guard.py --root /path/to/spector-backend --archive spector-backend-update-core-06-cumulative.zip
```
Then verify with `--applied`. If the guard reports another branch modified the same path, stop and reconcile in a staging checkout, not by overwriting live main. The standard archive is cumulative for CORE-01 through CORE-06, not Maps or Lab. No workflow silently invokes the guard. Migrations require backups and an explicit DBA rollout; use restricted runtime grants after migration. The separate three-branch merge archive is a coordinated release aid, not a substitute for collision checks or a complete backend.

Real Saudi intake, off-platform request counts, approved staging/restricted geometry, approved policy & cost assumptions, live graph and operator fleet are required for an operational pilot. No official Ramadan/Hajj/holiday calendar, live traffic extrapolation, true historical availability replay, actual commercial uplift, MacBook capacity or million-user throughput has been validated. No automated reposition commands. CORE-06 is an offline-tested engineering deliverable; enterprise pilot acceptance is still outstanding.
