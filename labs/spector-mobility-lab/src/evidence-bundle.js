// Portable evidence is an offline record, never a job submission. The checksum
// detects changes to a record. It cannot identify or authenticate its author.
import {evidenceReady, registryValid} from './overview.js';
import {benchmarkMetrics, benchmarkVariants, commercialRates, ownEqual, twinCountKeys, twinRates, twinStates, twinTimes} from './contracts.js';
import {RECIPE_FORMAT, uniqueKeys, validateRecipe} from './recipe.js';
import {decodeReplay} from './replay.js';

export const MAX_BYTES=12*1024*1024;
export const MAX_RUNS=12;
const format='spector.lab.evidence.v1';
const header={format,synthetic:true,scope:'sandbox_only',operator_results:false};
const bytes=new TextEncoder();
const check=ok=>{if(!ok)throw new Error('Invalid Spector evidence');};
const record=v=>v!==null&&typeof v==='object'&&Object.getPrototypeOf(v)===Object.prototype;
const hash=v=>typeof v==='string'&&/^[a-f0-9]{64}$/.test(v);
const clock=v=>Number.isSafeInteger(v)&&v>0&&v<=8640000000000000;
const sides=['baseline','spector'];
const integer=n=>Number.isSafeInteger(n)&&n>=0;
const safeString=v=>typeof v==='string'&&v.length<=512&&!/[\p{Cc}\p{Cs}\u202A-\u202E\u2066-\u2069]/u.test(v)&&
  !/(?:\bBearer\s|\bBasic\s+[a-zA-Z0-9+/]{12}|-----BEGIN |(?:postgres(?:ql)?|https?|file):\/\/|(?:password|secret|token|api[_-]?key)\s*[:=]|<\/?[a-z!])/i.test(v);

function fields(v,names){
  const keys=names.split(' ');
  check(record(v)&&Object.keys(v).length===keys.length&&keys.every(k=>Object.hasOwn(v,k)));
}

function bounded(text){
  check(typeof text==='string'&&text.length<=MAX_BYTES&&bytes.encode(text).length<=MAX_BYTES);
  return text;
}

// Canonical form for v1: sort object keys in UTF-16 order, keep array order,
// JSON.stringify primitives without whitespace, then encode UTF-8. Construct
// a fresh tree before any await so the caller cannot change the sealed data.
function canonical(value,key='',depth=0){
  check(depth<=16);
  if(key.endsWith('_sha256'))check(hash(value)||(key==='twin_sha256'&&value===null));
  if(value===null||typeof value==='boolean')return value;
  if(typeof value==='number'){
    check(Number.isFinite(value)&&Math.abs(value)<=Number.MAX_SAFE_INTEGER&&
      (Number.isSafeInteger(value)||key==='lat'||key==='lon'));
    return value;
  }
  if(typeof value==='string'){
    check(safeString(value));
    if(!key.endsWith('_sha256'))check(!/[a-f0-9]{64}/i.test(value));
    return value;
  }
  if(Array.isArray(value)){
    check(value.length<=4096&&Object.keys(value).length===value.length);
    return Array.from(value,v=>canonical(v,'',depth+1));
  }
  check(record(value));
  const keys=Object.keys(value).sort();
  check(keys.length<=64);
  return Object.fromEntries(keys.map(k=>{
    check(/^[a-z][a-z0-9_]{0,63}$/.test(k)&&!['prototype','constructor','password','token','secret','authorization'].includes(k));
    return [k,canonical(value[k],k,depth+1)];
  }));
}

async function sha256(text){
  const digest=await globalThis.crypto.subtle.digest('SHA-256',bytes.encode(text));
  return Array.from(new Uint8Array(digest),b=>b.toString(16).padStart(2,'0')).join('');
}

// Typed Rust input fingerprints use declaration order, unlike the envelope.
// Use the explicit v1 field order after validating a closed recipe. Only lat
// and lon are floats, in a range where both serializers use plain decimals.
function ordered(value,names,nested={}){
  fields(value,names);
  return Object.fromEntries(names.split(' ').map(k=>[k,nested[k]??value[k]]));
}
function scenarioInput(s){
  const leg=l=>l===null?null:ordered(l,'meters seconds');
  const zones=s.zones.map(z=>ordered(z,'id name center initial_vehicles local_pickup local_ride',{
    center:ordered(z.center,'lon lat'),local_pickup:leg(z.local_pickup),local_ride:leg(z.local_ride),
  }));
  const phases=s.phases.map(p=>ordered(p,'name duration_seconds requests traffic_bps flows',{
    flows:p.flows.map(f=>ordered(f,'from to weight')),
  }));
  const routes=s.routes.kind==='assumed'?ordered(s.routes,'kind rows',{rows:s.routes.rows.map(r=>r.map(leg))}):ordered(s.routes,'kind');
  const tariff=ordered(s.tariff,
    'id code version market service_class kind source approval_ref graph_sha256 valid_from_ms valid_until_ms quote_ttl_seconds '+
    'base_halalas per_km_halalas per_minute_halalas booking_halalas fixed_discount_halalas multiplier_bps max_multiplier_bps '+
    'min_halalas max_halalas tax platform_share_bps avoid_tolls',{tax:ordered(s.tariff.tax,'mode vat_bps treatment_ref')});
  return ordered(s,'name seed start_at_ms tick_seconds batch_size max_pickup_seconds pickup_sla_seconds zones phases routes tariff economics',{
    zones,phases,routes,tariff,economics:ordered(s.economics,'cost_per_km_halalas cost_per_busy_hour_halalas'),
  });
}
const nativeHash=input=>sha256(JSON.stringify(input).replace(/([,{]"(?:lon|lat)":\d+)(?=[,}])/g,'$1.0'));

function networkInput(n){
  fields(n,'network_sha256 data');
  const d=n.data;
  const cells=rows=>rows.map(row=>row.map(c=>c.status==='reachable'
    ?ordered(c,'status leg origin_snap_cm destination_snap_cm segments segments_without_posted_speed',{leg:ordered(c.leg,'meters seconds')})
    :ordered(c,'status')));
  return ordered(d,'schema_version graph_sha256 graph_profile source cost_model avoid_tolls anchors pickup passenger',{
    source:ordered(d.source,'region map_release manifest_sha256 dataset upstream_release license attribution'),
    anchors:d.anchors.map(a=>ordered(a,'zone_id pickup_osm_node dropoff_osm_node pickup_e7 dropoff_e7')),
    pickup:cells(d.pickup),passenger:cells(d.passenger),
  });
}

async function inputsMatch(d){
  const {report:r,generation:g,benchmark:b,twin:t,spatial:p,commercial:c}=d;
  const routes=b?r.variants.map(v=>v.route_evidence):[r.route_evidence];
  const network=routes[0].network;
  if(g){
    fields(g,'reference scenario_sha256 dataset_id data_mode route_method license assumptions');
    check(g.assumptions.length>0&&g.assumptions.length<=32&&g.reference.generator_version.length>0);
  }
  // The embedded generator reference and route matrix are checked internally.
  // Only a live Lab can regenerate the catalog or check an installed graph.
  validateRecipe({format:RECIPE_FORMAT,scenario:d.scenario,generation:g?.reference??null,
    benchmark:b,twin:t,spatial:p,commercial:c??null},{
    generator:g?{version:g.reference.generator_version,catalog_sha256:g.reference.catalog_sha256}:null,
    twin:t?{version:1,defaults:t}:null,commercial:c?{version:1,defaults:c}:null,
    spatial:p?{available:true,network}:null,benchmark:b?{available:true,version:1,core_contract:r.core_contract}:null,
  });
  const base=scenarioInput(d.scenario);
  check(await nativeHash(base)===d.scenario_sha256);
  const twin=t?ordered(t,[...twinRates,...twinTimes,'airport_fifo'].join(' ')):null;
  if(twin)check(await nativeHash(twin)===r.twin_sha256);
  const spatial=p?ordered(p,'network_sha256 corridor',{corridor:p.corridor&&ordered(p.corridor,'from to start_phase end_phase extra_bps')}):null;
  if(p){
    const planHash=await nativeHash(spatial);
    check(await nativeHash(networkInput(network))===p.network_sha256);
    for(const route of routes){
      fields(route,'kind network plan plan_sha256 phase_traffic');
      check(route.plan_sha256===planHash&&ownEqual(route.network,network)&&ownEqual(route.plan,p));
      for(const phase of route.phase_traffic)fields(phase,'phase traffic_bps effective_corridor_bps pickup_seconds passenger_seconds eligible_pickup_cells');
    }
  }else for(const route of routes)fields(route,'kind');

  const snapshot=b?r.commercial:r.commercial?.snapshot;
  if(c){
    fields(snapshot,'basis currency plan plan_sha256 synthetic tariff tariff_sha256 version');
    const commercial=ordered(c,['version',...commercialRates,'low_cost_bps','high_cost_bps'].join(' '));
    check(await nativeHash(commercial)===snapshot.plan_sha256&&await nativeHash(base.tariff)===snapshot.tariff_sha256);
  }
  if(!b)return;
  const plan=ordered(b,'version repetitions demand_bps traffic_bps');
  check(ownEqual(b,r.plan));
  let experiment=await nativeHash([r.core_contract,r.baseline_version,base,plan,twin,spatial]);
  if(c)experiment=await nativeHash([experiment,snapshot.plan_sha256,snapshot.tariff_sha256,snapshot.version]);
  check(experiment===r.experiment_sha256);
  const {variants}=benchmarkVariants(d.scenario,b);
  for(const [i,v] of variants.entries()){
    const scenario=scenarioInput(v.scenario);
    for(const pair of r.variants[i].pairs){
      check(await nativeHash({...scenario,seed:pair.seed})===pair.scenario_sha256);
    }
  }
}

const detailKeys='run_id scenario_name scenario_sha256 seed fleet_size total_requests processed_requests status cancellation_requested '+
  'created_at_ms started_at_ms finished_at_ms submitted_build execution_build error_code generation twin spatial benchmark scenario report';
const common='schema_version engine_version runtime_mode synthetic scenario_sha256 seed total_requests fleet_size time_zone';
// The report validators check values and accounting. The export boundary
// additionally closes nested extension points so unrelated data cannot ride
// along in the same object as an otherwise valid report.
const revenue='gross_halalas net_halalas vat_halalas platform_halalas supplier_halalas';
function ledger(value){
  fields(value,'completed empty_meters occupied_meters busy_seconds occupied_seconds fleet_seconds revenue');
  fields(value.revenue,revenue);
  for(const [key,n] of Object.entries(value))if(key!=='revenue')check(integer(n));
  check(Object.values(value.revenue).every(integer));
}
function commercialPair(pair){
  fields(pair,'baseline spector');
  for(const side of sides){
    const policy=pair[side];
    fields(policy,'ledger cases empty_share_bps gross_per_completed_halalas occupied_share_bps utilization_bps');
    ledger(policy.ledger);
    for(const c of policy.cases)fields(c,'busy_halalas combined_contribution_halalas cost_bps distance_halalas fleet_halalas '+
      'platform_contribution_halalas platform_cost_halalas supplier_contribution_halalas');
  }
}
function paired(r,cost){
  const stats='baseline_mean_milli ci95_high_milli ci95_low_milli higher_is_better improved mean_delta_milli metric n sample_sd_milli spector_mean_milli tied worsened';
  for(const p of r.parity)fields(p,'capacity core_matches core_pickup_seconds costs greedy greedy_matches greedy_pickup_seconds name optimized');
  for(const v of r.variants){
    const extended=Object.hasOwn(v,'analysis');
    fields(v,'arm pairs requests_per_seed route_evidence stats'+(extended?' analysis':''));
    for(const stat of v.stats)fields(stat,stats);
    if(extended)for(const stat of v.analysis.stats)fields(stat,stats);
    const keys=benchmarkMetrics.join(' ')+(extended&&r.mode==='hybrid_twin'?' passenger_cancelled':'');
    for(const pair of v.pairs){
      fields(pair,'baseline od_workload_sha256 report_sha256 scenario_sha256 seed spector workload_sha256'+cost);
      for(const side of sides)fields(pair[side],keys);
      if(cost)commercialPair(pair.commercial);
    }
  }
}
function hybrid(p){
  const replay=Object.hasOwn(p,'replay');
  fields(p,'airport_offers airport_queue_wait_seconds_sum app event_count event_sha256 fleet_state_seconds horizon_ledger '+
    'p50_pickup_seconds p95_pickup_seconds policy snapshots street trace'+(replay?' replay':''));
  for(const channel of [p.app,p.street])fields(channel,twinCountKeys.join(' '));
  for(const frame of p.snapshots){
    fields(frame,'second available_by_zone fleet');
    fields(frame.fleet,twinStates.join(' ')+' airport_idle');
  }
  for(const event of p.trace)fields(event,'second vehicle_id request_id zone from to reason');
  ledger(p.horizon_ledger);
}

const counts='requests assigned completed_by_horizon in_flight_at_horizon no_passenger_route no_eligible_supply pickup_sla_met';
function coarse(p,s){
  fields(p,'metrics peak_busy_vehicles phases policy zones');
  const m=p.metrics;
  fields(m,'assignment_rate_bps busy_vehicle_seconds_in_horizon completed_money counts deadhead_meters horizon_ledger '+
    'mean_pickup_seconds p50_pickup_seconds p95_pickup_seconds passenger_meters pickup_sla_rate_bps projected_money utilization_bps');
  fields(m.counts,counts);
  check(Object.values(m.counts).every(integer)&&integer(p.peak_busy_vehicles)&&integer(m.passenger_meters)&&integer(m.busy_vehicle_seconds_in_horizon));
  if(m.counts.assigned)check(integer(m.mean_pickup_seconds)&&integer(m.pickup_sla_rate_bps)&&m.pickup_sla_rate_bps<=10000);
  else check(m.mean_pickup_seconds===null&&m.pickup_sla_rate_bps===null);
  ledger(m.horizon_ledger);
  for(const money of [m.completed_money,m.projected_money]){
    fields(money,revenue+' estimated_variable_cost_halalas supplier_contribution_halalas');
    check(Object.values(money).every(Number.isSafeInteger));
  }
  check(Array.isArray(p.phases)&&p.phases.length===s.phases.length&&Array.isArray(p.zones)&&p.zones.length===s.zones.length);
  for(const [i,phase] of p.phases.entries()){
    fields(phase,'name start_second end_second counts');
    fields(phase.counts,counts);
    check(phase.name===s.phases[i].name&&phase.counts.requests===s.phases[i].requests&&Object.values(phase.counts).every(integer));
    check(phase.start_second===(p.phases[i-1]?.end_second??0)&&phase.end_second===phase.start_second+s.phases[i].duration_seconds);
  }
  for(const [i,zone] of p.zones.entries()){
    fields(zone,'zone_id origin_counts available_at_horizon');
    fields(zone.origin_counts,counts);
    check(zone.zone_id===s.zones[i].id&&Object.values(zone.origin_counts).every(integer)&&integer(zone.available_at_horizon));
  }
}

function detailShape(d){
  const r=d.report,b=d.benchmark;
  fields(d,detailKeys+(Object.hasOwn(d,'commercial')?' commercial':''));
  // Before LAB-06 the benchmark record carried no commercial column.
  if(!Object.hasOwn(d,'commercial'))check(b&&d.submitted_build.startsWith('lab05-')&&r.variants.every(v=>!Object.hasOwn(v,'analysis')));
  check(d.cancellation_requested===false&&d.error_code===null&&
    [d.created_at_ms,d.started_at_ms,d.finished_at_ms].every(clock)&&
    d.created_at_ms<=d.started_at_ms&&d.started_at_ms<=d.finished_at_ms&&
    typeof d.submitted_build==='string'&&/^[A-Za-z0-9][A-Za-z0-9_.+@/-]{0,255}$/.test(d.submitted_build)&&
    !/^(unknown|unversioned(?:-local-build)?)$/i.test(d.submitted_build)&&d.submitted_build===d.execution_build);
  check(/^[0-9a-f-]{36}$/.test(d.run_id)&&d.run_id!=='00000000-0000-0000-0000-000000000000');
  check(evidenceReady(d)&&r.time_zone==='Asia/Riyadh'&&r.engine_version.trim().length>0);
  const key=d.commercial?' commercial':'';
  if(b){
    paired(r,key);
    fields(r,common+key+' report_kind mode experiment_sha256 plan baseline_version core_contract queue_policy operator_baseline_available twin_sha256 parity variants');
  }else{
    fields(r,common+key+' scenario_name workload_sha256 horizon_seconds route_evidence baseline spector'+
      (d.twin?' report_kind od_workload_sha256 twin twin_sha256':' currency start_at_ms delta'));
    if(key){
      fields(r.commercial,'snapshot pair');
      commercialPair(r.commercial.pair);
    }
    if(d.twin){
      check(decodeReplay(d)!==null);
      for(const side of sides)hybrid(r[side]);
    }else{
      fields(r.delta,'assigned assignment_rate_bps completed_by_horizon deadhead_meters gross_halalas p95_pickup_seconds supplier_contribution_halalas');
      check(r.start_at_ms===d.scenario.start_at_ms);
      for(const side of sides)coarse(r[side],d.scenario);
    }
  }
}

async function validated(runs){
  check(runs.length>=1&&registryValid(runs,MAX_RUNS));
  for(const d of runs){detailShape(d);await inputsMatch(d);}
}

export async function sealEvidence(details){
  check(Array.isArray(details)&&details.length>=1&&details.length<=MAX_RUNS);
  const payload=canonical({...header,runs:details});
  const json=bounded(JSON.stringify(payload));
  await validated(payload.runs);
  return bounded(JSON.stringify({...payload,sha256:await sha256(json)}));
}

export async function openEvidence(text){
  bounded(text);
  const parsed=JSON.parse(text);
  uniqueKeys(text);
  fields(parsed,'format synthetic scope operator_results runs sha256');
  const {sha256:expected,...payload}=parsed;
  check(hash(expected)&&Object.keys(header).every(k=>payload[k]===header[k]));
  check(await sha256(JSON.stringify(canonical(payload)))===expected);
  await validated(payload.runs);
  return payload.runs;
}
