import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {benchmarkInput,benchmarkVariants,benchmarkReportValid,reportValid} from '../src/contracts.js';
const scenario=JSON.parse(readFileSync(new URL('../../examples/simulation/riyadh-airport.json',import.meta.url)));
const config={version:1,available:true,core_contract:'core05-cardinality-eta-age-v1'};
test('bounded seed design, exact one-factor arms and logical visits',()=>{
  const p=benchmarkInput({repetitions:3,demand:125,traffic:110},scenario,config);
  const r=benchmarkVariants(scenario,p);
  assert.deepEqual(r.variants.map(v=>v.arm),['base','demand','traffic']);
  assert.equal(r.total,r.variants.reduce((n,v)=>n+v.requests*3,0));
  assert.equal(r.variants[1].scenario.phases[0].requests,Math.ceil(scenario.phases[0].requests*1.25));
  assert.equal(r.variants[1].scenario.phases[0].traffic_bps,scenario.phases[0].traffic_bps);
  assert.equal(r.variants[2].scenario.phases[0].requests,scenario.phases[0].requests);
  assert.throws(()=>benchmarkInput({repetitions:12,demand:200,traffic:150},scenario,config));
  assert.throws(()=>benchmarkInput({repetitions:2,demand:100,traffic:100},scenario,config));
  assert.throws(()=>benchmarkInput({repetitions:3,demand:100,traffic:100},scenario,{...config,available:false}));
  assert.throws(()=>benchmarkInput({repetitions:3,demand:100,traffic:100},{...scenario,seed:Number.MAX_SAFE_INTEGER},config));
  assert.throws(()=>benchmarkInput({repetitions:3,demand:100,traffic:100},{...scenario,batch_size:17},config));
});
test('optional actual benchmark API receipts: shape, every seed and arithmetic, fail closed', {skip:!process.env.SPECTOR_LAB_TEST_BENCHMARKS},()=>{
  for(const filename of process.env.SPECTOR_LAB_TEST_BENCHMARKS.split(',')){
    const d=JSON.parse(readFileSync(filename));assert.ok(benchmarkReportValid(d),filename);assert.ok(reportValid(d));
    for(const mutate of [
      x=>x.report.variants[0].pairs.pop(), x=>x.report.variants[0].pairs[0].seed++,
      x=>x.report.variants[0].stats[0].mean_delta_milli+=1000,
      x=>x.report.variants[0].stats[0].improved++,
      x=>x.report.variants[0].stats[0].ci95_high_milli+=1000,
      x=>x.report.parity[0].core_matches++,
      x=>x.report.operator_baseline_available=true,x=>x.report.plan.repetitions++,
      x=>x.processed_requests--,x=>x.report.variants[0].pairs[0].baseline.completed_bps++,
      x=>x.benchmark=null,
    ]){const x=structuredClone(d);mutate(x);assert.ok(!benchmarkReportValid(x),filename);}
  }
});
