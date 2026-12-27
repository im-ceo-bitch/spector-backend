# CORE-07.2 validation — 2026-12-27

## Source and owner

- Input: supplied Modular 2.0 main ZIP `spector-backend-main 3(1).zip`.
- SHA-256: `8e45710049c715c3d3b328789d8c222fb1aa90f5b716fa5f7c563cfe97af26dc`.
- 834 files; exact extracted local Git baseline
  `904a0cd00e4242d0794934733e10c41b4fda086a`.
  This is a local snapshot commit, not a claim of remote GitHub SHA or CI status.
- Existing package name/version unchanged. No Cargo dependency, Cargo.lock,
  root, API/storage, Maps, Lab, CI or ops changes in the owner overlay.
- No external runtime, service, payment, cluster or infrastructure required.

## Checks performed on owner workspace

Rust toolchain 1.100.1, local cached locked dependencies; no network access
needed. Commands:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --locked --offline -- --nocapture
```

All passed. Whole workspace: **268 passed, 0 failed, 20 ignored**, across
89 test suite summaries (including empty doc-test suites). Of these, **17
new dynamic pricing tests** and 12 existing pricing integration tests passed.
The 20 ignored tests require a disposable real PostgreSQL database and
were not executed. Actual KSA graph/traffic accuracy and real operator
exposure/experiment data are not supplied, so no field accuracy or actual
market response was tested. Local existing fixture tests are not field tests.

### Covered

- Uplift in shortage, discount in surplus, neutral in balanced/uncertain
  markets, no uplift when remaining capacity zero.
- Correct global exclusive matching subtraction, no discount with
  competing unmatched online backlog, reject censored or incomplete data,
  reject malformed maximum integers without overflow.
- Protected zones, half-open pickup boundary, tenant and graph binding,
  exact fare cohort; stale balance and elasticity, and traffic generation
  mismatch; explicit sandbox-only static/mixed fallback with basis label.
- Canonical tariff cap/floor, VAT and gross/net allocation, no stacked
  discounts or meter adjustment, no mutation of original tariff.
- Supplier floor, actual gross ratio no extrapolation, tested conversion,
  served and supplier outcome constraints, weakness/inconclusive response.
- Cooldown, stale previous recommendation abstention, scoped calibration,
  operator attestation and independent holdout forecast quality gating,
  no automatic production adjustment.
- 100 deterministic varying exposure scenarios; bounded candidate grid;
  gross cap and modeled capacity conservation.

## Reproducible synthetic results (not measured KSA performance)

For the test fixture only, comparable Riyadh Comfort route with neutral
30.00 SAR gross fare, 20% indicative platform share, transport factor,
VAT-inclusive canonical tariff, bounded policy and synthetic model:

| Synthetic test | Reference gross | Selected gross | Factor | Central modeled served | Worst tested incremental platform contribution |
| --- | ---: | ---: | ---: | ---: | ---: |
| scarcity | 30 SAR | 36 SAR | 1.20 | 10.000 → 10.000 | +10.40 SAR |
| surplus | 30 SAR | 27 SAR | 0.90 | 3.500 → 4.555 | +0.295 SAR |

The incremental contribution is aggregate across the modeled five-minute
cohort after configured variable platform cost. Fractional served trips are
expected-value projections, not completed trips. Supplier proceeds are not
driver net earnings. No performance/latency or operator ROI claim is made.

## Integration-request validation

The separate proposed adapter patch passed `git apply --check` against the
exact source checkout. A separate staging checkout of the supplied source
with this owner update and the proposed patch applied passed formatting,
workspace Clippy with warnings denied, and the new adapter unit test
`pricing_projection_preserves_scope_unknown_and_exclusive_counts`.
The full separate staging workspace test run also passed (269 passed, 0 failed, 20 PostgreSQL tests ignored).
The patch is NOT applied in the owner archive. Its public JSON response
compatibility and preservation of unknown/exclusive counts are tested.
This does not test a complete runtime pricing endpoint or real database.

## Remaining acceptance

Supervisor must wait for owner ZIP Apply + independent GitHub CI/deploy,
then supply the next latest main snapshot. This turn cannot independently
verify the remote branch or live Cloudflare/MacBook deployment. No central
API, production price mutation, real PostgreSQL transaction or million-user
network load test is claimed.
