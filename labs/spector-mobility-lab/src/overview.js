import {analysisValid} from './experiment-validation.js';
/** The server owns transport metrics. These helpers select and format one validated run. */
import {inspect, reportValid, active} from './contracts.js';

export function registryValid(rows, limit) {
  if (!Array.isArray(rows) || rows.length > limit) return false;
  const ids = new Set();
  for (const r of rows) {
    if (!r || typeof r.run_id !== 'string' || !/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i.test(r.run_id) || ids.has(r.run_id)
        || !/^[a-f0-9]{64}$/.test(r.scenario_sha256) || typeof r.scenario_name !== 'string'
        || !['queued','running','failed','cancelled','completed'].includes(r.status)
        || ![r.seed,r.processed_requests,r.total_requests,r.fleet_size,r.created_at_ms].every(n=>Number.isSafeInteger(n)&&n>=0)
        || r.created_at_ms > 8640000000000000 || r.total_requests < 1 || r.fleet_size < 1
        || r.processed_requests > r.total_requests
        || (r.status==='completed' && r.processed_requests!==r.total_requests)) return false;
    ids.add(r.run_id);
  }
  return true;
}

// The digest covers the scenario, while generation and plans are separate fields.
function samePlan(a,b,depth=0) {
  if (a===b) return true;
  if (depth>=32 || !a || !b || typeof a!=='object' || typeof b!=='object' || Array.isArray(a)!==Array.isArray(b)) return false;
  const keys=Object.keys(a);
  return keys.length===Object.keys(b).length && keys.every(k=>Object.hasOwn(b,k)&&samePlan(a[k],b[k],depth+1));
}

export function sameRun(row, detail) {
  return !!row && !!detail && (row.status!=='completed'||row.processed_requests===row.total_requests) &&
    ['run_id','scenario_sha256','scenario_name','seed','total_requests','fleet_size','created_at_ms']
      .every(key=>row[key]===detail[key]) &&
    ['generation','twin','spatial','benchmark','commercial']
      .every(key=>samePlan(row[key]??null,detail[key]??null));
}

function validPickup(metrics,observations) {
  const {p50_pickup_seconds:p50,p95_pickup_seconds:p95}=metrics;
  if (observations===0) return p50===null && p95===null;
  return Number.isSafeInteger(p50)&&Number.isSafeInteger(p95)&&p50>=0&&p50<=p95;
}

export function evidenceReady(d) {
  try {
    if (!d || d.status !== 'completed' || d.processed_requests !== d.total_requests || !reportValid(d)) return false;
    const r=d.report, s=d.scenario, v=inspect(s,!!d.spatial);
    if (d.scenario_name!==s.name || d.seed!==s.seed || d.fleet_size!==v.fleet ||
        !s.zones.every(z=>typeof z.name==='string' && Number.isSafeInteger(z.initial_vehicles)) ||
        !s.phases.every(p=>typeof p.name==='string' && Number.isSafeInteger(p.requests))) return false;
    if (r.report_kind==='paired_benchmark') return analysisValid(d);
    if (v.horizon!==r.horizon_seconds || v.requests!==r.total_requests || r.scenario_name!==d.scenario_name) return false;
    if (r.report_kind==='hybrid_twin') return [r.baseline,r.spector].every(p=>validPickup(p,p.app.boarded+p.street.boarded));
    if ('report_kind' in r || r.baseline.policy!=='greedy_nearest_eta' ||
        r.spector.policy!=='spector_max_cardinality_min_eta' || d.twin!=null || d.benchmark!=null) return false;
    return [r.baseline.metrics,r.spector.metrics].every(m=>
      [m.counts.requests,m.counts.assigned,m.counts.completed_by_horizon,m.counts.in_flight_at_horizon,
        m.counts.no_eligible_supply,m.counts.no_passenger_route,m.deadhead_meters,m.assignment_rate_bps,m.utilization_bps]
        .every(n=>Number.isSafeInteger(n)&&n>=0) && m.assignment_rate_bps<=10000 && m.utilization_bps<=10000 &&
      validPickup(m,m.counts.assigned));
  } catch { return false; }
}

export function overviewState(row, detail, failure, loaded) {
  if (!row) return loaded ? 'empty' : 'loading';
  if (active(row)) return row.cancellation_requested ? 'cancelling' : row.status;
  if (row.status!=='completed') return row.status;
  if (failure===row.run_id) return 'unavailable';
  if (!detail) return 'loading';
  return sameRun(row,detail)&&evidenceReady(detail) ? 'ready' : 'invalid';
}

// A paired benchmark reports a mean per seed of the base arm only. Preserve
// the server's independently rounded paired mean change and the actual n.
export function overviewMetrics(d) {
  if (!evidenceReady(d)) return null;
  const r=d.report;
  if (r.report_kind==='paired_benchmark') {
    const arm=r.variants.find(v=>v.arm==='base');
    const read=(key,metric,scale=1000)=>{
      const stat=arm.stats.find(m=>m.metric===metric);
      const value=x=>x===null?null:x/scale;
      return {key, baseline:value(stat.baseline_mean_milli),spector:value(stat.spector_mean_milli),
        delta:value(stat.mean_delta_milli),n:stat.n,ci:[value(stat.ci95_low_milli),value(stat.ci95_high_milli)]};
    };
    return [read('trips','completed'),read('wait','p95_pickup_seconds'),read('rate','completed_bps',100000),read('unserved','no_supply')];
  }
  const twin=r.report_kind==='hybrid_twin';
  const metric=(key,read)=>{
    const a=read(r.baseline), b=read(r.spector);
    return {key,baseline:a,spector:b,delta:a===null||b===null?null:b-a};
  };
  const count=(key,p)=>p.app[key]+p.street[key];
  return twin
    ? [metric('trips',p=>count('completed',p)),metric('wait',p=>p.p95_pickup_seconds),
       metric('cancelledCount',p=>count('passenger_cancelled',p)),metric('unserved',p=>count('no_supply',p))]
    : [metric('trips',p=>p.metrics.counts.completed_by_horizon),metric('wait',p=>p.metrics.p95_pickup_seconds),
       metric('emptyDistance',p=>p.metrics.deadhead_meters/1000),metric('unserved',p=>p.metrics.counts.no_eligible_supply)];
}

// OSM backdrop is geography only. No inferred locations, paths or movement.
// Return null for an uncovered market. Its allocation stays available as a list.
export function mapPoint(center) {
  const {lat,lon}=center||{};
  const y=v=>Math.asinh(Math.tan(v*Math.PI/180));
  if (!Number.isFinite(lat)||!Number.isFinite(lon)||lon<46.26||lon>47.14||lat<24.52||lat>25.05) return null;
  return {x:(lon-46.26)/(47.14-46.26),y:(y(25.05)-y(lat))/(y(25.05)-y(24.52))};
}
