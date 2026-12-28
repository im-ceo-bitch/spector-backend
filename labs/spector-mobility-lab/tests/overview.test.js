import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {mapPoint,overviewMetrics,overviewState,evidenceReady,registryValid,sameRun} from '../src/overview.js';

const retained=path=>JSON.parse(readFileSync(new URL('../../docs/mobility-lab/'+path+'.json',import.meta.url)));
const sample=(mode='twin')=>retained('lab-06-evidence/assumed/'+mode);

test('all 14 archived engine receipts: real comparison and matching run identity',()=>{
  const paths=['coarse','twin','contention','generated'].map(name=>'lab-05-evidence/'+name);
  for(const routes of ['assumed','pinned'])for(const mode of ['twin','coarse','all-rejected','benchmark','benchmark-revalue'])paths.push('lab-06-evidence/'+routes+'/'+mode);
  for(const path of paths){
    const d=retained(path);
    assert.equal(registryValid([d],128),true,path);
    assert.equal(overviewState(d,d,null,true),'ready',path);
    const metrics=overviewMetrics(d);
    assert.equal(metrics.length,4,path);
    if(d.benchmark){
      const base=d.report.variants.find(v=>v.arm==='base');
      const completed=base.stats.find(x=>x.metric==='completed');
      assert.equal(metrics[0].spector,completed.spector_mean_milli/1000);
      assert.equal(metrics[0].delta,completed.mean_delta_milli/1000);
      assert.equal(metrics[2].spector,base.stats.find(x=>x.metric==='completed_bps').spector_mean_milli/100000);
      assert.equal(metrics[1].n,base.stats.find(x=>x.metric==='p95_pickup_seconds').n);
    }else if(d.twin){
      const policy=d.report.spector;
      assert.equal(metrics[0].spector,policy.app.completed+policy.street.completed);
      assert.equal(metrics[2].spector,policy.app.passenger_cancelled+policy.street.passenger_cancelled);
    }else{
      assert.equal(metrics[0].spector,d.report.spector.metrics.counts.completed_by_horizon);
      assert.equal(metrics[2].spector,d.report.spector.metrics.deadhead_meters/1000);
    }
  }
});
test('unobserved pickup stays missing, measured zero stays zero',()=>{
  const m=overviewMetrics(sample('all-rejected'));
  assert.equal(m[0].spector,0);
  assert.deepEqual(m[1],{key:'wait',baseline:null,spector:null,delta:null});
});
test('corrupt, nonterminal, foreign, partial, and unknown results are never displayed',()=>{
  for(const mutate of [
    d=>d.scenario.name+='x',d=>d.scenario.seed++,d=>d.report.synthetic=false,
    d=>d.processed_requests--,d=>d.status='cancelled',d=>d.report.report_kind='future',
    d=>d.report.spector.metrics.p95_pickup_seconds=-1,d=>d.report.spector.metrics.counts=null,
    d=>d.report.baseline.metrics.utilization_bps=10001,d=>d.report=null,d=>d.scenario.zones=null,
  ]){
    const d=sample('coarse');mutate(d);assert.equal(evidenceReady(d),false);assert.equal(overviewMetrics(d),null);
  }
  const d=sample();
  for(const row of [{...d,run_id:'other'},{...d,scenario_sha256:'a'.repeat(64)},{...d,seed:2}]){
    assert.equal(sameRun(row,d),false);assert.equal(overviewState(row,d,null,true),'invalid');
  }
});
test('invalid registry snapshots and duplicate IDs are refused',()=>{
  const d=sample();
  for(const rows of [[d,d],[null],{},[{...d,status:'invented'}],[{...d,processed_requests:-1}],[{...d,run_id:'../bad'}]])assert.equal(registryValid(rows,128),false);
  assert.equal(registryValid([d],0),false);assert.equal(registryValid([],128),true);
});
test('loading, empty, failed, active and unavailable have separate states',()=>{
  assert.equal(overviewState(null,null,null,false),'loading');
  assert.equal(overviewState(null,null,null,true),'empty');
  const d=sample();
  assert.equal(overviewState(d,null,d.run_id,true),'unavailable');
  for(const status of ['queued','running','failed','cancelled'])assert.equal(overviewState({...d,status},null,null,true),status);
  assert.equal(overviewState({...d,status:'running',cancellation_requested:true},null,null,true),'cancelling');
});
test('offline map coordinates stay inside the correct bounds and never wrap foreign regions',()=>{
  assert.deepEqual(mapPoint({lat:25.05,lon:46.26}),{x:0,y:0});
  assert.deepEqual(mapPoint({lat:24.52,lon:47.14}),{x:1,y:1});
  const airport=mapPoint({lat:24.96,lon:46.7});
  assert.ok(Math.abs(airport.x-.5)<1e-6 && Math.abs(airport.y-.1701)<.0001);
  for(const p of [null,{}, {lat:21.5,lon:39.2},{lat:24.7,lon:NaN}])assert.equal(mapPoint(p),null);
});
test('do not label another strategy as Spector or report pickup without riders',()=>{
  const rejected=sample('all-rejected');
  rejected.report.spector.p95_pickup_seconds=45;
  assert.equal(overviewMetrics(rejected),null);
  for(const mode of ['coarse','twin']){
    const d=sample(mode);
    const m=d.report.baseline.metrics??d.report.baseline;
    m.p50_pickup_seconds=m.p95_pickup_seconds+1;
    assert.equal(evidenceReady(d),false);
    const other=sample(mode);
    other.report.spector.policy=other.report.baseline.policy;
    assert.equal(evidenceReady(other),false);
  }
});
test('registry and receipt use the same plans even when the scenario digest is unchanged',()=>{
  const d=sample('benchmark');
  const row=structuredClone(d);
  row.benchmark=Object.fromEntries(Object.entries(row.benchmark).reverse());
  assert.equal(sameRun(row,d),true);
  row.benchmark.repetitions++;
  assert.equal(overviewState(row,d,null,true),'invalid');
  for(const key of ['generation','commercial','twin','spatial']){
    assert.equal(sameRun({...d,[key]:{version:999}},d),false);
  }
  const partial={...d,processed_requests:0};
  assert.equal(registryValid([partial],128),false);
  assert.equal(overviewState(partial,d,null,true),'invalid');
});
