# CORE-07.2 — Dynamic Pricing & Demand Elasticity Engine

## Status and boundary

Modular 2.0 Core owner. Implemented as a reusable, synchronous Rust library
inside existing `spector-pricing`, with no new dependency, crate, root
manifest/lock change, storage, HTTP route, paid service, or background job.
This is **shadow decisioning**, not live surge pricing. The legacy quote,
settlement, waiting and cancellation APIs are untouched. No binding price is
changed, including any already presented or accepted quote.

Public entrypoints: `estimate_elasticity`, `dynamic_price`,
`DYNAMIC_PRICING_CAPABILITY` (`dynamic_pricing_shadow_v1`). Instantiate
`DynamicPricingInput` using trusted server-owned objects. The function is
pure, bounded and clock-injected. JSON DTOs are versioned and reject unknown
input fields; JSON compatibility does not make an untrusted input authentic.
The separate integration request provides the proposed market-balance adapter
for the central branch, not an automatically applied patch.

## Market and product semantics

* City markets supported by the existing Saudi fare engine: Riyadh, Jeddah,
  Makkah, Madinah, Dammam. The national catch-all, airport and intercity
  tariffs, fixed fares, meters, prediscounted/pre-multiplied tariffs and
  zero-travel routes do not receive this adjustment.
* One tenant, one approved market/policy/zone, one class, one graph generation,
  one immutable tariff version, one comparable quoted-gross-fare cohort.
  A Comfort decision is not a Standard decision. No individual identity,
  device, nationality, religion, willingness-to-pay profiling, airport or
  protected-zone repricing. Protected zones come from CORE-07.1's exclusions.
* Scope is **online ordinary local app-upfront offers** only. Street hail,
  offline dispatch, inaccessible or hidden vehicles, actual waiting and
  passenger-level eligibility for hypothetical future pickups are not inferred.
  The representative fare route and snap must lie in the approved half-open
  pickup zone and both endpoints must satisfy the existing v2 tariff terms.
* The 5-minute balance is a current route-ETA reachability proxy, NOT a
  prediction of five-minute trip completion or guaranteed cars. New quote
  exposures are a separate, future five-minute forecast, with pending
  requests excluded. No conversion from CORE-06 trip arrivals into quote
  exposures; do not add existing pending trips or overlapping zones/cohorts.

## Pipeline

1. Validate source/mode, TTL, tenant, city/class, tariff identity, graph,
   cohort and policy. Neutral reference gross must equal the canonical fare
   for the representative route. Price does not stack existing discounts.
2. Accept only READY CORE-07.1, exact pending/global matching counts,
   complete census, approved representative probe, 300-second horizon, valid
   recheck and expiry (at most 5 s). Missing, stale, censored, protected,
   incompatible or uncertain evidence aborts dynamic pricing. Route and
   balance must refer to the same frozen traffic generation.
3. Compute remaining *probe-reachable* capacity lower bound within the
   modeled pool: max(confirmed local probe reachability - ALL global unique
   exclusive matches, 0). The subtraction is conservative because the
   overlap is not known; never sum zone reachability. No capacity => no
   dynamic recommendation. This is not a guaranteed count for new passengers.
4. Require a fresh, separately scoped forecast range of new eligible quote
   exposures (milli-exposures). In sandbox it is explicitly synthetic;
   production shadow requires attested 5-minute holdout quality (>=48 windows,
   MAE strictly better than naive). This is a quality gate, not a guarantee;
   central/Lab must establish correct deduplication and holdout independence.
5. Require a scoped price response model. Sandbox uses declared low/center/high
   assumptions. In production *shadow*, use two-sided controlled aggregate
   experiment: comparable randomized disjoint discount/control/uplift arms,
   >=500 exposures each, >=50 successes/failures each, prices at least 5%
   apart, Wilson endpoint separation in both directions, valid observation
   and calibration window. Reversed/noisy or excessive elasticity refuses
   a model. Operator's experimental attestation is not itself verification.
6. Determine pressure from the baseline conversion and exposure uncertainty:
   raise only if even low modeled accepted demand is above scarcity threshold
   relative to remaining capacity; discount only if even high is below
   surplus threshold AND no modeled unmatched request anywhere in the policy
   union. The middle band does not recommend a change. No driver response is
   assumed. Driver entry/repositioning belongs to later supply-response work.
7. Search a deterministic discrete transport-factor grid anchored at 1.00;
   stated policy bounds 0.70..2.00, min 2.5 percentage point grid, 5..300 s
   cooldown, up to 30 percentage points per change, tariff multiplier cap.
   The actual search is narrower for a configured policy and previous
   server-owned recommendation. A neutral abstention can override cooldown;
   do not persist a stale surcharge. The engine does not persist previous state.
8. Reuse `calculate` to price each candidate, including exact integer
   distance/time, VAT, gross rider ceiling, min/max, fees and revenue
   allocation. A downward transport factor is translated into an additional
   scenario-only fixed discount on a cloned tariff. Upward factor uses the
   original fare adjustment authorization mechanism on a clone. A clipped
   candidate with no price change is discarded. All money is integer SAR
   halalas except aggregate economics explicitly in millihalalas.
9. Use actual **gross** ratio, not requested transport multiplier, for
   model response. No extrapolation outside model range. Compare 27 paired
   sensitivity cases (3 exposure levels x 3 control-conversion levels x
   3 directional-elasticity levels). For each:
   
   - conversion = clamp(control_conversion x gross_ratio^(-elasticity), 0..1);
   - accepted = new_exposures x conversion, rounded to milli-trips;
   - modeled served = min(accepted, remaining_probe_capacity), *assumed*
     one new trip opportunity per available vehicle, not completion; 
   - unserved = accepted - served;
   - platform contribution = modeled served x (indicative platform share -
     policy's variable per-trip cost);
   - supplier proceeds = modeled served x indicative supplier share.

   Nonneutral advice requires a positive configured contribution gain in
   every tested case, served/conversion/supplier aggregate retention, a
   per-trip supplier floor, nonnegative per-trip platform margin and no
   increase in modeled unserved demand for uplift. Select maximum worst
   tested gain; tie: smallest deviation from neutral. Do not interpret
   supplier proceeds as driver net income or operator accounting profit.
10. Return explanations, mode and model quality, evidence refs, forecast,
    traffic basis, pressure, conservative capacity indicator, neutral and
    selected fare/projection, tested gain floor, candidate count and expiry.
    `advisory_only=true`, `binding=false`,
    `automatic_price_adjustment=false` are invariant. None means abstention
    (not a zero or invalid fare); balanced/no-gain can return the neutral
    modeled scenario.

## Numerical and operational limits

The 27 cases are a deterministic sensitivity grid, not a continuous global
robust guarantee, statistical significance of the financial result, or
proof of causality. The controlled-experiment model is piecewise log-ratio,
with Wilson marginal interval endpoints as conservative sensitivity bounds;
it is not a causal experiment or simultaneous confidence interval by itself.
Floating point is confined to bounded elasticity/model computations; fare
and revenue arithmetic is integer. Results are deterministic on the same
binary/platform; cross-architecture floating-point last-digit
identity is not promised. Model refusal is preferred to clipping implausible
elasticities. The model does not learn price effects from price-demand
correlations, because scarcity confounds those effects.

Scope includes the exact gross-fare cohort: no summing its results with other
cohorts that may use the same cars. At most 128 observed candidate vehicles,
32 modeled open requests and 1,000 predicted exposures per five minutes
per cohort (v1 CORE-07.1 bounded admission); no claims of millions of live
requests or actual operator performance. Maximum 61 grid iterations and
27 sensitivity cases each; no network, I/O or unbounded collections in
decisioning. Live Maps accuracy, price/driver reactions and real capacity
need separate operator evidence. Real pricing recommendations need approval
and independent testing, including Saudi fare/consumer rules; this release
does not assert compliance with any specific regulated tariff.

## Integration and next blocks

Read CORE-07.2-INTEGRATION-REQUEST.md and its exact *proposed* patch.
Central and Lab can consume the Rust contract. Lab should compare neutral
vs dynamic on frozen same-seed cohorts, with driver behavior exogenous
until CORE-07.3 (driver supply reaction/incentive economics); vary
elasticity, observed demand, coverage and competing supply. Test KSA city
policies and peak simulated conditions. Maps supplies existing ETA graph
and traffic generation; do not add second routing implementation.
Production rollout requires an operator-approved decision service, storage,
dedup exposure and outcome pipeline, calibrated forecast, observability,
authorization, audit, policy kill-switch and legal/commercial sign-off.
No live deployment or integration is part of the Core owner ZIP.
