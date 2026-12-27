# Spector Modular Development Standard 2.0
27 December 2026 · one Rust workspace · permanent workflows unchanged

## Directory responsibilities
| Owner | May modify | Scope |
| --- | --- | --- |
| Core | core/** | Demand, dispatch, fleet, trip, enterprise, pricing, mobility, domain tests/docs |
| Maps | maps/** | Data, graph, routing, matrix, geocoding, ETA, map delivery, traffic, telemetry, regional tools/tests/docs |
| Labs | labs/** | Simulation, separate laboratory backend and schema, Mobility Lab web, experiments, synthetic scenarios |
| Integration | crates/**, platform/** and all remaining root files | Shared API/server/storage/config/mobile/contracts, migrations, workspace and lockfile, cross-domain CI and smoke tests |

The six shared Rust crates intentionally stay under `crates/`. The existing deploy workflow directly checks server and storage paths. Do not move them or create duplicate copies. All 24 packages use one Cargo workspace. Stable Rust package names and API contracts continue to exist. The permanent root overlay leaves retired copies in old locations; see platform/contracts/legacy-inactive.json. Only the explicit Cargo workspace members and owner directories are authoritative. Never change, run, import or package the legacy copies.

## Release discipline
1. Start from the latest accepted snapshot of main; commit an exact local baseline before changing anything. Do not reuse legacy cumulative ZIPs.
2. Edit only your owner directory. Read/use another domain's APIs but do not write its files. Any shared change (including Cargo.toml at root, Cargo.lock, DB migration, cross-domain API, new workspace member or dependency requiring lockfile) requires a separate reviewed integration Git PR.
3. Run fmt, locked clippy, locked tests using Rust 1.100.1. On Labs run Node checks and marketplace ablation tests.
4. Produce an ordinary root-relative owner overlay through the trusted packer:
   `python3 platform/tools/modular_update.py pack --owner labs --base BASE_SHA --out ../spector-backend-update-labs-m02.zip`
   Replace owner and block as appropriate. The root manifest is intentionally ignored by the existing extraction workflow. Only files inside the owner directory are payloads. Deletions/renames requiring removals are rejected and must go through a reviewed Git PR. An owner ZIP must never carry YAML, root configuration, another owner's files, or legacy nested archives.
5. BEFORE uploading, use a fresh latest checkout of main:
   `python3 platform/tools/modular_update.py preflight --root /path/to/latest/checkout /path/to/owner-update.zip`
   It checks before/after hashes, path ownership and payload. Upload only one verified owner archive at a time; wait for both Apply and Deploy/CI, then take a new snapshot. Neither permanent workflow automatically calls this preflight. Skipping it eliminates the conflict guarantee; do not bypass it. The existing extractor supports overlay only, and commits before deployment verification; test before upload.
6. If any owner path changed in main since the base, stop and programmatically merge/rebase against current source. No force push. Shared changes, dependency changes, renames/deletions and architecture updates use reviewed Git PRs, not ordinary update ZIPs.

## Test data boundary
Use a sandbox/disposable PostgreSQL database for backend tests. For Lab, real graph and isolated database tests are explicitly opt-in; default workspace CI must not attempt to load absent private artifacts. They are not counted as passing when not run. Commands:
- `SPECTOR_LAB_TEST_GRAPH_FILE=/absolute/pinned/graph cargo test --locked -p spector-lab --features external-graph-tests actual_graph_and_spatial_policy_repeat -- --ignored`
- `SPECTOR_LAB_TEST_DATABASE_URL=... cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle -- --ignored --test-threads=1`
  Only use an empty disposable DB named spector_lab_test. Never point at an operator DB.
- `(cd labs/spector-mobility-lab && npm run check)`
- `cargo test --locked -p spector-simulation --example marketplace_price_ablation`

Sandbox results are synthetic, not operational KPIs. Use Core contracts; no duplicate pricing or dispatch. International Maps supports regional configurations, KSA/GCC priority, Tashkent for field validation.

No automatic switch to production. Existing MacBook + Cloudflare YAML are unchanged. Preserve credentials, history, runtime configuration and source artifacts.
