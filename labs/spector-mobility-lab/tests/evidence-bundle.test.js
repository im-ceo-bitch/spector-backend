import test from 'node:test';
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync} from 'node:fs';
import {sealEvidence,openEvidence,MAX_RUNS,MAX_BYTES} from '../src/evidence-bundle.js';

function receipt(name='06-evidence/assumed/benchmark'){
  return JSON.parse(readFileSync(new URL('../../docs/mobility-lab/lab-'+name+'.json',import.meta.url)));
}
const digest=data=>createHash('sha256').update(data,'utf8').digest('hex');

test('portable v1 keeps order, all fields, negative outcomes, legacy and pinned reports',async()=>{
  const legacy=['coarse','twin','contention','generated'].map(k=>receipt('05-evidence/'+k));
  const current=['assumed','pinned'].flatMap(region=>
    ['coarse','twin','benchmark','benchmark-revalue','all-rejected'].map(k=>receipt('06-evidence/'+region+'/'+k)));
  for(const details of [legacy,current]){
    const before=structuredClone(details);
    const text=await sealEvidence(details);
    const {sha256,runs,...scope}=JSON.parse(text);
    assert.deepEqual(scope,{format:'spector.lab.evidence.v1',synthetic:true,operator_results:false,scope:'sandbox_only'});
    assert.deepEqual(runs,details);
    const {sha256:_,...sortedPayload}=JSON.parse(text);
    assert.equal(sha256,digest(JSON.stringify(sortedPayload)));
    assert.deepEqual(await openEvidence(text),details);
    assert.deepEqual(before,details);
    assert.equal(await sealEvidence(await openEvidence(text)),text);
  }
});

test('key order and spacing do not change the checksum, array order does',async()=>{
  const a=receipt(),b=receipt('05-evidence/generated');
  const text=await sealEvidence([a,b]);
  const changed=JSON.parse(text);
  changed.runs[0]=Object.fromEntries(Object.entries(a).reverse());
  changed.runs[0].scenario.tariff=Object.fromEntries(Object.entries(a.scenario.tariff).reverse());
  assert.equal(await sealEvidence(changed.runs),text);
  assert.deepEqual(await openEvidence(JSON.stringify(changed,null,2)),[a,b]);
  changed.runs.reverse();
  await assert.rejects(openEvidence(JSON.stringify(changed)));
  assert.notEqual(await sealEvidence(changed.runs),text);
});

test('rejects unknown envelope fields, duplicate or escaped duplicate fields and altered evidence',async()=>{
  const text=await sealEvidence([receipt()]);
  for(const input of [
    null, '{}', '[]', text.slice(1), text+'{}', text.replace('"runs":','"runs":[],"runs":'),
    text.replace('"seed":','"s\\u0065ed":4,"seed":'), text.replace('"synthetic":true','"synthetic":false'),
    text.replace('"operator_results":false','"operator_results":true'),text.replace('sandbox_only','production'),
    text.replace('"format":','"notes":"unverified","format":'),
    text.replace('"sha256":"','"sha256":"0'),text.replace('"completed":','"completed":9'),
    text.replace('"run_id":"','"run_id":"8'),
  ]){
    assert.notEqual(text,input);
    await assert.rejects(openEvidence(input));
  }
});

test('an envelope checksum cannot authorize an inconsistent receipt or a fabricated production scope',async()=>{
  const {sha256:_,...payload}=JSON.parse(await sealEvidence([receipt()]));
  const tampered=()=>JSON.stringify({...payload,sha256:digest(JSON.stringify(payload))});
  payload.operator_results=true;
  await assert.rejects(openEvidence(tampered()));
  payload.operator_results=false;
  payload.runs[0].scenario.max_pickup_seconds++;
  await assert.rejects(openEvidence(tampered()));
});

test('the writer snapshots caller-owned state before asynchronous validation',async()=>{
  const runs=[receipt()],before=structuredClone(runs);
  const promise=sealEvidence(runs);
  runs[0].scenario.name='Changed later';runs.splice(0);
  assert.deepEqual(await openEvidence(await promise),before);
});

test('failed, foreign, unversioned, truncated or out-of-order records cannot be published',async()=>{
  const wrong=[
    d=>{d.status='failed';},d=>{d.error_code='failed';},d=>{d.processed_requests--;},
    d=>{d.cancellation_requested=true;},d=>{d.report.synthetic=false;},d=>{d.report.runtime_mode='live';},
    d=>{d.report.operator_baseline_available=true;},d=>{d.report.engine_version='';},
    d=>{d.execution_build='different';},d=>{d.submitted_build=d.execution_build='unversioned-local-build';},
    d=>{delete d.generation;},d=>{delete d.commercial;},d=>{delete d.spatial;},
    d=>{d.started_at_ms=d.created_at_ms-1;},d=>{d.finished_at_ms=d.started_at_ms-1;},
    d=>{d.created_at_ms=-1;},d=>{d.created_at_ms=1.5;},d=>{d.started_at_ms=null;},
    d=>{d.finished_at_ms=Number.MAX_SAFE_INTEGER;},d=>{d.started_at_ms=NaN;},
    d=>{d.seed++;},d=>{d.report.variants[0].pairs.pop();},
    d=>{d.report.variants[0].stats[0].mean_delta_milli++;},
    d=>{d.report.variants[0].pairs[0].commercial.baseline.cases[0].cost_bps++;},
  ];
  for(const mutate of wrong){
    const bad=receipt();mutate(bad);
    await assert.rejects(sealEvidence([bad]),String(mutate));
  }
});

test('sealing requires consistent native scenario, variant, twin, commercial and pinned input fingerprints',async()=>{
  const fake='f'.repeat(64);
  for(const mutate of [
    d=>{d.scenario.zones[0].name+=' alt';},d=>{d.scenario.phases[0].flows[0].weight++;},
    d=>{d.report.experiment_sha256=fake;},d=>{d.report.twin_sha256=fake;},
    d=>{d.report.commercial.tariff_sha256=fake;},d=>{d.report.commercial.plan_sha256=fake;},
    d=>{d.report.variants.at(-1).pairs.at(-1).scenario_sha256=fake;},
    d=>{d.report.variants[0].route_evidence.plan_sha256=fake;},
    d=>{d.report.variants[0].route_evidence.network.data.anchors[0].pickup_osm_node++;},
    d=>{d.twin.patience_seconds++;},d=>{d.report.plan.extra=1;},
  ]){
    const bad=receipt('06-evidence/pinned/benchmark');mutate(bad);
    await assert.rejects(sealEvidence([bad]),String(mutate));
  }
});

test('rejects unrelated fields, credentials, disguised duplicates and one-sided replay',async()=>{
  for(const mutate of [
    d=>{d.email='test@example.org';},d=>{d.scenario_name='Bearer abcdef';},
    d=>{d.report.baseline.app.customer=4;},d=>{d.report.spector.replay=null;},
    d=>{d.report.commercial.pair.baseline.ledger.api_key='not-allowed';},
    d=>{d.report.baseline.trace[0].reason='a'.repeat(64);},
    d=>{d.report.spector.event_sha256=[d.report.spector.event_sha256];},
    d=>{d.report.baseline.trace[0].reason='<script>';},d=>{d.report.baseline.trace[0].reason='postgres://localhost/x';},
    d=>{d.report.engine_version='\u202Edev';},d=>{d.run_id=d.run_id.toUpperCase();},
  ]){
    const bad=receipt('06-evidence/assumed/twin');mutate(bad);
    await assert.rejects(sealEvidence([bad]),String(mutate));
  }
  const d=receipt();
  await assert.rejects(sealEvidence([d,d]));
  await assert.rejects(sealEvidence([d,{...d,run_id:d.run_id.toUpperCase()}]));
});

test('limits apply in UTF-8 bytes, depth and count before accepting a bundle',async()=>{
  assert.equal(MAX_BYTES,12*1024*1024);assert.equal(MAX_RUNS,12);
  for(const runs of [[],null,{},Array(MAX_RUNS+1).fill(receipt())])await assert.rejects(sealEvidence(runs));
  await assert.rejects(openEvidence('أ'.repeat(MAX_BYTES/2+1)));
  await assert.rejects(openEvidence('['.repeat(17)+']'.repeat(17)));
});
