# LAB-M01 — Marketplace plan / reproducible baseline foundation

**Status:** source foundation; not a completed marketplace engine or a released web feature. Rust compilation and execution are required on the existing repository CI before considering this block passed.

## Why the architecture expands

See [Master Development Plan 2.0](MASTER-PLAN-2.0.md). LAB-01–06 retain their report contracts and meanings. M01–05 introduce an economic feedback loop in Lab, driven exclusively by versioned Mobility Core contracts. CORE-07's tariff multiplier is a fixed approved property; neither an automatic pricing policy nor a driver-incentive policy is implemented by pretending that property is live surge. Scoped v2 pricing requires route evidence; legacy simulations continue to reject scoped terms rather than bypass the checks.

## Executable-source experiment

`crates/spector-simulation/examples/marketplace_price_ablation.rs` is an isolated Rust CLI example using the existing `run_twin`, `parity_cases`, canonical Core pricing through the twin, and LAB-06 `CommercialPolicy::value`. There is no live endpoint, new fare formula, pricing optimizer, or new service. The fixture is a **synthetic** eight-hour Riyadh assumed-matrix scenario (RUH and city zones), 86 initial vehicles, 950 exogenous requests per seed, seeds 520–524; neutral 1.00 vs fixed 1.25. Both dispatch policies are tested within each price factor. This is 20 intended trajectories and 19,000 logical trajectory-visits (not users, not a measured performance result). The factor and VAT/cost inputs are synthetic examples, not Saudi tariff approvals.

From the assembled checkout, after the merge and CI gates below:

```sh
cargo check --locked -p spector-simulation --example marketplace_price_ablation
cargo test --locked -p spector-simulation --example marketplace_price_ablation
SPECTOR_LAB_SOURCE_SHA="$(git rev-parse HEAD)" cargo run --locked --release -p spector-simulation --example marketplace_price_ablation > marketplace-ablation.json
```

Use a clean committed checkout for defensible provenance; the declared source revision is optional compile-time metadata, not independently verified by the example. The report hashes inputs and outputs, records each paired seed, calls the real dispatch parity fixture, verifies fixed requests/OD and identical physical outcomes for each dispatch policy, and publishes signed fixed-minus-static deltas. Full report hash excludes the hash field itself. Tests require deterministic results and refuse an out-of-cap multiplier. It explicitly emits null for driver net per online hour and market recovery, and marks both RULE (true dynamic) and SPECTOR MARKETPLACE as blocked. Existing Spector dispatch is not the new Spector Marketplace policy. Physical invariance here is a **negative control** of the old open-loop model; it says nothing about real customer elasticity. Existing street fare is a legacy synthetic proxy, not a street meter model.

## Cumulative overlay installation (only reviewed bases)

This archive contains the cumulative LAB-01–06 paths plus the M01 foundation. It is not a full repository or replacement for Core/Maps. In a clean staging branch of the supplied `spector-backend-main 2` snapshot, apply the existing CORE-07 and MAPS-06 cumulative archives, then this archive at repository root. Review overwrites first; do not apply these known-snapshot files over an unknown later revision. Four known overlaps are documented in `lab-m01-integration/merge.json` and eight reviewable patches. The archive already contains the merged simulation model; three other shared paths are integrated by the provided exact-hash helper.

```sh
python3 scripts/labm01-merge-upstream.py
# Review named source sides and patches; apply only with known inputs:
python3 scripts/labm01-merge-upstream.py --apply
cargo test --locked -p spector-simulation -p spector-pricing -p spector-dispatch -p spector-lab
cargo check --locked --workspace --all-targets
(cd spector-mobility-lab && npm run check)
```

The first (dry-run) invocation returns code 2 if merges are pending. The helper refuses an unknown/missing source state before writes; it is idempotent on exactly merged sources. Do not use the older LAB05/06 merge helpers on already merged M01 paths. The lock was joined from the known MAPS-06 lock and existing LAB dependencies; Cargo resolution must still pass with `--locked`. If it fails, inspect dependencies rather than silently discarding the lock. The existing web site and deployment are unchanged. Do not deploy this as a new marketplace feature.

## Validation carried out on 26 December 2026

- Reassembled base + CORE-07 + MAPS-06 + LAB overlay in a separate local directory. Verified all four merged SHA-256 values; merge helper is idempotent. Tested exact CORE/MAPS sides, mixed input, and rejection of unknown inputs without writes.
- Verified Cargo.lock TOML parses; the difference from MAPS-06 is the existing `spector-lab` package only (no removed or substituted packages). This is a structural check, not dependency resolution.
- Ran existing web `npm run check` on the assembled repository: **17 passed, 0 failed, 0 skipped** (includes archived LAB-05 and LAB-06 report/receipt contract regression). These are historical evidence fixtures, not new simulations. Shell syntax check on merged mobile smoke script passed.
- Verified new scenario JSON structure, phase count/total time/request/fleet arithmetic and tariff period. Reviewed new source against merged Core and twin types.
- This execution environment does not contain cargo/rustc. **New Rust example, deterministic tests, workspace build, actual report generation and CI have not run.** No new numerical KPI result is claimed. Full M01 acceptance remains open; M02–M05 are planned.

## Next gate

Agree on actual Core versioned marketplace policy/price quote contract and route evidence adapter; execute the Rust checks. LAB-M02 then implements latent opportunity tape and policy-independent passenger response. The full three-arm protocol, dynamic supply and recovery are reserved for M02–M05, not simulated as completed by this CLI.
