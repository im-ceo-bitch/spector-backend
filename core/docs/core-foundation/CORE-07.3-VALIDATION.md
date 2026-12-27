# CORE-07.3 validation — 2026-12-27

## Conditional source baseline and release status

No fresh post-CORE-07.2 main archive was provided; GitHub read access was
unavailable (connector not signed in). This block was developed from a
verified reconstruction of the last supplied Modular 2.0 main with the
previous verified Core owner overlay applied:

- supplied `spector-backend-main 3(1).zip`, 834 files, SHA-256
  `8e45710049c715c3d3b328789d8c222fb1aa90f5b716fa5f7c563cfe97af26dc`;
- `spector-backend-update-core-07.2.zip`, SHA-256
  `75350661ec8d08e274106a4ce497c8ae6f63bf8b85071b363b4ea64886d6bf1a`;
- exact 841-file local Git baseline
  `9f463978256db083180c9ded5e7ab326dd69c723`.
  This is NOT a verified remote commit or assertion that remote CORE-07.2
  Apply/Deploy/CI passed. No shared proposed 07.2 API patch was part of
  this owner baseline. No new cumulative archive.

Owner only: all actual overlay payloads within `core/**`. No root
Cargo/lock, shared API or storage, Maps/Lab, CI or operations file
modification. The proposed central patch is a review artifact under Core
documentation. Existing pricing, fare, quote/settlement and other
packages remain in place.

**Do not upload before accepted CORE-07.2 and a fresh actual main
preflight.** The local reconstruction preflight proves this known
baseline only, not compatibility with a changed remote branch. If actual
preflight conflicts, stop and rebase from fresh main; do not bypass
the owner/hash guard. After apply wait for CI/deploy before the next block.

## Owner workspace

Rust 1.100.1, locked cached dependencies in offline mode.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline -- --nocapture
```

All commands passed. **284 tests passed, 0 failed, 20 ignored** across
89 suite summaries (including empty doc tests). Of these, **16 new
CORE-07.3 tests** passed, all 17 previous dynamic pricing tests and
12 existing pricing integration tests passed. The 20 ignored tests
require disposable real PostgreSQL; no such DB was available. No actual
Saudi operator data, network load, geographic accuracy or production
price/incentive field trials were performed.

Coverage:
- price-only driver response; separately costed, profitable completion
  incentive; no change to rider fare or supplier share;
- exact empty balance can use neutral price and independently validated
  supply proof; conservative pending backlog reserve;
- no profitable/unresponsive demand, no subsidy for surplus or
  low incremental demand; no extrapolation, conservative interpolation;
- discount reduces modeled driver response; price-only decision
  flagged for re-evaluation when natural entry changes economics;
- verified donor reserve, tenant/class/zone and graph, no overlap,
  censored, duplicate, active, unqualified, protected or stale rosters;
- full hard reservation, budget scope/source/revision/expiry, cooldown,
  floor/margin, separate full-reservation stress-test guard;
- randomized controlled response calibration, fail closed for noisy/
  incomparable/production-synthetic inputs;
- 1,000 deterministic varying forecast/budget scenarios; scenario
  conservation, limits and recommendation flags.

## Reproducible synthetic scenario output

All below are expected-value test-fixture quantities, not confirmed
driver response, real trips, revenue or take-home pay. Same synthetic
Riyadh Comfort cohort (12 eligible pairs), approved frozen route and
net-proxy response assumptions, bonus paid by hypothetical platform only.

| Scenario | Rider gross | Conditional driver net proxy | Bonus per completion | Modeled new served, before → after | Maximum commitment | Worst tested incremental contribution (modeled bonus-cost bound) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Uplift already selected by CORE-07.2 | 36 SAR | 19.04 → 20.04 SAR | 1 SAR | 11.920 → 19.600 | 12 SAR | +17.916 SAR |
| No remaining observed cars; neutral price | 30 SAR | 14.87 → 15.87 SAR | 1 SAR | 0 → 5.200 | 12 SAR | +4.012 SAR |

In the second case, 5.000 estimated reachable pairs are conservatively
reserved against older unmatched demand before any new served proxy.
Central modeled bonus expense upper proxy 9.60 SAR and 10.20 SAR
respectively. The additional stress test charges the entire 12 SAR
commitment (not just modeled expense) and both selected scenarios pass.
The floor is from the finite sensitivity grid, not a real lower bound.

## Separate central adapter staging validation

Applied the two proposed central documentation patches in a separate
disposable checkout (CORE-07.2 then CORE-07.3), not the owner tree.
`git apply --check`, formatting, workspace Clippy with warnings denied,
and the full locked offline workspace test run succeeded:
**286 passed, 0 failed, 20 ignored**, including both focused central
tests (`pricing_projection_preserves_scope_unknown_and_exclusive_counts`,
`supply_shadow_context_rejects_tenant_mode_and_cohort_rebinding`).
No real API integration endpoint, database reservation/settlement,
driver offer, dispatch or payout was run. See the integration request
for authoritative required central work.
