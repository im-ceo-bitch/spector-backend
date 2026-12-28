import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {duration,phaseSeries,redistribute,reviewCounts,labelsEN,labelsAR} from '../src/studio.js';
import {configure} from '../src/contracts.js';

const load=path=>JSON.parse(readFileSync(new URL('../../'+path+'.json', import.meta.url)));
const base=load('examples/simulation/riyadh-airport');
const phases=base.phases.map(p=>p.requests);
const fleet=base.zones.map(z=>z.initial_vehicles);
const times=base.phases.map(p=>p.traffic_bps/100);

test('Elapsed ranges respect uneven period lengths, partial minutes and multiple days',()=>{
  assert.equal(duration(48*3600+61),'48:01:01');
  const series=phaseSeries(base.phases);
  assert.deepEqual(series.map(p=>[p.start,p.end,p.requests]),[
    ['00:00','02:00',4000],['02:00','06:00',8500],['06:00','08:00',6500],
  ]);
  assert.equal(series[1].time,120);
  assert.equal(phaseSeries([{name:'empty',duration_seconds:30,requests:0,traffic_bps:5001}])[0].time,50.01);
});

test('Manual edits keep directed sparse flows, routes, source inputs and exact hundredths intact',()=>{
  const before=structuredClone(base);
  const edit=redistribute(base,[1,0,2,0],[5,0,7],['50.01','300','119.29']);
  assert.equal(edit.changed,true);
  assert.deepEqual(edit.totals,{fleet:3,requests:12,horizon:28800});
  assert.deepEqual(edit.scenario.phases.map(p=>p.traffic_bps),[5001,30000,11929]);
  assert.deepEqual(edit.scenario.phases.map(p=>p.flows),before.phases.map(p=>p.flows));
  assert.deepEqual(edit.scenario.routes,before.routes);
  assert.deepEqual(base,before);
  assert.equal(redistribute(base,fleet,phases,times).changed,false);
  const resized=configure(edit.scenario,{name:'next',requests:24,fleet:15,seed:0});
  assert.deepEqual(resized.phases.map(p=>p.requests),[10,0,14]);
  assert.deepEqual(resized.zones.map(z=>z.initial_vehicles),[5,0,10,0]);
});

test('Zero totals, overflow, invalid fractions, negative or missing cells cannot be applied',()=>{
  for(const bad of [[0,0,0,0],[-1,1,1,1],[100000,1,0,0],['',1,1,1],[1,2,3],[0.2,2,2,3]]){
    assert.throws(()=>redistribute(base,bad,phases,times));
  }
  for(const bad of [[0,0,0],[1000000,0,1],[1,0],[0,2,'']])assert.throws(()=>redistribute(base,fleet,bad,times));
  for(const bad of [49.99,300.01,'1e2','123.456','',NaN])assert.throws(()=>redistribute(base,fleet,phases,[bad,100,100]));
});

test('Review counts visits per policy, including per-period ceilings and separate arms',()=>{
  assert.deepEqual(reviewCounts({scenario:base}),{visits:19000,pairs:1,variants:[19000],lastSeed:42});
  const scenario=redistribute(base,fleet,[1,1,1],times).scenario;
  const benchmark={version:1,repetitions:3,demand_bps:12500,traffic_bps:12000};
  assert.deepEqual(reviewCounts({scenario,benchmark}),{visits:36,pairs:9,variants:[3,6,3],lastSeed:44});
  const large=load('examples/simulation/million-requests');
  assert.equal(reviewCounts({scenario:large}).visits,1000000);
  assert.throws(()=>reviewCounts({scenario:large,benchmark}));
  const actual=load('docs/mobility-lab/lab-05-evidence/generated');
  assert.equal(reviewCounts(actual).visits,actual.total_requests);
});

test('Manual edits on the recorded pinned network preserve network identity and anchor validation',()=>{
  const d=load('docs/mobility-lab/lab-06-evidence/pinned/twin');
  const network=d.report.route_evidence.network,s=d.scenario;
  const zoneCounts=s.zones.map(z=>z.initial_vehicles);
  zoneCounts[0]+=1;
  const args=[s,zoneCounts,s.phases.map(p=>p.requests),s.phases.map(p=>p.traffic_bps/100)];
  assert.throws(()=>redistribute(...args));
  const edited=redistribute(...args,network);
  assert.equal(edited.totals.fleet,d.fleet_size+1);
  assert.deepEqual(edited.scenario.tariff,s.tariff);
});

test('Studio strings have an English and Arabic translation',()=>{
  assert.deepEqual(Object.keys(labelsEN).sort(),Object.keys(labelsAR).sort());
  for(const text of Object.values(labelsAR))assert.match(text,/\p{Script=Arabic}/u);
});
