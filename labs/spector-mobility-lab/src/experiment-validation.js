// Additional invariants for paired experiments. The shared report validator
// already checks study design, all original metrics and the two cost ledgers.
import {benchStatsValid} from './contracts.js';
import {validateScenario} from './recipe.js';

const costs = ['combined_low_halalas','combined_base_halalas','combined_high_halalas'];
const cancelled = 'passenger_cancelled';
const check = ok => { if (!ok) throw new Error('Inconsistent paired experiment'); };

// These are readings from the native worker, including its three separately
// rounded cost valuations. The browser never prices a trip or a cost case.
export function experimentValues(pair, side) {
  const policy = pair.commercial?.[side];
  if (!policy) return pair[side];
  const values = {...pair[side], empty_meters:policy.ledger.empty_meters};
  costs.forEach((id, i) => { values[id] = policy.cases[i].combined_contribution_halalas; });
  return values;
}

function checkOutcome(o, scenario, twin, extended) {
  const {offered_or_assigned:offers, completed, p95_pickup_seconds:wait} = o;
  check(Object.hasOwn(o, cancelled) === (!!twin && extended));
  const cancellations = twin && extended ? o.passenger_cancelled : 0;
  check(Number.isSafeInteger(cancellations) && cancellations >= 0 && cancellations + completed <= offers);

  // Coarse waits cover assignments. Hybrid waits cover boarded passengers,
  // so offers alone cannot justify a measured P95.
  if (wait === null) {
    check(twin ? completed === 0 : offers === 0);
  } else {
    const limit = scenario.tick_seconds + scenario.max_pickup_seconds + (twin?.offer_seconds ?? 0);
    check(offers > cancellations && wait > 0 && wait <= limit && (!twin || wait <= twin.patience_seconds));
  }
}

/** Call after reportValid, which has verified the base benchmark contract. */
export function analysisValid(detail) {
  try {
    const {scenario,twin,commercial,report} = detail;
    if (report.report_kind !== 'paired_benchmark') return false;
    const base = report.variants[0];
    validateScenario(scenario, base.route_evidence.network);
    check(typeof detail.submitted_build === 'string' && detail.submitted_build.length > 0 &&
          detail.submitted_build === detail.execution_build);
    check(detail.error_code === null && detail.cancellation_requested === false);
    const extended = Object.hasOwn(base,'analysis');
    const extra = [];
    if (twin) extra.push(cancelled);
    if (commercial) extra.push('empty_meters',...costs);

    const scenarios = new Set();
    for (const arm of report.variants) {
      // Reject a mixed set of partially written arms. A complete legacy report
      // can still show the original six metrics without derived replacements.
      check(Object.hasOwn(arm,'analysis') === extended);
      const rows = arm.pairs.map((pair, i) => {
        check(!scenarios.has(pair.scenario_sha256));
        scenarios.add(pair.scenario_sha256);
        if (!twin) check(pair.workload_sha256 === pair.od_workload_sha256);
        if (arm.arm === 'traffic') {
          // Traffic changes travel times only. Request order, OD and all
          // behavioural draws must match the base arm at the same seed.
          const reference = base.pairs[i];
          check(pair.workload_sha256 === reference.workload_sha256 &&
                pair.od_workload_sha256 === reference.od_workload_sha256);
        }
        checkOutcome(pair.baseline,scenario,twin,extended);
        checkOutcome(pair.spector,scenario,twin,extended);
        return {baseline:experimentValues(pair,'baseline'),spector:experimentValues(pair,'spector')};
      });

      if (!extended) continue;
      const a = arm.analysis;
      check(extra.length > 0 && a.version === 1 && Object.keys(a).length === 2 &&
            Array.isArray(a.stats) && a.stats.length === extra.length);
      for (const [i,id] of extra.entries()) {
        // Unlike P95, all additional outcomes must exist for every seed.
        check(a.stats[i].n === rows.length && benchStatsValid(a.stats[i],rows,id,costs.includes(id)));
      }
    }
    return true;
  } catch { return false; }
}
