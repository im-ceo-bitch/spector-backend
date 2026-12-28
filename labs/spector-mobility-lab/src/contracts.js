/** @typedef {{from:number,to:number,weight:number}} Flow */
/** @typedef {{name:string,duration_seconds:number,requests:number,traffic_bps:number,flows:Flow[]}} Phase */
/** @typedef {{id:string,name:string,initial_vehicles:number,center:{lon:number,lat:number}}} Zone */
/** @typedef {{name:string,seed:number,zones:Zone[],phases:Phase[],routes:{kind:string},[key:string]:unknown}} Scenario */
/** @typedef {{run_id:string,status:'queued'|'running'|'completed'|'failed'|'cancelled',scenario_name:string,scenario_sha256:string,seed:number,fleet_size:number,total_requests:number,processed_requests:number,cancellation_requested:boolean,created_at_ms:number,started_at_ms:number|null,finished_at_ms:number|null,execution_build:string|null,error_code:string|null}} Run */
export const active = run => !!run && (run.status === 'queued' || run.status === 'running');
export function integer(value, min, max, label) {
  const n = typeof value === 'number' ? value : Number(value);
  if ((typeof value!=='number' && (typeof value!=='string'||!value.trim())) || !Number.isSafeInteger(n) || n < min || n > max) throw new Error(label);
  return n;
}
/** Preserve totals exactly; stable tie-breaking on input order. No calculation of dispatch KPIs. */
export function allocate(weights, total) {
  integer(total, 1, 1_000_000, 'Invalid total');
  if (!weights.length || weights.some(n => !Number.isSafeInteger(n) || n < 0 || n > 1_000_000)) throw new Error('Invalid weights');
  const sum = weights.reduce((a,b)=>a+b,0);
  if (sum <= 0) throw new Error('Empty allocation');
  const parts = weights.map((n,i) => ({
    i, whole: Math.floor(n*total/sum), remainder: (n*total)%sum
  }));
  let left = total - parts.reduce((a,p)=>a+p.whole,0);
  for (const p of [...parts].sort((a,b)=>b.remainder-a.remainder||a.i-b.i)) {
    if (left<=0) break;
    p.whole++;left--;
  }
  if (left!==0) throw new Error('Allocation failed');
  return parts.map(p=>p.whole);
}
/** Only preliminary UI guards; Rust Scenario::validate is authoritative. */
export function inspect(s, allowPinned=false) {
  if (!s || typeof s!=='object' || Array.isArray(s) || (s.routes?.kind!=='assumed'&&!(allowPinned&&s.routes?.kind==='pinned_graph'))) throw new Error('Expected an assumed or verified pinned route source');
  if (typeof s.name!=='string' || !s.name.trim() || new TextEncoder().encode(s.name).length>120 || /[\u0000-\u001f\u007f]/.test(s.name)) throw new Error('Invalid scenario name');
  integer(s.seed,0,Number.MAX_SAFE_INTEGER,'Invalid seed');
  if (!Array.isArray(s.zones) || s.zones.length<1 || s.zones.length>16 || !Array.isArray(s.phases) || s.phases.length<1 || s.phases.length>24) throw new Error('Invalid zones or phases');
  const fleet=s.zones.reduce((a,z)=>a+integer(z.initial_vehicles,0,100000,'Invalid zone vehicles'),0);
  const requests=s.phases.reduce((a,p)=>a+integer(p.requests,0,1000000,'Invalid phase requests'),0);
  const horizon=s.phases.reduce((a,p)=>a+integer(p.duration_seconds,1,604800,'Invalid phase duration'),0);
  integer(fleet,1,100000,'Invalid fleet total');integer(requests,1,1000000,'Invalid request total');integer(horizon,1,604800,'Invalid horizon');
  if(new TextEncoder().encode(JSON.stringify(s)).length>128*1024) throw new Error('Scenario exceeds 128 KiB');
  return {fleet,requests,horizon};
}
/** @param {Scenario} base */
export function configure(base, values, allowPinned=false) {
  inspect(base,allowPinned);
  const s=structuredClone(base);
  s.name=values.name.trim(); s.seed=integer(values.seed,0,Number.MAX_SAFE_INTEGER,'Invalid seed');
  const counts=allocate(s.phases.map(p=>p.requests),integer(values.requests,1,1000000,'Invalid requests'));
  const fleet=allocate(s.zones.map(z=>z.initial_vehicles),integer(values.fleet,1,100000,'Invalid fleet'));
  s.phases.forEach((p,i)=>p.requests=counts[i]);
  s.zones.forEach((z,i)=>z.initial_vehicles=fleet[i]);
  inspect(s,allowPinned); return s;
}
export function progress(run) {
  if(!run || !Number.isFinite(run.total_requests) || run.total_requests<=0) return {max:1,value:0};
  return {max:run.total_requests,value:Math.max(0,Math.min(run.total_requests,run.processed_requests||0))};
}
export function reportValid(detail) {
  const r=detail?.report;
  if(!commercialReportValid(detail))return false;
  if(r?.report_kind==="paired_benchmark"||detail?.benchmark!=null)return benchmarkReportValid(detail);
  if(r?.report_kind==="hybrid_twin"||detail?.twin!=null)return twinReportValid(detail);
  if (!(detail?.status==='completed' && r?.schema_version===1 && r?.synthetic===true &&
    r?.runtime_mode==='sandbox' && routeEvidenceValid(detail) &&
    r?.scenario_sha256===detail.scenario_sha256 && r?.total_requests===detail.total_requests &&
    r?.fleet_size===detail.fleet_size && r?.seed===detail.seed && r?.currency==='SAR')) return false;
  if(detail.generation!=null&&!generationMatches(detail.generation,detail))return false;
  const hex=/^[a-f0-9]{64}$/;
  if(!hex.test(r.scenario_sha256)||!hex.test(r.workload_sha256)||typeof r.engine_version!=='string')return false;
  const validMetrics=m=>m && m.counts &&
    [m.counts.requests,m.counts.assigned,m.counts.completed_by_horizon,m.counts.in_flight_at_horizon,m.counts.no_eligible_supply,m.counts.no_passenger_route,
     m.assignment_rate_bps,m.deadhead_meters,m.utilization_bps,m.projected_money?.gross_halalas,m.projected_money?.supplier_contribution_halalas].every(Number.isSafeInteger) &&
    (m.p95_pickup_seconds===null||Number.isSafeInteger(m.p95_pickup_seconds)) &&
    m.counts.requests===r.total_requests &&
    m.counts.assigned===m.counts.completed_by_horizon+m.counts.in_flight_at_horizon &&
    m.counts.requests===m.counts.assigned+m.counts.no_eligible_supply+m.counts.no_passenger_route;
  const a=r.baseline?.metrics,b=r.spector?.metrics,d=r.delta;
  return Boolean(validMetrics(a)&&validMetrics(b)&&d&&
    d.assigned===b.counts.assigned-a.counts.assigned&&
    d.completed_by_horizon===b.counts.completed_by_horizon-a.counts.completed_by_horizon&&
    d.assignment_rate_bps===b.assignment_rate_bps-a.assignment_rate_bps&&
    d.deadhead_meters===b.deadhead_meters-a.deadhead_meters&&
    d.gross_halalas===b.projected_money.gross_halalas-a.projected_money.gross_halalas&&
    d.supplier_contribution_halalas===b.projected_money.supplier_contribution_halalas-a.projected_money.supplier_contribution_halalas&&
    d.p95_pickup_seconds===(a.p95_pickup_seconds===null||b.p95_pickup_seconds===null?null:b.p95_pickup_seconds-a.p95_pickup_seconds));
}

/** Validate catalog response enough to populate the UI safely. Server validates the embedded source. */
export function catalogValid(payload, config) {
  const c=payload?.catalog;
  return Boolean(payload?.generator_version===config?.version &&
    /^[a-f0-9]{64}$/.test(payload?.catalog_sha256||'') &&
    payload.catalog_sha256===config?.catalog_sha256 && c?.schema_version===1 && c?.data_mode==='synthetic' &&
    Array.isArray(c.regions)&&c.regions.length===4&&Array.isArray(c.profiles)&&c.profiles.length===5&&
    c.regions.every(r=>typeof r.id==='string'&&typeof r.name_en==='string'&&typeof r.name_ar==='string'&&typeof r.pilgrimage_profile==='boolean')&&
    c.profiles.every(p=>typeof p.id==='string'&&typeof p.name_en==='string'&&typeof p.name_ar==='string'));
}
export function generationInput(values) {
  const name=values.name.trim();
  if(!name||new TextEncoder().encode(name).length>120||/[\u0000-\u001f\u007f]/.test(name)) throw new Error('Invalid scenario name');
  if(!values.region||!values.profile)throw new Error('Select region and profile');
  return {region:values.region,profile:values.profile,name,
    seed:integer(values.seed,0,Number.MAX_SAFE_INTEGER,'Invalid seed'),
    requests:integer(values.requests,1,1000000,'Invalid requests'),
    fleet:integer(values.fleet,1,100000,'Invalid fleet'),
    traffic_scale_bps:integer(values.traffic,75,150,'Invalid traffic scale')*100};
}
export function generationMatches(manifest, detail) {
  const ref=manifest?.reference,i=ref?.input;
  return Boolean(manifest?.data_mode==='synthetic'&&manifest.route_method==='assumed_integer_planar_detour_v1'&&
    manifest.scenario_sha256===detail.scenario_sha256&&/^[a-f0-9]{64}$/.test(manifest.scenario_sha256||'')&&
    /^[a-f0-9]{64}$/.test(ref?.catalog_sha256||'')&&typeof ref?.generator_version==='string'&&
    typeof manifest.dataset_id==='string'&&typeof manifest.license==='string'&&Array.isArray(manifest.assumptions)&&manifest.assumptions.every(a=>typeof a==='string')&&
    i?.seed===detail.seed&&i?.requests===detail.total_requests&&i?.fleet===detail.fleet_size&&i?.name===detail.scenario_name);
}
export function generatedValid(payload,input,config) {
  try {
    const s=payload?.scenario,m=payload?.generation,r=m?.reference;
    const v=inspect(s);
    if(!s.phases.every((p,h)=>Number.isSafeInteger(p.traffic_bps)&&p.traffic_bps>=5000&&p.traffic_bps<=30000&&odMatrix(s,h).length===s.zones.length))return false;
    return v.horizon===86400&&s.phases.length===24&&s.phases.every(p=>p.duration_seconds===3600)&&
      generationMatches(m,{scenario_sha256:m.scenario_sha256,seed:s.seed,total_requests:v.requests,fleet_size:v.fleet,scenario_name:s.name})&&
      r.generator_version===config.version&&r.catalog_sha256===config.catalog_sha256&&
      Object.keys(input).every(k=>r.input[k]===input[k]);
  }catch{return false;}
}
/** Present model weights; this is not a sampled OD count or a dispatch result. */
export function odMatrix(s, hour) {
  inspect(s);integer(hour,0,s.phases.length-1,'Invalid demand hour');
  const phase=s.phases[hour],n=s.zones.length;
  if(!Array.isArray(phase.flows)||phase.flows.length!==n*n)throw new Error('Invalid generated OD matrix');
  const raw=Array.from({length:n},()=>Array(n).fill(null));let sum=0;
  for(const f of phase.flows){
    const a=integer(f.from,0,n-1,'Invalid OD origin'),b=integer(f.to,0,n-1,'Invalid OD destination');
    if(raw[a][b]!==null)throw new Error('Duplicate OD pair');
    const w=integer(f.weight,1,1000000,'Invalid OD weight');raw[a][b]=w;sum+=w;
  }
  return raw.map(row=>row.map(w=>100*w/sum));
}

export const twinRates=['street_hail_bps','driver_reject_bps','passenger_cancel_bps','pickup_failure_bps','initial_offline_bps'];
export const twinTimes=['offer_seconds','patience_seconds','recovery_seconds'];
export const twinCountKeys=['requests','offered','accepted','boarded','completed','no_route','no_supply','driver_rejected','passenger_cancelled','pickup_failed','active_at_horizon'];
export const twinStates=['idle','offering','pickup','occupied','offline'];
export function twinInput(values){
  const config=Object.fromEntries(twinRates.map(k=>[k,integer(values[k],0,100,'Invalid twin percentage')*100]));
  Object.assign(config,{offer_seconds:integer(values.offer_seconds,1,120,'Invalid offer time'),
    patience_seconds:integer(values.patience_seconds,1,3600,'Invalid patience'),
    recovery_seconds:integer(values.recovery_seconds,1,86400,'Invalid recovery'),airport_fifo:values.airport_fifo===true});
  return config;
}
export function twinConfigValid(c){
  return !!c&&typeof c==='object'&&Object.keys(c).length===9&&
    twinRates.every(k=>Number.isSafeInteger(c[k])&&c[k]>=0&&c[k]<=10000)&&
    twinTimes.every((k,i)=>Number.isSafeInteger(c[k])&&c[k]>=1&&c[k]<=[120,3600,86400][i])&&typeof c.airport_fifo==='boolean';
}
/** Evidence guards, not a browser implementation of the Rust engine. */
export function twinReportValid(d){
  if(!commercialReportValid(d))return false;
  const r=d?.report,hex=/^[a-f0-9]{64}$/,nn=x=>Number.isSafeInteger(x)&&x>=0;
  if(!(d?.status==='completed'&&r?.report_kind==='hybrid_twin'&&r.schema_version===1&&r.synthetic===true&&r.runtime_mode==='sandbox'&&routeEvidenceValid(d)&&
    r.scenario_sha256===d.scenario_sha256&&hex.test(r.scenario_sha256)&&r.seed===d.seed&&r.total_requests===d.total_requests&&r.fleet_size===d.fleet_size&&
    r.scenario_name===d.scenario_name&&r.time_zone==='Asia/Riyadh'&&typeof r.engine_version==='string'&&hex.test(r.twin_sha256)&&hex.test(r.workload_sha256)&&hex.test(r.od_workload_sha256)&&
    twinConfigValid(r.twin)&&twinConfigValid(d.twin)&&Object.keys(r.twin).every(k=>r.twin[k]===d.twin[k])&&
    nn(r.horizon_seconds)&&r.horizon_seconds>0&&r.horizon_seconds<=604800)) return false;
  if(d.generation!=null&&!generationMatches(d.generation,d))return false;
  let scenario;try{scenario=inspect(d.scenario,d.spatial!=null);}catch{return false;}
  if(scenario.horizon!==r.horizon_seconds||scenario.fleet!==r.fleet_size||scenario.requests!==r.total_requests)return false;
  const phaseEnds=[0];for(const phase of d.scenario.phases)phaseEnds.push(phaseEnds.at(-1)+phase.duration_seconds);
  const validCounts=c=>!!c&&twinCountKeys.every(k=>nn(c[k])&&c[k]<=r.total_requests)&&
    c.requests===c.completed+c.no_route+c.no_supply+c.driver_rejected+c.passenger_cancelled+c.pickup_failed+c.active_at_horizon&&
    c.offered===c.requests-c.no_route-c.no_supply&&c.accepted<=c.offered&&c.boarded<=c.accepted&&c.completed<=c.boarded;
  const validPolicy=(p,policy)=>{
    if(!(p?.policy===policy&&validCounts(p.app)&&validCounts(p.street)&&p.app.requests+p.street.requests===r.total_requests&&
      nn(p.event_count)&&hex.test(p.event_sha256)&&Array.isArray(p.trace)&&p.trace.length===Math.min(256,p.event_count)&&
      nn(p.airport_offers)&&nn(p.airport_queue_wait_seconds_sum)&&p.airport_offers<=p.app.offered+p.street.offered&&
      [p.p50_pickup_seconds,p.p95_pickup_seconds].every(v=>v===null||nn(v))&&
      Array.isArray(p.fleet_state_seconds)&&p.fleet_state_seconds.length===5&&p.fleet_state_seconds.every(nn)&&p.fleet_state_seconds.reduce((a,b)=>a+b,0)===r.fleet_size*r.horizon_seconds&&
      Array.isArray(p.snapshots)&&p.snapshots.length===phaseEnds.length))return false;
    if(!p.snapshots.every((q,i)=>q?.second===phaseEnds[i]&&q.fleet&&twinStates.every(k=>nn(q.fleet[k]))&&twinStates.reduce((a,k)=>a+q.fleet[k],0)===r.fleet_size&&
      nn(q.fleet.airport_idle)&&q.fleet.airport_idle<=q.fleet.idle&&Array.isArray(q.available_by_zone)&&q.available_by_zone.length===d.scenario.zones.length&&q.available_by_zone.every(nn)&&q.available_by_zone.reduce((a,b)=>a+b,0)===q.fleet.idle))return false;
    const f=p.snapshots.at(-1).fleet;
    return p.app.active_at_horizon+p.street.active_at_horizon===f.offering+f.pickup+f.occupied&&
      p.trace.every((e,i)=>e&&nn(e.second)&&e.second<=r.horizon_seconds&&(i===0||e.second>=p.trace[i-1].second)&&
        nn(e.vehicle_id)&&e.vehicle_id<r.fleet_size&&(e.request_id===null||(nn(e.request_id)&&e.request_id<r.total_requests))&&
        nn(e.zone)&&e.zone<d.scenario.zones.length&&twinStates.includes(e.from)&&twinStates.includes(e.to)&&typeof e.reason==='string');
  };
  return validPolicy(r.baseline,'greedy_nearest_eta_hybrid')&&validPolicy(r.spector,'spector_max_cardinality_min_eta_hybrid')&&
    r.baseline.app.requests===r.spector.app.requests&&r.baseline.street.requests===r.spector.street.requests;
}

const hex64=/^[a-f0-9]{64}$/;
const uint=n=>Number.isSafeInteger(n)&&n>=0;
const positive=n=>uint(n)&&n>0;
const graphPin='fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0';
const sourcePin='821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268';
const zoneIDs=['ruh','north','center','east','south'];
const pair=p=>Array.isArray(p)&&p.length===2&&p.every(Number.isSafeInteger)&&p[0]>=462644897&&p[0]<=473927740&&p[1]>=242981661&&p[1]<=254038792;
function square(rows,n,valid){
  return Array.isArray(rows)&&rows.length===n&&rows.every(row=>Array.isArray(row)&&row.length===n&&row.every(valid));
}
const legValid=l=>!!l&&positive(l.meters)&&positive(l.seconds);
function cellValid(c){
  if(!c||typeof c!=='object')return false;
  if(c.status==='reachable')return legValid(c.leg)&&uint(c.origin_snap_cm)&&c.origin_snap_cm<=8001&&uint(c.destination_snap_cm)&&c.destination_snap_cm<=8001&&positive(c.segments)&&uint(c.segments_without_posted_speed)&&c.segments_without_posted_speed<=c.segments;
  return ['no_origin_snap','no_destination_snap','unreachable','invalid_metrics'].includes(c.status)&&!('leg' in c);
}
export function spatialNetworkValid(network){
  const d=network?.data,n=zoneIDs.length;
  return Boolean(hex64.test(network?.network_sha256||'')&&d?.schema_version===1&&d.graph_sha256===graphPin&&d.graph_profile==='saudi-taxi-v1'&&d.cost_model==='saudi-taxi-static-v1'&&d.avoid_tolls===false&&
    d.source?.region==='sa-riyadh-ruh'&&d.source.map_release==='2026-12-24-map01'&&d.source.manifest_sha256===sourcePin&&d.source.upstream_release==='geofabrik-gcc-261224'&&d.source.dataset==='osm-riyadh'&&d.source.license==='ODbL-1.0'&&typeof d.source.attribution==='string'&&d.source.attribution.includes('OpenStreetMap')&&
    Array.isArray(d.anchors)&&d.anchors.length===n&&d.anchors.every((a,i)=>a?.zone_id===zoneIDs[i]&&pair(a.pickup_e7)&&pair(a.dropoff_e7)&&positive(a.pickup_osm_node)&&positive(a.dropoff_osm_node)&&a.pickup_osm_node!==a.dropoff_osm_node)&&
    new Set(d.anchors.flatMap(a=>[a.pickup_osm_node,a.dropoff_osm_node])).size===2*n&&
    square(d.pickup,n,cellValid)&&square(d.passenger,n,cellValid)&&d.anchors.every((_,i)=>d.pickup[i][i].status==='reachable'&&d.passenger[i][i].status==='reachable'));
}
export function spatialScenarioValid(s,n){
  if(!spatialNetworkValid(n)||s?.routes?.kind!=='pinned_graph'||s.tariff?.graph_sha256!==n.data.graph_sha256||s.tariff?.avoid_tolls!==n.data.avoid_tolls||!Array.isArray(s.zones)||s.zones.length!==n.data.anchors.length)return false;
  return s.zones.every((z,i)=>{
    const a=n.data.anchors[i],p=n.data.pickup[i][i].leg,r=n.data.passenger[i][i].leg;
    return z?.id===a.zone_id&&Math.abs(z.center?.lon-a.pickup_e7[0]/1e7)<1e-7&&Math.abs(z.center?.lat-a.pickup_e7[1]/1e7)<1e-7&&z.local_pickup?.meters===p.meters&&z.local_pickup?.seconds===p.seconds&&z.local_ride?.meters===r.meters&&z.local_ride?.seconds===r.seconds;
  });
}
export function spatialPlanInput(network,scenario,values){
  if(!spatialScenarioValid(scenario,network))throw new Error('Pinned spatial network mismatch');
  let corridor=null;
  if(values.enabled){
    const from=integer(values.from,0,scenario.zones.length-1,'Invalid corridor origin'),to=integer(values.to,0,scenario.zones.length-1,'Invalid corridor destination');
    const start_phase=integer(values.start,0,scenario.phases.length-1,'Invalid corridor start'),end_phase=integer(values.end,0,scenario.phases.length-1,'Invalid corridor end')+1;
    const extra_bps=integer(values.factor,100,200,'Invalid corridor factor')*100;
    if(from===to||start_phase>=end_phase)throw new Error('Invalid directed corridor');
    corridor={from,to,start_phase,end_phase,extra_bps};
  }
  return {network_sha256:network.network_sha256,corridor};
}
function corridorValid(c,s){
  return c===null||!!c&&['from','to','start_phase','end_phase','extra_bps'].every(k=>uint(c[k]))&&
    c.from!==c.to&&c.from<s.zones.length&&c.to<s.zones.length&&c.start_phase<c.end_phase&&c.end_phase<=s.phases.length&&c.extra_bps>=10000&&c.extra_bps<=20000;
}
function planMatches(a,b,s){
  return !!a&&!!b&&a.network_sha256===b.network_sha256&&hex64.test(a.network_sha256)&&corridorValid(a.corridor,s)&&corridorValid(b.corridor,s)&&
    (a.corridor===null?b.corridor===null:b.corridor!==null&&['from','to','start_phase','end_phase','extra_bps'].every(k=>a.corridor[k]===b.corridor[k]));
}
/** Check backend evidence, including its exact traffic-adjusted matrices. */
export function routeEvidenceValid(detail){
  const ev=detail?.report?.route_evidence;
  if(detail?.spatial==null)return ev?.kind==='assumed'&&detail?.scenario?.routes?.kind!=='pinned_graph';
  const s=detail.scenario,p=detail.spatial,n=ev?.network;
  if(!(ev?.kind==='pinned_regional'&&detail.generation==null&&spatialScenarioValid(s,n)&&p.network_sha256===n.network_sha256&&hex64.test(ev.plan_sha256)&&Array.isArray(s.phases)&&planMatches(p,ev.plan,s)&&Array.isArray(ev.phase_traffic)&&ev.phase_traffic.length===s.phases.length))return false;
  const count=s.zones.length;
  return ev.phase_traffic.every((q,i)=>{
    const bps=s.phases[i].traffic_bps,c=p.corridor;
    if(!uint(bps)||bps<5000||bps>30000)return false;
    const active=c&&i>=c.start_phase&&i<c.end_phase,extra=active?Math.ceil(bps*c.extra_bps/10000):null;
    if(q?.phase!==i||q.traffic_bps!==bps||q.effective_corridor_bps!==extra)return false;
    let eligible=0;
    for(const [kind,rows] of [['pickup',q.pickup_seconds],['passenger',q.passenger_seconds]]){
      if(!square(rows,count,x=>x===null||positive(x)))return false;
      for(let a=0;a<count;a++)for(let b=0;b<count;b++){
        const cell=n.data[kind][a][b],factor=active&&a===c.from&&b===c.to?extra:bps;
        const expected=cell.status==='reachable'?Math.ceil(cell.leg.seconds*factor/10000):null;
        if(rows[a][b]!==expected)return false;
        if(kind==='pickup'&&expected!==null&&expected<=s.max_pickup_seconds)eligible++;
      }
    }
    return q.eligible_pickup_cells===eligible;
  });
}

export const benchmarkMetrics=['offered_or_assigned','completed','completed_bps','no_supply','p95_pickup_seconds','busy_bps'];
const benchPlanKeys=['version','repetitions','demand_bps','traffic_bps'];
export function benchmarkVariants(s,p){
  if(!p||p.version!==1||p.repetitions<3||p.repetitions>12||!Number.isSafeInteger(p.repetitions)||!Number.isSafeInteger(s.seed)||s.seed<0||s.seed>Number.MAX_SAFE_INTEGER-p.repetitions+1||(!Number.isSafeInteger(s.batch_size)||s.batch_size<1||s.batch_size>16))throw new Error('Invalid benchmark plan');
  const base=inspect(s,s.routes.kind==='pinned_graph');integer(base.fleet,1,10000,'Benchmark exceeds fleet limit');
  const result=[{arm:'base',scenario:structuredClone(s)}];
  for(const [key,arm,limit] of [['demand_bps','demand',20000],['traffic_bps','traffic',15000]]){
    if(p[key]===null)continue;
    integer(p[key],10100,limit,'Invalid sensitivity factor');
    const v=structuredClone(s);
    for(const phase of v.phases){
      if(arm==='demand')phase.requests=Math.ceil(phase.requests*p[key]/10000);
      else phase.traffic_bps=integer(Math.ceil(phase.traffic_bps*p[key]/10000),5000,30000,'Traffic factor exceeds scenario limit');
    }
    result.push({arm,scenario:v});
  }
  let total=0;
  for(const r of result){r.requests=inspect(r.scenario,r.scenario.routes.kind==='pinned_graph').requests;total+=r.requests*p.repetitions;}
  return {variants:result,total:integer(total,1,200000,'Benchmark exceeds 200,000 paired request visits')};
}
export function benchmarkInput(values,scenario,config){
  if(config?.version!==1||config.available!==true||config.core_contract!=='core05-cardinality-eta-age-v1')throw new Error('Core benchmark unavailable');
  const repetitions=integer(values.repetitions,3,12,'Select 3–12 seeds');
  const factor=(v,max)=>{const n=integer(v,100,max,'Invalid sensitivity factor');return n===100?null:n*100;};
  const p={version:1,repetitions,demand_bps:factor(values.demand,200),traffic_bps:factor(values.traffic,150)};
  const {fleet}=inspect(scenario,scenario.routes.kind==='pinned_graph');
  integer(fleet,1,10000,'Benchmark fleet exceeds 10,000');
  benchmarkVariants(scenario,p);
  return p;
}
const numeric=(n,max=Number.MAX_SAFE_INTEGER)=>Number.isSafeInteger(n)&&n>=0&&n<=max;
function benchOutcome(o,n){
  return o&&numeric(o.offered_or_assigned,n)&&numeric(o.completed,o.offered_or_assigned)&&numeric(o.no_supply,n)&&o.offered_or_assigned+o.no_supply<=n&&o.completed_bps===Math.floor(o.completed*10000/n)&&numeric(o.busy_bps,10000)&&(o.p95_pickup_seconds===null||numeric(o.p95_pickup_seconds,86400));
}
const t95=[12.706205,4.302653,3.182446,2.776445,2.570582,2.446912,2.364624,2.306004,2.262157,2.228139,2.200985];
export function benchStatsValid(q,pairs,metric,higher=!['no_supply','p95_pickup_seconds'].includes(metric)){
  if(!q||q.metric!==metric||q.higher_is_better!==higher)return false;
  const data=pairs.map(p=>[p.baseline[metric],p.spector[metric]]).filter(([a,b])=>a!==null&&b!==null);
  const d=data.map(([a,b])=>b-a),n=d.length;
  if(n>12||!data.every(([a,b])=>Number.isSafeInteger(a)&&Number.isSafeInteger(b))||!d.every(Number.isSafeInteger))return false;
  const up=d.filter(v=>q.higher_is_better?v>0:v<0).length,tie=d.filter(v=>v===0).length;
  if(q.n!==n||q.improved!==up||q.tied!==tie||q.worsened!==n-up-tie)return false;
  const keys=['baseline_mean_milli','spector_mean_milli','mean_delta_milli','sample_sd_milli','ci95_low_milli','ci95_high_milli'];
  if(n===0)return keys.every(k=>q[k]===null);
  // Mirror Rust's signed i128 rescaling before division. Some admissible
  // financial totals lose the final milli-unit when converted to f64 first.
  const count=BigInt(n),sum=values=>values.reduce((x,y)=>x+BigInt(y),0n);
  const meanValid=(key,total)=>Number.isSafeInteger(q[key])&&
    BigInt(q[key])===(total*1000n+(total<0n?-1n:1n)*(count/2n))/count;
  const total=sum(d);
  if(!meanValid(keys[0],sum(data.map(v=>v[0])))||!meanValid(keys[1],sum(data.map(v=>v[1])))||!meanValid(keys[2],total))return false;
  if(n===1)return keys.slice(3).every(k=>q[k]===null);
  // SD and interval use the original unrounded paired mean in f64.
  const near=(key,v)=>Number.isSafeInteger(q[key])&&q[key]===Math.sign(v)*Math.round(Math.abs(v)*1000);
  const mean=Number(total)/n;
  const sd=Math.sqrt(d.reduce((x,v)=>x+(v-mean)**2,0)/(n-1)),margin=t95[n-2]*sd/Math.sqrt(n);
  return near(keys[3],sd)&&near(keys[4],mean-margin)&&near(keys[5],mean+margin);
}
function parityValid(c){
  const expected={cardinality:[1,2,10,31],total_eta:[2,2,110,23],oldest_tie:[1,1,30,30],eta_before_age:[1,1,31,30],unreachable:[0,0,0,0]};
  if(!Array.isArray(c)||c.length!==5||new Set(c.map(v=>v.name)).size!==5)return false;
  return c.every(v=>{
    const exp=expected[v.name];
    if(!exp||!Array.isArray(v.costs)||v.costs.length!==2||!Array.isArray(v.capacity)||v.capacity.length<1||v.capacity.length>2||v.capacity.some(x=>x!==1)||v.costs.some(r=>!Array.isArray(r)||r.length!==v.capacity.length||r.some(c=>c!==null&&!numeric(c,1800))))return false;
    const score=values=>{
      if(!Array.isArray(values)||values.length!==v.costs.length)return null;
      const used=new Set();let count=0,sum=0;
      for(let i=0;i<values.length;i++){const j=values[i];if(j===null)continue;if(!numeric(j,v.capacity.length-1)||used.has(j)||v.costs[i][j]===null)return null;used.add(j);count++;sum+=v.costs[i][j];}
      return [count,sum];
    };
    const g=score(v.greedy),b=score(v.optimized);
    return g&&b&&g[0]===exp[0]&&b[0]===exp[1]&&g[1]===exp[2]&&b[1]===exp[3]&&v.greedy_matches===g[0]&&v.core_matches===b[0]&&v.greedy_pickup_seconds===g[1]&&v.core_pickup_seconds===b[1]&&(v.name!=='oldest_tie'||v.optimized[0]===0);
  });
}
export function benchmarkReportValid(detail){
  if(!commercialReportValid(detail))return false;
  try{
    const r=detail?.report,p=detail?.benchmark,s=detail?.scenario;
    if(!p||!s||detail.status!=='completed'||r?.report_kind!=='paired_benchmark'||r.schema_version!==1||r.synthetic!==true||r.runtime_mode!=='sandbox'||r.baseline_version!=='greedy-nearest-eta-arrival-v1'||r.core_contract!=='core05-cardinality-eta-age-v1'||r.queue_policy!=='saudi-batch-pickup-v1'||r.operator_baseline_available!==false||r.seed!==detail.seed||r.seed!==s.seed||r.scenario_sha256!==detail.scenario_sha256||!hex64.test(r.scenario_sha256)||!hex64.test(r.experiment_sha256)||r.fleet_size!==detail.fleet_size||typeof r.engine_version!=='string'||r.time_zone!=='Asia/Riyadh'||!parityValid(r.parity)||!benchPlanKeys.every(k=>p[k]===r.plan?.[k]))return false;
    const {variants,total}=benchmarkVariants(s,p);
    if(r.total_requests!==total||detail.total_requests!==total||detail.processed_requests!==total||!Array.isArray(r.variants)||r.variants.length!==variants.length)return false;
    const twin=detail.twin!=null;
    if(r.mode!==(twin?'hybrid_twin':'coarse')||(twin?!(twinConfigValid(detail.twin)&&hex64.test(r.twin_sha256)):r.twin_sha256!==null))return false;
    if(detail.generation!=null&&!generationMatches(detail.generation,{...detail,total_requests:variants[0].requests}))return false;
    return r.variants.every((v,i)=>{
      const x=variants[i];
      if(v.arm!==x.arm||v.requests_per_seed!==x.requests||!routeEvidenceValid({...detail,scenario:x.scenario,report:{route_evidence:v.route_evidence}})||!Array.isArray(v.pairs)||v.pairs.length!==p.repetitions||!Array.isArray(v.stats)||v.stats.length!==benchmarkMetrics.length)return false;
      if(i===0&&v.pairs[0].scenario_sha256!==detail.scenario_sha256)return false;
      return v.pairs.every((p,j)=>p.seed===s.seed+j&&[p.scenario_sha256,p.workload_sha256,p.od_workload_sha256,p.report_sha256].every(h=>hex64.test(h))&&benchOutcome(p.baseline,x.requests)&&benchOutcome(p.spector,x.requests))&&v.stats.every((q,k)=>benchStatsValid(q,v.pairs,benchmarkMetrics[k]));
    });
  }catch{return false;}
}

// LAB-06. Exact halala/bps conversion; never silently round user input.
export const commercialRates=['distance_per_km_halalas','busy_per_hour_halalas','fleet_per_hour_halalas','platform_per_completed_halalas'];
const commercialKeys=['version',...commercialRates,'low_cost_bps','high_cost_bps'];
export function commercialPlanValid(p){
  return !!p&&Object.keys(p).length===commercialKeys.length&&p.version===1&&
    commercialRates.every(k=>Number.isSafeInteger(p[k])&&p[k]>=0&&p[k]<=100000)&&
    Number.isSafeInteger(p.low_cost_bps)&&p.low_cost_bps>=5000&&p.low_cost_bps<=10000&&
    Number.isSafeInteger(p.high_cost_bps)&&p.high_cost_bps>=10000&&p.high_cost_bps<=20000;
}
export function commercialInput(values){
  const cents=v=>{
    if(typeof v!=='string'||!/^\d{1,4}(\.\d{1,2})?$/.test(v))throw new Error('Use at most two decimal places');
    const [whole,fraction='']=v.split('.');
    return Number(whole)*100+Number(fraction.padEnd(2,'0'));
  };
  const p={version:1,...Object.fromEntries(commercialRates.map(k=>[k,cents(values[k])])),low_cost_bps:cents(values.low_cost_bps),high_cost_bps:cents(values.high_cost_bps)};
  if(!commercialPlanValid(p))throw new Error('Invalid commercial assumptions');
  return p;
}
export const ownEqual=(a,b)=>{
  if(a===b)return true;
  if(!a||!b||typeof a!=='object'||typeof b!=='object'||Array.isArray(a)!==Array.isArray(b))return false;
  return Object.keys(a).length===Object.keys(b).length&&Object.keys(a).every(k=>Object.hasOwn(b,k)&&ownEqual(a[k],b[k]));
};
const safeNonnegative=n=>Number.isSafeInteger(n)&&n>=0;
function commercialSnapshotValid(s,d){
  return !!s&&s.version===1&&s.synthetic===true&&s.currency==='SAR'&&s.basis==='synthetic_horizon_completion_v1'&&
    commercialPlanValid(s.plan)&&ownEqual(s.plan,d.commercial)&&ownEqual(s.tariff,d.scenario?.tariff)&&hex64.test(s.plan_sha256)&&hex64.test(s.tariff_sha256);
}
function commercialPolicyValid(v,p,completed,busyBps,fleetSeconds,source){
  try{
    const l=v.ledger,r=l.revenue;
    if(![l.completed,l.empty_meters,l.occupied_meters,l.busy_seconds,l.occupied_seconds,l.fleet_seconds,r.gross_halalas,r.net_halalas,r.vat_halalas,r.supplier_halalas,r.platform_halalas].every(safeNonnegative)||
       l.completed!==completed||l.fleet_seconds!==fleetSeconds||l.occupied_seconds>l.busy_seconds||l.busy_seconds>l.fleet_seconds||
       BigInt(r.net_halalas)+BigInt(r.vat_halalas)!==BigInt(r.gross_halalas)||BigInt(r.supplier_halalas)+BigInt(r.platform_halalas)!==BigInt(r.net_halalas)||
       (l.completed===0&&r.gross_halalas!==0)|| (source&&!ownEqual(source,l)))return false;
    const ratio=(n,d,scale=10000n)=>d===0n?null:Number(n*scale/d);
    if(v.empty_share_bps!==ratio(BigInt(l.empty_meters),BigInt(l.empty_meters)+BigInt(l.occupied_meters))||
       v.utilization_bps!==ratio(BigInt(l.busy_seconds),BigInt(l.fleet_seconds))||v.utilization_bps!==busyBps||
       v.occupied_share_bps!==ratio(BigInt(l.occupied_seconds),BigInt(l.fleet_seconds))||
       v.gross_per_completed_halalas!==ratio(BigInt(r.gross_halalas),BigInt(l.completed),1n)||
       !Array.isArray(v.cases)||v.cases.length!==3)return false;
    return [p.low_cost_bps,10000,p.high_cost_bps].every((bps,i)=>{
      const c=v.cases[i],cost=(n,rate,den)=>(n*BigInt(rate)*BigInt(bps)+den*5000n)/(den*10000n);
      if(![c.distance_halalas,c.busy_halalas,c.fleet_halalas,c.platform_cost_halalas].every(safeNonnegative)||
         ![c.supplier_contribution_halalas,c.platform_contribution_halalas,c.combined_contribution_halalas].every(Number.isSafeInteger)||c.cost_bps!==bps)return false;
      const a=cost(BigInt(l.empty_meters)+BigInt(l.occupied_meters),p.distance_per_km_halalas,1000n),
        b=cost(BigInt(l.busy_seconds),p.busy_per_hour_halalas,3600n),
        f=cost(BigInt(l.fleet_seconds),p.fleet_per_hour_halalas,3600n),
        k=cost(BigInt(l.completed),p.platform_per_completed_halalas,1n),
        supplier=BigInt(r.supplier_halalas)-a-b-f,platform=BigInt(r.platform_halalas)-k;
      return BigInt(c.distance_halalas)===a&&BigInt(c.busy_halalas)===b&&BigInt(c.fleet_halalas)===f&&BigInt(c.platform_cost_halalas)===k&&
        BigInt(c.supplier_contribution_halalas)===supplier&&BigInt(c.platform_contribution_halalas)===platform&&BigInt(c.combined_contribution_halalas)===supplier+platform;
    });
  }catch{return false;}
}
export function commercialReportValid(d){
  try{
    const r=d?.report,p=d?.commercial;
    if(p==null)return r?.commercial==null&&(!Array.isArray(r?.variants)||r.variants.every(v=>v.pairs.every(x=>x.commercial==null)));
    if(!commercialPlanValid(p)||!r)return false;
    const horizon=inspect(d.scenario,true).horizon,seconds=d.fleet_size*horizon;
    if(r.report_kind==='paired_benchmark'){
      if(!commercialSnapshotValid(r.commercial,d))return false;
      return r.variants.every(v=>v.pairs.every(x=>['baseline','spector'].every(k=>commercialPolicyValid(x.commercial?.[k],p,x[k].completed,x[k].busy_bps,seconds))));
    }
    if(!commercialSnapshotValid(r.commercial?.snapshot,d))return false;
    return ['baseline','spector'].every(k=>{
      const t=r[k],c=r.commercial.pair?.[k];
      if(r.report_kind==='hybrid_twin'){
        return t.horizon_ledger!=null&&commercialPolicyValid(c,p,t.app.completed+t.street.completed,Math.floor(t.fleet_state_seconds.slice(1,4).reduce((a,b)=>a+b,0)*10000/seconds),seconds,t.horizon_ledger)&&c.ledger.occupied_seconds===t.fleet_state_seconds[3];
      }
      const m=t.metrics;
      return m.horizon_ledger!=null&&commercialPolicyValid(c,p,m.counts.completed_by_horizon,m.utilization_bps,seconds,m.horizon_ledger)&&
        c.ledger.busy_seconds===m.busy_vehicle_seconds_in_horizon&&
        ['gross_halalas','net_halalas','vat_halalas','supplier_halalas','platform_halalas'].every(k=>c.ledger.revenue[k]===m.completed_money[k]);
    });
  }catch{return false;}
}
