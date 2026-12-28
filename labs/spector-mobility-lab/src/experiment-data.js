// Read-only projection of validated paired reports. Means and intervals are
// recorded in thousandths of the metric's native unit, including halalas.
import {evidenceReady, registryValid} from './overview.js';
import {experimentValues} from './experiment-validation.js';

const value = milli => milli === null ? null : milli / 1000;

function metric(stat,rows) {
  const {metric:id,n,improved,tied,worsened} = stat;
  return {
    id, baseline:value(stat.baseline_mean_milli), spector:value(stat.spector_mean_milli),
    delta:value(stat.mean_delta_milli), lo:value(stat.ci95_low_milli), hi:value(stat.ci95_high_milli),
    n, improved, tied, worsened,
    pairs:rows.map(row => {
      const baseline = row.baseline[id], spector = row.spector[id];
      const delta = baseline === null || spector === null ? null : spector - baseline;
      return {seed:row.seed, baseline, spector, delta};
    }),
  };
}

function armData(variant) {
  const rows = variant.pairs.map(p => ({
    seed:p.seed, baseline:experimentValues(p,'baseline'), spector:experimentValues(p,'spector'),
  }));
  const stats = variant.stats.concat(variant.analysis?.stats ?? []);
  return {
    arm:variant.arm, requests:variant.requests_per_seed,
    metrics:Object.fromEntries(stats.map(s => [s.metric,metric(s,rows)])),
  };
}

/** Keep every seed and both sides of an incomplete pair. Never replace a
 * missing statistic with zero or derive a point estimate from rounded means. */
export function readExperiment(detail) {
  if (detail?.report?.report_kind !== 'paired_benchmark' ||
      !registryValid([detail],1) || !evidenceReady(detail)) return null;
  const variants = detail.report.variants;
  return {
    arms:variants.map(armData), commercial:detail.commercial != null, hybrid:detail.twin != null,
    extended:Object.hasOwn(variants[0],'analysis'),
  };
}
