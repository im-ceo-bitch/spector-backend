// An operator brief is a projection. Keep the original Rust estimators and
// the separate per-pair denominators. Never pool seeds across conditions.
import {overviewMetrics,registryValid} from './overview.js';
import {readExperiment} from './experiment-data.js';
import {inspect} from './contracts.js';

export const money='combined_base_halalas';
export const outcomes=[
  [money,'xpCombo','xpMoney',100,1],
  ['completed','xpTrips','xpUnit',1,1],
  ['passenger_cancelled','xpCancel','xpCancelUnit',1,-1],
  ['no_supply','xpNoSupply','xpOfferUnit',1,-1],
  ['p95_pickup_seconds','xpP95','xpSec',1,-1],
  ['empty_meters','xpKm','xpKmUnit',1000,-1],
  ['busy_bps','xpBusy','xpPp',100,0],
  ['completed_bps','xpRate','xpPp',100,1],
];
const scales=new Map(outcomes.map(([id,label,unit,factor,better])=>[id,{id,label,unit,factor,better}]));

function project(raw){
  const spec=scales.get(raw.id), value=x=>Number.isFinite(x)?x/spec.factor:null;
  const pairs=raw.pairs.map(p=>({seed:p.seed,delta:value(p.delta)}));
  return {...spec,baseline:value(raw.baseline),spector:value(raw.spector),
    delta:value(raw.delta),lo:value(raw.lo),hi:value(raw.hi),n:raw.n,pairs};
}

function singleMetrics(detail,overview){
  const byId=new Map(overview.map(m=>[m.key,m]));
  const r=detail.report;
  const items=[];
  function add(id,a,b){
    items.push(project({id,baseline:a,spector:b,delta:a==null||b==null?null:b-a,n:a==null||b==null?0:1,pairs:[]}));
  }
  const cost=r.commercial?.pair;
  if(cost)add(money,...['baseline','spector'].map(k=>cost[k].cases[1].combined_contribution_halalas));
  for(const [id,key] of [['completed','trips'],['passenger_cancelled','cancelledCount'],['no_supply','unserved'],['p95_pickup_seconds','wait']]){
    const row=byId.get(key);if(row)add(id,row.baseline,row.spector);
  }
  const twin=r.report_kind==='hybrid_twin';
  if(!twin||r.baseline.horizon_ledger&&r.spector.horizon_ledger){
    add('empty_meters',...[r.baseline,r.spector].map(p=>twin?p.horizon_ledger.empty_meters:p.metrics.deadhead_meters));
  }
  if(cost||!twin)add('busy_bps',...['baseline','spector'].map(k=>cost?cost[k].utilization_bps:r[k].metrics.utilization_bps));
  return Object.fromEntries(items.map(m=>[m.id,m]));
}

export function describeEvidence(detail){
  if(!registryValid([detail],1))return null;
  const overview=overviewMetrics(detail);
  if(!overview)return null;
  const paired=detail.report.report_kind==='paired_benchmark';
  const record=paired?readExperiment(detail):null;
  if(paired&&!record)return null;
  const scenario=inspect(detail.scenario,!!detail.spatial);
  const arms=paired?record.arms.map(a=>{
    const visible=outcomes.map(([key])=>a.metrics[key]).filter(Boolean).map(project);
    return {arm:a.arm,requests:a.requests,metrics:Object.fromEntries(visible.map(m=>[m.id,m]))};
  }):[{arm:'base',requests:scenario.requests,metrics:singleMetrics(detail,overview)}];
  return {paired,arms,hybrid:!!detail.twin,spatial:!!detail.spatial,
    hours:scenario.horizon/3600,vehicles:scenario.fleet,seeds:paired?detail.benchmark.repetitions:1,
    defaultMetric:arms[0].metrics[money]?money:'completed'};
}

export function intervalLabel(m,paired){
  if(!m||m.delta===null)return 'xpAbsent';
  if(!paired)return 'evSingle';
  if(m.lo===null||m.hi===null)return 'xpInsufficient';
  if(m.pairs.length&&m.pairs.every(p=>p.delta===0))return 'xpFlat';
  return m.lo>0?'xpAbove':m.hi<0?'xpBelow':'xpOverlap';
}

export function tradeoff(metrics){
  if(metrics.passenger_cancelled?.delta<0&&metrics.no_supply?.delta>0)return 'evTrade';
  if(metrics.completed?.delta>0&&metrics.empty_meters?.delta>0)return 'evDistance';
  const values=Object.values(metrics).filter(m=>m.delta!==null);
  if(values.length&&values.every(m=>m.delta===0))return 'evTied';
  if(metrics[money]?.lo>0)return 'evPromising';
  if(metrics[money]?.hi<0)return 'evNegative';
  return metrics[money]?'evVerify':'evNoMoney';
}
