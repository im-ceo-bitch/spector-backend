import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {benchmarkMetrics,benchStatsValid} from '../src/contracts.js';
import {evidenceReady} from '../src/overview.js';
import {readExperiment} from '../src/experiment-data.js';

const receipt = name => JSON.parse(readFileSync(
  new URL('../../docs/mobility-lab/lab-'+name+'.json',import.meta.url)));
const costs = ['empty_meters','combined_low_halalas','combined_base_halalas','combined_high_halalas'];
const tied = (metric,mean,n=3) => ({
  metric,higher_is_better:metric.startsWith('combined_'),n,improved:0,tied:n,worsened:0,
  baseline_mean_milli:mean,spector_mean_milli:mean,mean_delta_milli:0,
  sample_sd_milli:0,ci95_low_milli:0,ci95_high_milli:0,
});

// Static unit-test vector. The archived ledgers are unchanged. Only the test
// cancellation counts and explicit v1 summaries are added inside this fixture.
function extended() {
  const d = receipt('06-evidence/assumed/benchmark');
  const means = [
    [87201000,33905000,-10471000,-54846667],
    [108749333,61578333,11090333,-39397667],
    [87099333,31494667,-14098333,-59691333],
  ];
  d.report.variants.forEach((arm,j) => {
    arm.pairs.forEach((p,i) => {
      p.baseline.passenger_cancelled = [2,5,4][i];
      p.spector.passenger_cancelled = [0,5,5][i];
    });
    arm.analysis = {version:1,stats:[{
      metric:'passenger_cancelled',higher_is_better:false,n:3,improved:1,tied:1,worsened:1,
      baseline_mean_milli:3667,spector_mean_milli:3333,mean_delta_milli:-333,
      sample_sd_milli:1528,ci95_low_milli:-4128,ci95_high_milli:3461,
    }, ...costs.map((id,i) => tied(id,means[j][i]))]};
  });
  return d;
}

test('archived paired experiments retain every seed and expose only the original six metrics',()=>{
  const files = ['coarse','twin','contention','generated'].map(name=>'05-evidence/'+name);
  for (const route of ['assumed','pinned']) {
    for (const name of ['benchmark','benchmark-revalue']) files.push('06-evidence/'+route+'/'+name);
  }
  for (const file of files) {
    const d = receipt(file);
    const before = structuredClone(d);
    const view = readExperiment(d);
    assert.ok(view,file);
    assert.equal(view.extended,false);
    assert.equal(view.hybrid,d.twin!=null);
    assert.equal(view.commercial,d.commercial!=null);
    assert.equal(view.arms.length,d.report.variants.length);
    view.arms.forEach(({arm,requests,metrics},index)=>{
      const v=d.report.variants[index];
      assert.equal(arm,v.arm);
      assert.equal(requests,v.requests_per_seed);
      assert.deepEqual(Object.keys(metrics),benchmarkMetrics);
      for (const id of benchmarkMetrics) {
        const m=metrics[id],stat=v.stats.find(s=>s.metric===id);
        assert.equal(m.id,id);
        assert.equal(m.n,stat.n);
        assert.equal(m.baseline,stat.baseline_mean_milli/1000);
        assert.equal(m.spector,stat.spector_mean_milli/1000);
        assert.equal(m.delta,stat.mean_delta_milli/1000);
        assert.deepEqual(m.pairs.map(p=>p.seed),v.pairs.map(p=>p.seed));
      }
    });
    assert.deepEqual(d,before);
  }
});

test('paired deltas remain independently rounded and all three cost cases share the same seeds',()=>{
  const d=extended(),view=readExperiment(d);
  assert.ok(view.extended && view.hybrid && view.commercial);
  const m=view.arms[0].metrics;
  assert.deepEqual(m.passenger_cancelled,{
    id:'passenger_cancelled',baseline:3.667,spector:3.333,delta:-0.333,lo:-4.128,hi:3.461,
    n:3,improved:1,tied:1,worsened:1,pairs:[
      {seed:606,baseline:2,spector:0,delta:-2},
      {seed:607,baseline:5,spector:5,delta:0},
      {seed:608,baseline:4,spector:5,delta:1},
    ],
  });
  assert.equal(m.empty_meters.baseline,87201);
  assert.equal(m.combined_high_halalas.spector,-54846.667);
  assert.equal(m.combined_base_halalas.pairs[0].spector,-11274);
  for (const id of costs) {
    assert.equal(m[id].n,3);
    assert.equal(m[id].tied,3);
    assert.equal(m[id].delta,0);
    assert.equal(m[id].lo,0);
    assert.equal(m[id].hi,0);
  }
});

test('hybrid without cost assumptions exposes cancellations without any monetary result',()=>{
  const d=extended();
  d.commercial=null;
  delete d.report.commercial;
  for (const v of d.report.variants) {
    v.analysis.stats.length=1;
    for (const p of v.pairs) delete p.commercial;
  }
  const view=readExperiment(d);
  assert.equal(view.commercial,false);
  assert.deepEqual(Object.keys(view.arms[0].metrics),[...benchmarkMetrics,'passenger_cancelled']);
});

test('coarse costs have distance and contribution contrasts but no cancellation outcome',()=>{
  const d=extended();
  d.twin=null;
  d.report.twin_sha256=null;
  d.report.mode='coarse';
  for (const v of d.report.variants) {
    v.analysis.stats.shift();
    for (const p of v.pairs) {
      p.workload_sha256=p.od_workload_sha256;
      delete p.baseline.passenger_cancelled;
      delete p.spector.passenger_cancelled;
    }
  }
  const view=readExperiment(d);
  assert.equal(view.hybrid,false);
  assert.deepEqual(Object.keys(view.arms[0].metrics),[...benchmarkMetrics,...costs]);
  d.report.variants[0].pairs[0].baseline.passenger_cancelled=0;
  assert.equal(readExperiment(d),null);
});

test('a partial or inconsistent extension invalidates the entire paired study and its evidence',()=>{
  const original=extended();
  for (const mutate of [
    (v)=>delete v.analysis, v=>v.analysis=null, v=>v.analysis.version=2,
    v=>v.analysis.stats.pop(), v=>v.analysis.stats.reverse(), v=>v.analysis.stats.push(v.analysis.stats[0]),
    v=>v.analysis.stats[1].higher_is_better=true, v=>v.analysis.stats[0].baseline_mean_milli++,
    v=>v.analysis.stats[0].improved++, v=>v.analysis.stats[0].sample_sd_milli--,
    v=>v.analysis.stats[0].ci95_high_milli++, v=>v.analysis.stats[0].ci95_low_milli--,
    v=>v.analysis.stats[0].n--, v=>v.analysis.stats[0].mean_delta_milli--,
    v=>v.analysis.stats[2].spector_mean_milli=Number.MAX_SAFE_INTEGER+1,
    v=>v.pairs[0].spector.passenger_cancelled=-1, v=>delete v.pairs[0].baseline.passenger_cancelled,
    v=>v.pairs[0].spector.passenger_cancelled=v.pairs[0].spector.offered_or_assigned,
    v=>v.pairs[0].commercial.spector.cases[2].combined_contribution_halalas++,
    v=>v.pairs[0].commercial.baseline.ledger.empty_meters++,
  ]) {
    const d=structuredClone(original);
    mutate(d.report.variants[1]);
    assert.equal(evidenceReady(d),false,String(mutate));
    assert.equal(readExperiment(d),null,String(mutate));
  }
});

test('mismatched workloads, nonterminal records, malformed inputs and legacy stray counters are rejected',()=>{
  const original=receipt('05-evidence/twin');
  for (const mutate of [
    d=>d.report.variants[2].pairs[0].workload_sha256='0'.repeat(64),
    d=>d.report.variants[2].pairs[0].od_workload_sha256='a'.repeat(64),
    d=>d.report.variants[1].pairs[1].scenario_sha256=d.report.variants[0].pairs[1].scenario_sha256,
    d=>d.report.variants[0].pairs[0].baseline.passenger_cancelled=0,
    d=>d.report.variants[0].stats[0].mean_delta_milli++,d=>d.execution_build='foreign',
    d=>d.status='running',d=>d.report.synthetic=false,d=>d.processed_requests--,
    d=>d.error_code='interrupted_worker',d=>d.cancellation_requested=true,
    d=>d.report.variants[1].pairs.pop(),d=>d.scenario.phases[0].flows[0].weight=0,
  ]) {
    const d=structuredClone(original);
    mutate(d);
    assert.equal(readExperiment(d),null,String(mutate));
  }
  for (const d of [null,{},receipt('06-evidence/assumed/twin')]) assert.equal(readExperiment(d),null);
});

test('missing P95 pairs remain missing while a comparable singleton has no interval',()=>{
  const d=receipt('05-evidence/twin');
  const v=d.report.variants[0];
  // A hybrid passenger can receive an offer but never board. Mark the fixture
  // incomplete for one side of the first four seeds and retain every raw row.
  for (const p of v.pairs) {
    for (const side of ['baseline','spector']) {
      p[side].completed=0;
      p[side].completed_bps=0;
      p[side].p95_pickup_seconds=side==='baseline' ? 100 : null;
    }
  }
  const stat=id=>v.stats.find(s=>s.metric===id);
  for(const id of ['completed','completed_bps'])Object.assign(stat(id),tied(id,0,5),{higher_is_better:true});
  const q=stat('p95_pickup_seconds');
  Object.assign(q,{n:0,tied:0,improved:0,worsened:0,baseline_mean_milli:null,spector_mean_milli:null,
    mean_delta_milli:null,sample_sd_milli:null,ci95_low_milli:null,ci95_high_milli:null});
  let wait=readExperiment(d).arms[0].metrics.p95_pickup_seconds;
  assert.deepEqual([wait.baseline,wait.spector,wait.delta,wait.lo,wait.hi,wait.n],[null,null,null,null,null,0]);
  assert.equal(wait.pairs.length,5);
  assert.deepEqual(wait.pairs[0],{seed:510,baseline:100,spector:null,delta:null});
  v.pairs.at(-1).spector.p95_pickup_seconds=80;
  Object.assign(q,{n:1,improved:1,baseline_mean_milli:100000,spector_mean_milli:80000,mean_delta_milli:-20000});
  wait=readExperiment(d).arms[0].metrics.p95_pickup_seconds;
  assert.deepEqual([wait.baseline,wait.spector,wait.delta,wait.lo,wait.hi,wait.n],[100,80,-20,null,null,1]);
  q.ci95_low_milli=0;
  assert.equal(readExperiment(d),null);
});

test('large signed integer means retain the last milli-unit across the Rust to JS boundary',()=>{
  const id='combined_high_halalas';
  for (const sign of [1,-1]) {
    const pairs=[0,0,1].map(i=>{
      const value=sign*(4210000000000+i);
      return {baseline:{[id]:value},spector:{[id]:value}};
    });
    const q=tied(id,sign*4210000000000333);
    assert.ok(benchStatsValid(q,pairs,id));
    q.baseline_mean_milli+=sign;
    assert.equal(benchStatsValid(q,pairs,id),false);
  }
});
