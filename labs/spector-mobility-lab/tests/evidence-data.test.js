import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {describeEvidence,intervalLabel,money,outcomes,tradeoff} from '../src/evidence-data.js';
import {evidenceEN,evidenceAR} from '../src/evidence.js';
import {experimentEN,experimentAR} from '../src/experiment.js';

const receipt=(name,region='assumed')=>JSON.parse(readFileSync(
  new URL('../../docs/mobility-lab/lab-06-evidence/'+region+'/'+name+'.json',import.meta.url)));

test('the report keeps distinct seed populations, native availability and scenario order',()=>{
  const record=receipt('benchmark'),snapshot=structuredClone(record),result=describeEvidence(record);
  assert.equal(result.defaultMetric,'completed');
  assert.equal(result.seeds,3);
  assert.deepEqual(result.arms.map(a=>[a.arm,a.requests]),[['base',102],['demand',129],['traffic',102]]);
  const rows=result.arms[0].metrics;
  assert.equal(rows[money],undefined);
  assert.equal(rows.completed.baseline,75.333);
  assert.equal(rows.completed.n,3);
  assert.deepEqual(rows.completed.pairs.map(p=>p.seed),[606,607,608]);
  assert.equal(intervalLabel(rows.completed,true),'xpFlat');
  assert.equal(rows.completed_bps.baseline,73.85);
  assert.equal(rows.completed_bps.unit,'xpPp');
  assert.equal(rows.busy_bps.baseline,10.04);
  assert.deepEqual(record,snapshot);
  assert.ok(describeEvidence(receipt('benchmark','pinned')).spatial);
  assert.ok(!result.spatial);
});

test('single hybrid uses the horizon ledger and central cost case, with no interval',()=>{
  const x=describeEvidence(receipt('twin')),rows=x.arms[0].metrics;
  assert.equal(x.paired,false);
  assert.equal(x.hybrid,true);
  assert.equal(x.defaultMetric,money);
  assert.equal(rows[money].spector,-112.74);
  assert.equal(rows[money].lo,null);
  assert.equal(rows[money].hi,null);
  assert.equal(rows.empty_meters.spector,79.883);
  assert.equal(rows.busy_bps.baseline,9.84);
  assert.equal(rows.passenger_cancelled.spector,5);
  assert.equal(intervalLabel(rows[money],false),'evSingle');
  assert.equal(tradeoff(rows),'evTied');
});

test('a missing pickup time is not a zero-second pickup or a comparable pair',()=>{
  const metrics=describeEvidence(receipt('all-rejected')).arms[0].metrics;
  const row=metrics.p95_pickup_seconds;
  assert.deepEqual([row.n,row.delta,row.baseline,row.spector],[0,null,null,null]);
  assert.equal(intervalLabel(row,false),'xpAbsent');
  assert.equal(metrics.completed.baseline,0);
  assert.ok(metrics[money].baseline<0);
});

test('coarse runs use their recorded deadhead and exclude unrecorded passenger cancellations',()=>{
  const r=describeEvidence(receipt('coarse')),m=r.arms[0].metrics;
  assert.equal(r.hybrid,false);
  assert.equal(m.empty_meters.baseline,92);
  assert.equal(m.passenger_cancelled,undefined);
  assert.equal(m[money].baseline,-22.43);
  assert.equal(m.p95_pickup_seconds.baseline,248);
});

test('reject invalid rows and incomplete experiments without showing a favourable subset',()=>{
  const d=receipt('benchmark');
  d.report.variants[1].pairs.pop();
  assert.equal(describeEvidence(d),null);
  const t=receipt('twin');
  t.status='running';
  assert.equal(describeEvidence(t),null);
});

test('zero inside or at either interval endpoint cannot trigger an above/below claim',()=>{
  const stat={lo:-2,hi:2,delta:0,pairs:[{delta:1},{delta:-1}]};
  for(const [lo,hi,expected] of [[0,2,'xpOverlap'],[-2,0,'xpOverlap'],[-2,2,'xpOverlap'],
    [1,2,'xpAbove'],[-2,-1,'xpBelow'],[null,null,'xpInsufficient']]){
    assert.equal(intervalLabel({...stat,lo,hi},true),expected);
  }
  assert.equal(intervalLabel({...stat,delta:null},true),'xpAbsent');
});

test('flag service trade-offs ahead of commercial interpretation',()=>{
  const m={[money]:{lo:1,hi:3,delta:2}};
  assert.equal(tradeoff(m),'evPromising');
  assert.equal(tradeoff({...m,passenger_cancelled:{delta:-1},no_supply:{delta:1}}),'evTrade');
  assert.equal(tradeoff({...m,completed:{delta:1},empty_meters:{delta:2}}),'evDistance');
  assert.equal(tradeoff({[money]:{lo:-3,hi:-1,delta:-2}}),'evNegative');
  assert.equal(tradeoff({[money]:{lo:-2,hi:2,delta:1}}),'evVerify');
  assert.equal(tradeoff({completed:{delta:1}}),'evNoMoney');
});

test('language switch covers all headings and every projected unit',()=>{
  assert.deepEqual(Object.keys(evidenceEN).sort(),Object.keys(evidenceAR).sort());
  for(const dict of [experimentEN,experimentAR])for(const [,label,unit] of outcomes){
    assert.ok(dict[label],label);assert.ok(dict[unit],unit);
  }
});
