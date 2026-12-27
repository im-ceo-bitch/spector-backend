# Integration Request — CORE-07.2 (central/platform owner)

**Status: proposed; not applied in Core owner ZIP.** The companion
`CORE-07.2-INTEGRATION-REQUEST.patch` is an exact reviewable diff against
the supplied Modular 2.0 snapshot. It is stored under Core documentation
only, so ZIP apply does not change shared source. Central must rebase
against its current main, review and validate before applying.

## Exact change and why

Target `crates/spector-api/src/demand/market_balance.rs` only. Add a
non-serialized tenant and zone bounds to the internal balance, thread
authenticated tenant through every return, and add internal
`App::pricing_balance(tenant, scope)` which reads the existing market
balance using the approved pricing policy's balance reference. Project
only the zone and exclusive global 300-second horizon into the
commercial DTO. Preserve all statuses, censoring, protected zones,
unknown counts, traffic generation and source timestamps. Do not use
external JSON to make a PricingBalance. The existing market-balance
public response schema remains the same. Unit test covers scope mismatch,
unknown probe preservation, global-exclusive counts and unchanged public
serialization. No new endpoint, store/migration, dependency or lock change.

Review:
```sh
git apply --check core/docs/core-foundation/CORE-07.2-INTEGRATION-REQUEST.patch
# central owner only (after corresponding Core update, in separate review branch)
git apply core/docs/core-foundation/CORE-07.2-INTEGRATION-REQUEST.patch
cargo fmt --all -- --check
cargo test --workspace --locked pricing_projection_preserves_scope_unknown_and_exclusive_counts
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Further central work — intentionally not stubbed or silently implemented

1. Store versioned, tenant-scoped PricingPolicy + cohort binding, evidence
   model/forecast refs, operator approvals, mode, effective interval and
   per-cohort previous decision. Immutable audit record; optimistic
   concurrency/CAS for concurrent evaluations; neutral fallback/kill switch.
   No trust of public clients for prices, source identities or approvals.
2. Measure unique eligible quote exposures and accepted outcomes with a
   stable dedup key, cohort/class and actual gross fare, exclude old open
   trips. Aggregate experiments with random allocation, disjoint arms,
   independent validation/holdout, privacy controls and retention, distinct
   forecast of new quote opportunities. Do not relabel CORE-06 trip counts
   or synthetic Lab events as real exposure data. The exact DB/API contract
   must be agreed by the central branch after storage audit; no pretend schema.
3. Add authenticated shadow-only read path, deriving neutral representative
   route and full fare evidence from trusted Maps and canonical tariff
   store. Read the frozen balance and use the same graph/traffic generation.
   Check policy, mode, class, tenant, market binding, cohort and reference
   gross. No private per-rider data in output; rate limits and permissions.
   Recheck all source identities/TTL after evaluation, return abstention on
   evidence change, preserve advisory_only/binding/automatic flags. No
   changes to binding quote or accepted trip APIs.
4. Lab integration: paired-seed sandbox comparisons, report exposure
   demand, accepted vs served proxy, supplier and platform economics,
   conversion, unmatched proxy, price distribution and coverage/abstention.
   Test scenarios with no drivers, protected zones, traffic quality and time
   expiry. Do not aggregate overlapping cohort capacity or infer driver
   entry from price. Operator replay is not a controlled experiment.
5. Production acceptance separate from development: operator-supplied
   traffic/economics/calibration, privacy/security and fare-policy review,
   live field verification and operator sign-off. This is not executable
   surge deployment and not an incremental production price adjustment.

## Risks

- Policy/tenant/zone/graph mismatch can leak or bias recommendations:
  adapter binds private tenant and trusted zone and rejects cross-scope.
- CORE-07.1 snapshot is small and per-policy; its probe is representative,
  not guaranteed rider pickup availability, and overlapping cohorts compete.
- Offline green taxi and street-hail traffic is not measured by this path.
- Attestation and controlled experiment quality cannot be verified by
  Rust types alone; insufficient evidence must remain neutral.
- Expired traffic and balance/policy changes can invalidate output between
  computation and observation, requiring a central final recheck.
- A shadow recommendation is not an approved or binding rider fare. Do
  not call `issue` with a candidate clone or automatically mutate a tariff.

No central API deployment is included. The proposed patch's validation is
recorded in CORE-07.2-VALIDATION.md; do not confuse the standalone module's
test results with verification of production integration.
