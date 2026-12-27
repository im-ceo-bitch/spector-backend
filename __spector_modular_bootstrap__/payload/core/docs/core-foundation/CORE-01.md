# CORE-01 — Unified Contracts & Runtime Foundation

Cumulative overlay for the accepted Block 20 baseline; implements the first stage of Spector Mobility Core Master Development Plan 1.0. Existing deployments, graph/routing algorithms, tariff calculations, PostgreSQL migrations and mobile contract remain intact. This stage is a compatibility and correctness foundation, not a claim of improved marketplace performance.

## What is implemented

* `spector_core::contracts` — version 1, transport-neutral, Serde types. Strict, canonical lowercase SHA-256 identities; contract schema and policy identity are separate; explicit graph pin; timestamp validity in UTC milliseconds; half-open traffic validity interval `[as_of_ms, expires_at_ms)`; absent, not-yet-valid, expired and fresh traffic are distinct. Reject mismatched graph/policy or inconsistent traffic evidence. A digest is an identity, not an authenticity assertion.
* Existing `spector_dispatch::rank` consumes and validates the original engine's `PickupBatch` via this shared contract, before it ranks candidates. Fleet-probe or mixed ETA requires fresh traffic; static estimates can stand without a traffic snapshot. Invalid metadata or non-finite/negative route distances fail closed. No fallback to fabricated travel durations. The existing dispatch, allocation and storage interfaces are retained.
* Authenticated operator-only `GET /v1/contracts` returns `ContractManifest`; discover via `unified_contracts_rest_v1` in operator `GET /v1/info`. No passenger, metrics or public endpoint; no new gRPC method. No secrets, no tenant data, and no readiness claim. `graph_sha256: null` is honest when no graph has been configured. A configured graph hash says nothing about map coverage or quality.
* `ExperimentInput` defines sandbox provenance: synthetic or declared operator replay, scenario and realized workload hashes, assumed matrix or pinned graph. `require_comparable` rejects different inputs before comparing strategy results. Policy identity is independent from inputs; policy versions are to be included in the strategy result. This foundation is a shared library contract and test fixture; the separate Hub branch has not yet migrated its simulation reports or policy selection to it.
* Existing versions of Rust, Serde, thiserror, Axum, SQLx, Tokio and dependency lock remain unchanged; no new native dependencies or duplicated routing/runtime stack.

## Integration contract and ownership

| Owner | Responsibility | Boundary |
|---|---|---|
| Maps | map release/graph, geocoding, routing/matrix, traffic and ETA | Native Map types, graph SHA-256, ETA policy/schema and snapshot window; emit coherent `PickupBatch` |
| Core | fleet, trip, dispatch, pricing, demand, mobility, enterprise, shared policy | Runtime dispatch validates shared contract; source clock and state transitions must remain explicit |
| Hub / Lab | workloads, execution, comparison, reports, separate web UI | Use `ExperimentInput` and identical Core policies; don't implement a second runtime dispatcher |
| Integration (Core coordinating after all ZIPs supplied) | workspace manifests/lock, API, server, config, storage, migrations, workflows | Changes require merged baseline and full test run, not independent overwrites |

Canonical convention: structured coordinates `{lon,lat}` or lon/lat order in arrays; distance meters, duration seconds, UTC timestamps in integer Unix milliseconds, business timezone Asia/Riyadh, currency SAR integer halalas, unknown = null or explicit missing/unreachable, never zero as a fake estimate. Existing native DTOs (UUID and tenant-scoped IDs, fleet events, fare quote, trip, routing) remain authoritative, not replaced with duplicate types. Additional canonical lifecycle events and unified executable policies expand in CORE-02 onward. Examples in `examples/core-contracts/` use intentionally synthetic identities; they are not real release manifests.

### Handoff Maps
* Continue owning route costs, route/matrix and ETA. For the pinned release, validate actual digest, not a label. The current policy is `saudi-eta-frozen-current-v1`, schema 1. A change to policy or ETA context must be jointly integrated with Core; the current dispatcher rejects unapproved policy/version.
* Traffic age belongs to the actual evaluation time and snapshot generation, not the receipt time. Keep graph digest consistent through route requests, ETA and snapshot. Expiry is exclusive. Do not claim live traffic from static data or stale probes.
* Use the shared contract rather than duplicating identities. Existing map pack and manifest are not changed and country-wide coverage is not claimed.

### Handoff Hub/Lab
* The existing simulation `Report` includes `scenario_sha256`, `workload_sha256`, `runtime_mode`, `synthetic` and `route_evidence`. Convert its `Assumed` into `AssumedMatrix` with no graph hash; `PinnedGraphCentroids` into `PinnedGraph` with the verified graph digest. Preserve the centroid limitation in reports. Current synthetic runs use `Synthetic`; future `OperatorReplay` is only a declared provenance label, not permission/verification of real data. Do not mislabel existing reports or fill unknown hashes.
* Require `ExperimentInput::require_comparable` on paired work, and record exact versioned baseline/challenger policy identities and assumptions. The scenario hash must bind all comparison-relevant inputs (clock, fleet, geography, tariff and cost assumptions), workload hash the realized arrivals. No accidental comparison with different seeds, arrivals, routes or source classes. Contract identity does not establish quality or statistically significant uplift.
* No modification of Hub's source in this overlay. A later joint integration must validate that the actual same policy implementation executes in both runtime and sandbox, not just matching labels.

### Saudi pilot acceptance targets (not measured scale claims)
Riyadh/RUH synthetic first; Jeddah/JED, Makkah and Madinah after verified Maps QA/authorized partner inputs. Logical arrival scenarios: 1k, 10k, 100k, 1m, bounded by available resources; report separately from real HTTP RPS, concurrent clients, runtime and hardware. Measure fulfilled/accepted/completed demand, pickup and assignment latency percentiles, empty mileage, utilization, queue waits/cancels, and contribution under explicit costs. Expose uncertainty and degradation. No claimed uplift vs Uber or production SLA until verified at later gates.

## Cumulative delivery / migration coordination

Original archives (SHA-256, not fabricated Git revisions):
* `spector-backend-main 2.zip`: `73352153d642e7225645bcda0a6313cd82d1e1506de7af827d3a29a1fcc6668f`
* `kepler-spector-main 2.zip`: `4a6dd81d17bbdd30909043eca467aed9fef706ab13eb8211ec88a155c8fc42b6`

`core01-overlay.json` lists every overlay payload path and original/result content hash. Baseline SQL migration registry 0001–0012 is immutable. CORE-01 introduces **zero** new migrations; allocate 0013+ only at merged baseline, before parallel branches alter storage. No changes to Cargo.toml/lock, toolchain, GitHub Actions, Mac deployment scripts, or iOS. Existing backend Apply workflow accepts ZIP name `spector-backend-update-*.zip` and applies root-relative files, but does not check this new manifest automatically. A shared file modified after baseline (not identical to the new result) is a conflict, not permission to overwrite. Never apply independently generated cumulative ZIPs blindly.

Preflight from the current backend checkout, using the trusted copy of the checker in the ZIP:

```bash
unzip -p /path/to/spector-backend-update-core-01-cumulative.zip scripts/core01-overlay-guard.py > /tmp/core01-overlay-guard.py
python3 /tmp/core01-overlay-guard.py --root . --archive /path/to/spector-backend-update-core-01-cumulative.zip
```

Run on clean updated main before upload, including any other Maps/Hub overlays. STOP on a mismatch; coordinate a merge. If clean, commit/upload only the ZIP as usual; after Apply has completed, pull and repeat with `--applied`. The guard is read-only and checks path traversal, duplicate/case collisions within the ZIP, content digests, protected paths, original/result paths and the existing migration registry. It is not an archive signature or a replacement for integration testing. An unrelated branch change can still interact semantically even if there is no file collision.

## Runtime, verification and rollout

From verified checkout:
```bash
bash scripts/core01-verify.sh
# Optional: set TEST_DATABASE_URL to an isolated, disposable local PG17 test database first.
bash scripts/core01-verify.sh --disposable-postgres
cargo +1.100.1 build --locked -p spector-server -p spector-map-data -p spector-road-graph
python3 scripts/core01-contract-smoke.py
```

CI retains existing `.github/workflows/deploy-spector-backend.yml` pinned build/Clippy/test, PG17 service and HTTP smoke steps. GitHub can be run verify-only, without Mac deployment. The new smoke is a separately runnable verification step, not yet added to the existing CI YAML. See `CORE-01-VALIDATION.md` for executed evidence and limitations.

MacBook Intel 8 GB: follow `docs/MACBOOK_SANDBOX.md`, `docs/HYBRID_INFRASTRUCTURE.md` and existing native deploy workflow. Install the pinned toolchain and native PostgreSQL 17 as documented, use dedicated local sandbox database/credentials (not production, not GitHub DATABASE_URL secret), use 2 build jobs; verify actual memory/thermal constraints before larger scenarios. Use independent sandbox settings under private local runtime config. Public HTTPS Tunnel may map only to sanctioned passenger origin; do not publish operator API, gRPC, database or observability port. Core manifest is queried locally or via separately authorized operator networks. No account, tunnel, public endpoint, paid service or real customer data changed.

This stage passes G1 contract/build on tested source. The updated Mac release, native iOS build/device acceptance, other branch integration, external operator data/permission and mutually approved live SLA remain distinct gates. Do not present local synthetic tests as real Saudi rides or production certification.
