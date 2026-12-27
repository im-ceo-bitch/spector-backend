# Integration Request — CORE-07.3

**Proposed only.** Owner overlay is independent of shared source updates.
The companion exact patch is based on the previously proposed CORE-07.2
integration patch being applied to the supplied Modular 2.0 main. Neither
central patch is applied by the Core ZIP. Central branch must inspect real
latest main, integrate/rebase in order, and review before applying.

## Exact staged API composition

`crates/spector-api/src/demand.rs`: internal, non-deserialized
`PreparedSupplyShadow` references trusted prepared tariff, fare route,
demand forecast/calibration, incentive policy, verified opportunity,
response, budget and previous state; deliberately no caller-supplied
balance or clock.

`crates/spector-api/src/demand/market_balance.rs`:
`App::driver_supply_shadow(tenant, prepared)` binds tenant and mode,
uses the existing authenticated CORE-07.2 `pricing_balance` projection
and server clock, calls the pure Rust engine, and rejects an expired
nonneutral result or unexpected execution flags. Helper and tests
reject tenant, runtime-mode and cohort rebinding. No HTTP route, public
interface, DB migration, data acquisition, action or payout. The
adapter is intentionally internal until **trusted** sources exist.
No API client may self-attest availability, budget, approval or costs.

```sh
# On central review branch only (after accepted Core 07.2 + 07.3).
# If the CORE-07.2 integration patch was already accepted, do NOT reapply it.
git apply --check core/docs/core-foundation/CORE-07.2-INTEGRATION-REQUEST.patch
git apply core/docs/core-foundation/CORE-07.2-INTEGRATION-REQUEST.patch
git apply --check core/docs/core-foundation/CORE-07.3-INTEGRATION-REQUEST.patch
git apply core/docs/core-foundation/CORE-07.3-INTEGRATION-REQUEST.patch
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

Tests on the staged exact patch verify the binding helper and CORE-07.2
projection. See CORE-07.3-VALIDATION.md. No deployed endpoint claimed.

## Required integration work after central review

1. **Versioned operator economics**: approved contract pass-through, fleet/
   supplier share vs worker compensation, documented trip and deadhead
   costs; explicit rate caps, floor, cooldown, per-campaign budget and
   kill switch. Saudi operator review of price display, driver incentives,
   payout law/contract/tax treatment and work-safety policy. No undisclosed
   payout change or discriminatory driver targeting.
2. **Opportunity census**: opt-in driver/vehicle pairs, consented fresh
   availability/location and duty information, licensed class and no
   active assignment/offer; dedup against all CORE-07.1 counted drivers
   and vehicles, all other cohorts, active campaigns and assignments.
   Restrict the donor to separate spare capacity, deduct existing
   commitments and reserve; use trusted CORE-06/Maps projected worst
   ETA/entry cost, not a fresh independent routing implementation.
   Keep actual driver identifiers only within secured tenant storage.
3. **Controlled evidence**: record unique opt-in eligible offer exposures,
   contractual signal, source roster, assigned treatment and verified
   arrival/availability within fixed five-minute horizon, separately
   from trips completed. Randomized comparable isolated arms with
   interference/selection assessment. No inference from historical rider
   price correlations or fabricated measurements. Calibration must match
   cost, contract, kind and roster/cohort definitions.
4. **Budget ledger**: tenant/campaign global budget revision, per-driver
   and vehicle reservations, current commitments/donor guard; atomic
   compare-and-swap after rechecking all evidence, idempotent unique
   campaign/message/eligible driver-vehicle/first qualifying trip.
   Reserve full maximum liability (not forecast reward expense) before
   publishing any offer; one eligible completed trip per pair per
   approved campaign, eligible pickup/trip opportunity within approved
   horizon, settlement verification, timeout/release and duplicate
   rejection. Never pay for login or racing/reposition alone; do not
   penalize declining. Keep reward and rider fare separately auditable.
5. **Shadow and Lab**: use exact same-seed frozen policy and controlled
   baseline(s): neutral/no bonus; price-only with natural response;
   same price plus bonus; optional independent policy arms. Report
   coverage/abstention, eligible vs reachable proxy vs actual simulated
   supply, unmatched backlog, modeled completed vs actual simulated
   completed trips, driver net proxy, supplier proceeds, platform
   contribution, modeled bonus costs, hard liability and uncertainty.
   Lab separately owns workload and scenario execution. No sum across
   non-disjoint scenarios. Include discount reducing supply, zero
   available drivers, donor constraints, protected zones, stale signals,
   cooldown, insufficient budget, unresponsive drivers and peak demand.
6. **Rollout gate**: independent real road/arrival experiments and
   approved payout reconciliation, observability, SLO/admission limits,
   private auth and no public proof/roster/budget payload, transactional
   idempotency tests in disposable DB. Final pre-publication recheck
   roster membership, budget/donor, graph generation, policy and
   forecast/calibration revisions; deny stale approval and spend.
   Simulator-to-production is not a switch that bypasses these gates.

## Key risks

- Price-only endogeneity and feedback: natural activation can make
  uplift unnecessary. Engine exposes recheck indication; actual policy
  orchestration must prevent oscillation and avoid iterative repricing.
- Selection/spillover: offer experiment may not identify causal supply
  reaction; candidate cohort/probe arrival is not actual service or
  completion. Synthetic model is not measured operator behavior.
- Existing fleet or donor double counting: source must prove disjoint
  pairs and reserve actual donor capacity across concurrent campaigns.
- Budget/campaign races: pure calculation does not reserve funds or
  deliver offers. Distributed CAS, atomic idempotency and real
  transactional testing are required before any monetary action.
- Driver economics: supplier allocation is not contractual net pay;
  estimated entry cost/time and per-trip pass-through must be reviewed.
  Avoid coercive or unsafe availability incentives. No personal
  profiling, route plan or driver earnings claim in shadow advice.

Database schema and public endpoint need approved real operator data
and central schema audit. They are not introduced as speculative or
synthetic production stubs in this Core block.
