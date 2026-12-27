import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {twinInput,twinConfigValid,twinReportValid,reportValid,twinCountKeys} from '../src/contracts.js';
const params={street_hail_bps:35,driver_reject_bps:5,passenger_cancel_bps:3,pickup_failure_bps:1,initial_offline_bps:8,offer_seconds:15,patience_seconds:600,recovery_seconds:300,airport_fifo:true};
test('twin input uses integer basis points and bounded second values',()=>{
  const c=twinInput(params);assert.equal(c.street_hail_bps,3500);assert.equal(c.pickup_failure_bps,100);assert.ok(twinConfigValid(c));
  assert.ok(twinConfigValid(twinInput({...params,street_hail_bps:0,driver_reject_bps:100})));
  for(const bad of [{street_hail_bps:101},{street_hail_bps:-1},{passenger_cancel_bps:0.5},{offer_seconds:0},{patience_seconds:''},{recovery_seconds:86401}])assert.throws(()=>twinInput({...params,...bad}));
  assert.ok(!twinConfigValid({...c,extra:true}));assert.ok(!twinConfigValid({...c,airport_fifo:'true'}));
});
function detail(){
  // Explicit contract-only fixture; never represents measured or Rust-generated KPIs.
  const scenario=JSON.parse(readFileSync(new URL('../../examples/simulation/riyadh-airport.json',import.meta.url)));
  scenario.phases=[{...scenario.phases[0],duration_seconds:60,requests:3}];
  scenario.zones.forEach((z,i)=>z.initial_vehicles=i===0?2:0);
  const twin=twinInput(params),sha='a'.repeat(64);
  const counts=Object.fromEntries(twinCountKeys.map(k=>[k,0]));
  const fleet={idle:2,offering:0,pickup:0,occupied:0,offline:0,airport_idle:2};
  const policy=policy=>({policy,app:{...counts,requests:2,no_supply:2},street:{...counts,requests:1,no_supply:1},p50_pickup_seconds:null,p95_pickup_seconds:null,
    airport_offers:0,airport_queue_wait_seconds_sum:0,fleet_state_seconds:[120,0,0,0,0],event_count:0,event_sha256:sha,trace:[],
    snapshots:[{second:0,fleet,available_by_zone:[2,0,0,0]},{second:60,fleet,available_by_zone:[2,0,0,0]}]});
  const report={report_kind:'hybrid_twin',schema_version:1,synthetic:true,runtime_mode:'sandbox',route_evidence:{kind:'assumed'},
    scenario_sha256:sha,workload_sha256:sha,od_workload_sha256:sha,twin_sha256:sha,seed:scenario.seed,scenario_name:scenario.name,engine_version:'fixture',time_zone:'Asia/Riyadh',
    fleet_size:2,total_requests:3,horizon_seconds:60,twin,baseline:policy('greedy_nearest_eta_hybrid'),spector:policy('spector_max_cardinality_min_eta_hybrid')};
  // Avoid shared object aliasing in mutations.
  return structuredClone({status:'completed',scenario_sha256:sha,seed:scenario.seed,scenario_name:scenario.name,total_requests:3,fleet_size:2,scenario,twin,report});
}
test('detailed evidence accepts a conserved partition and refuses mismatched mode or provenance',()=>{
  assert.ok(twinReportValid(detail()));assert.ok(reportValid(detail()));
  let x=detail();x.twin=null;assert.ok(!reportValid(x));
  x=detail();x.report.twin={...x.report.twin,street_hail_bps:10000};assert.ok(!reportValid(x));
  x=detail();x.report.scenario_sha256='b'.repeat(64);assert.ok(!reportValid(x));
  x=detail();x.report.spector.app.no_supply=0;assert.ok(!reportValid(x));
  x=detail();x.report.spector.fleet_state_seconds[0]=119;assert.ok(!reportValid(x));
  x=detail();x.report.spector.snapshots[1].fleet.idle=1;assert.ok(!reportValid(x));
  x=detail();x.report.spector.snapshots[1].available_by_zone=[1,0,0,0];assert.ok(!reportValid(x));
  x=detail();x.report.spector.snapshots[1].second=61;assert.ok(!reportValid(x));
  x=detail();x.report.spector.event_count=1;assert.ok(!reportValid(x));
  x=detail();x.report.spector.trace=[{second:0,vehicle_id:9,request_id:null,zone:0,from:'idle',to:'offering',reason:'offer_created'}];x.report.spector.event_count=1;assert.ok(!reportValid(x));
});
