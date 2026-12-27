# CORE-07.3 — Driver Supply Response & Incentive Engine

## Boundary and purpose

Reusable pure Rust core in the existing `spector-pricing` marketplace
module. Uses CORE-07.1 bounded exclusive market balance and the actual
CORE-07.2 pricing calculation, demand response model, canonical integer
fare and traffic identity. Reuses Wilson binomial interval math in the
existing marketplace calibration; no new crate, dependency, routing
algorithm, root configuration, storage migration or runtime service.

Public capability: `driver_supply_incentive_shadow_v1`.
Entrypoints `estimate_supply_response`, `SupplyResponseModel::response_at`,
`driver_supply_incentive(DriverSupplyInput)`.

**Shadow decisioning only.** No tariff mutation, rider reprice, driver
contact, login, dispatch, relocation, monetary reservation, payout or
binding agreement. Every result is advisory; an actual campaign requires
separate central orchestration and operator approval. The engine receives
trusted, versioned data from the central/Lab caller, not client JSON.
Synthetic evidence is sandbox only. Production mode requires operator
attestation and controlled response calibration, but remains shadow-only.

Saudi green taxis may receive street-hail demand. This engine covers
measured online ordinary app-upfront cohorts in the existing Saudi city
markets. It does not infer online availability or the demand of street
passengers from green vehicle counts. Protected airport, fixed, regulated
meter, intercity and other protected scopes remain excluded by CORE-07.2.

## Commercial distinction

A passenger price increase need not increase driver pay. A supplier's
indicative pre-tax revenue allocation is not a driver's take-home pay,
particularly for fleet employees or subcontracted services. The
`IncentivePolicy` explicitly binds an operator-approved driver pass-through
rate, allocated per-trip driver costs, entry/deadhead cost, net-proxy floor,
per-ride completion bonus and platform margin. Driver signal:

```
driver_passthrough = floor(indicative_supplier_share * contractual_pass_through_bps / 10000)
conditional_driver_net_proxy = driver_passthrough + proposed_bonus
                              - allocated_driver_trip_cost - allocated_entry_cost
```

All money integer SAR halalas; aggregate projections use millihalalas.
The signal is conditional on one completed eligible trip; it is not
actual net income, hourly income, a fixed salary, or proof of driver
willingness to work. The bonus is separate from the rider fare and not
taken from the supplier's allocation. The platform budget funds the
modeled bonus. No cash movements are implemented.

## Scope, safety and accepted observations

One immutable tenant, market, zone, class, graph release, balance-policy
version, tariff version and comparable gross-fare cohort, with an
incentive-policy version and stable, disjoint opportunity cohort.
One evaluation considers **one opportunity pool**, not millions of
simultaneously eligible vehicles. No personal characteristics or
individualized behavioral profiling.

* Activation: count only opt-in, qualified, recently located driver/vehicle
  pairs with valid duty/availability, no active trip or competing offer,
  a reachable approved pickup probe and a bounded activation delay. Never
  assume all offline drivers are available, infer position from old GPS,
  or encourage driving beyond duty limits.
* Reposition: reuse the central CORE-06 positioning and Maps ETA evidence;
  require the candidate pairs to be disjoint from the already counted
  balance pool and a separate route-confirmed donor surplus. Enforce
  donor tenant, market, class, graph, policy, time, protected status,
  existing commitments and mandatory reserve. If the donor vehicles were
  already in the CORE-07.1 pool, relocating them is not new supply here.
  No destination dispatch or parking decision is made by this engine.
* Opportunity is rejected if incomplete/censored, unqualified, stale,
  duplicated/overlapping, protected, exceeds the bound (128 pairs), has
  unapproved target/route, invalid source or missing donor evidence.
  The trusted source must verify deduplication, driver and vehicle
  eligibility, availability, consent, duty and actual route continuity,
  not simply assert public JSON booleans. Same-location zero-road activation
  is allowed only with a verified frozen context and same zone.
* Require route context for each grouped candidate projected as the
  cohort's conservative worst ETA/entry delay. Arrival must fit the
  remaining five-minute forecast window. No second routing stack or
  Euclidean ETA. Fresh traffic required in production shadow, same frozen
  generation across fare/balance/incoming routes; explicitly labeled
  static/mixed sandbox allowed only with prior policy permission and
  consistent graph/generation. Successful evaluation expiry is earliest
  source TTL, policy, tariff, budget, calibration, forecast or traffic expiry.

## Driver supply calibration

Response is probability of being verified eligible/available at the
representative approved probe in 300 seconds, not completing a trip.
Prices are net-proxy signal levels (not rider fare levels). The model
is tied to immutable opportunity/payout policy and experiment scope.

Sandbox: user/engineer-provided 3–5 monotone points with probability
low/central/high, explicitly synthetic. Production shadow: controlled
operator experiment at 3–5 strictly increasing signal levels, each
separated by at least 50 halalas, at least 500 distinct eligible exposed
pairs per arm, at least 50 successes and 50 failures, randomized
comparable disjoint arms and isolated offer effect. Wilson marginal
intervals must separate in the expected direction; reject inconclusive,
reversed or noisy experiments. The engine cannot verify the truth of
attestation, causal identification, interference effects, or measurement
bias. No model fit from correlations between passenger prices and online
drivers. Maximum calibration period 90 days, expiry up to 30 days after
observations, revalidated at execution.

For an exact supported signal, use its probability range. Between anchors,
central piecewise linear interpolation is an explicit monotonic response
assumption; conservative range spans lower anchor's low and higher
anchor's high. No extrapolation, model refuses outside measured/assumed
support. Bounded integer probability and milli-pair arithmetic with
outward rounding for endpoint estimates. No statistical confidence
guarantee for revenue or actual causality.

## Decision process

1. Compute CORE-07.2 `dynamic_price` internally from authorized inputs,
   never accept a client-provided adjusted fare. If price is neutral or
   selected, reuse canonical calculation. At exact zero remaining
   validated probe capacity, pricing abstains from uplift; continue
   with the **neutral** fare only if counts, scope, fresh forecast and
   independent opportunity route proofs are valid. An empty pool may
   have no routed balance cells (but still must have exact zero census
   and ready status). No invented surge to attract cars.
2. Produce three comparative outputs: neutral fare plus natural supply
   response, selected price plus natural supply response, and selected
   price plus proposed completion bonus. Price-only net and reachable-pair
   delta are separate from bonus-induced change. Flag central price-only
   underperformance versus neutral if incorporating natural driver entry
   invalidates the original pricing economics or falls below protected
   retention/driver floor. This flag requests re-evaluation, not a price
   override. No iterative positive feedback or automatic price coupling
   in this block.
3. Estimate new accepted online exposures using the existing quote
   exposure forecast and existing price elasticity, actual gross ratio,
   excluding pending requests. For each model case:
   
   - natural/new reachable-pair proxy = eligible pairs x response probability;
   - outstanding global unmatched requests are reserved against *new*
     reachable pairs first (conservative: no modeled incremental revenue on
     these old requests);
   - new capacity proxy = existing remaining probe capacity + new
     reachable pairs minus that reserved backlog;
   - served new = min(new accepted demand, new capacity proxy);
   - unserved new = new accepted demand - served new;
   - platform contribution = served new x (platform share - existing
     variable trip cost) - all modeled reachable pairs x completion bonus.
   
   Charging all modeled reachable pairs conservatively includes naturally
   arriving drivers and those potentially serving the older queue, even
   when the model cannot establish a completed trip. Not marginal-only
   subsidy accounting. No driver revenue/completion guarantee.
4. Search positive grid bonuses (max bounded 50 SAR, minimum grid step
   0.50 SAR, configured policy/cooldown/maximum change apply), only
   within calibrated net signals, driver net floor and platform unit
   margin after bonus. Previous recommendation supplied by server;
   no change during cooldown, neutral abstention always permitted.
5. Hard liability = all unique eligible pairs x bonus per first qualifying
   completed trip (not modeled take-up). Candidate must fit available
   versioned budget and per-policy commitment cap. Reserve **not**
   actually deducted here; receipt carries budget ref/revision and
   requires separate atomic reservation. No active incentive/duplicate
   completion may qualify twice.
6. Evaluate paired demand sensitivity grid (3 forecast levels x 3 control
   conversion levels x 3 demand elasticities). Conservative independent
   supply endpoints: selected low vs current/neutral high, selected
   high for modeled bonus expense. Require positive configured incremental
   platform contribution and served improvement, neutral served and
   supplier retention, no loss compared with neutral, and separately
   positive gain even when subtracting the **entire hard reservation**
   instead of expected expense. The last stress is deliberately
   conservative and still conditional on modeled demand/supply.
   Rank eligible candidates by worst tested gain after full commitment,
   then modeled gain, then smallest bonus. Never encourage needless
   entries when no new unmet demand or economic case exists.
7. Return neutral/price-only/bonus projections, actual gross fare,
   scenario driver net proxy, source labels, bounds, costs, reservation,
   minimum tested gains, expiry, explicit reason and immutable advisory
   flags. No model support or missing evidence => abstain; zero bonus
   is not an actual committed ordinary fare or offer.
   
## Scaling and lab

Core-07.1 snapshot cap 128 vehicles / 32 open requests; separate verified
opportunity pool <=128 pairs disjoint from the observed pool; forecast
<=1,000 exposures per cohort in the next five minutes. Search <=100
bonus candidates * 27 cases, plus existing CORE-07.2 bounded grid.
Pure synchronous function with bounded data, no network or persistent
memory. 1,000 deterministic varying demand/budget test cases are a
numerical regression, not end-to-end network load. Lab may repeat
many independent scenarios with frozen seeds; do not sum overlapping
driver/vehicle or capacity cohorts. Correlated zones must be centrally
reserved across all campaigns; total real-world supply may be lower.
No actual operator adoption, IRR, throughput, Saudi regulation or driver
earnings guarantee is asserted.

See CORE-07.3-INTEGRATION-REQUEST.md for the proposed central adapter,
future stores and rollout/dedup requirements. The shared patch is stored
as documentation only. Only Core code/docs are modified in this ZIP.
