import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {commercialInput,commercialPlanValid,commercialReportValid,reportValid} from '../src/contracts.js';
const input={distance_per_km_halalas:'0.65',busy_per_hour_halalas:'18.00',fleet_per_hour_halalas:'4.00',platform_per_completed_halalas:'0.50',low_cost_bps:'80',high_cost_bps:'120'};
test('commercial: exact halala and basis point assumptions',()=>{
  const p=commercialInput(input);
  assert.deepEqual(p,{version:1,distance_per_km_halalas:65,busy_per_hour_halalas:1800,fleet_per_hour_halalas:400,platform_per_completed_halalas:50,low_cost_bps:8000,high_cost_bps:12000});
  for(const x of ['','-1','1.001','1000.01','1e2','NaN'])assert.throws(()=>commercialInput({...input,distance_per_km_halalas:x}));
  assert.throws(()=>commercialInput({...input,high_cost_bps:'99.99'}));
  assert.throws(()=>commercialInput({...input,low_cost_bps:'49.99'}));
  assert.equal(commercialPlanValid({...p,extra:1}),false);
});
test('commercial: no plan cannot masquerade as commercial receipt',()=>{
  assert.ok(commercialReportValid({report:{}}));
  assert.equal(commercialReportValid({report:{commercial:{}}}),false);
  assert.equal(commercialReportValid({commercial:commercialInput(input),report:{}}),false);
});
test('actual commercial HTTP receipts and tamper rejection', {skip:!process.env.SPECTOR_LAB_TEST_COMMERCIAL},()=>{
  for(const file of process.env.SPECTOR_LAB_TEST_COMMERCIAL.split(',')){
    const d=JSON.parse(readFileSync(file));
    assert.ok(commercialReportValid(d),file);assert.ok(reportValid(d),file);
    const pair=x=>x.report.report_kind==='paired_benchmark'?x.report.variants[0].pairs[0].commercial:x.report.commercial.pair;
    const snap=x=>x.report.report_kind==='paired_benchmark'?x.report.commercial:x.report.commercial.snapshot;
    for(const alter of [
      x=>x.commercial.fleet_per_hour_halalas++,
      x=>snap(x).tariff.base_halalas++,
      x=>pair(x).baseline.ledger.completed++,
      x=>pair(x).spector.ledger.revenue.net_halalas++,
      x=>pair(x).spector.cases[1].distance_halalas++,
      x=>pair(x).spector.cases[2].combined_contribution_halalas++,
      x=>pair(x).baseline.utilization_bps++,
      x=>x.commercial=null,
      x=>delete x.report.commercial,
    ]){const x=structuredClone(d);alter(x);assert.equal(reportValid(x),false,file);}
  }
});
