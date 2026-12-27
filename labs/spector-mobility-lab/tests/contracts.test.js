import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {allocate,configure,inspect,integer,progress,reportValid,active} from '../src/contracts.js';
const fixture=name=>JSON.parse(readFileSync(new URL('../../examples/simulation/'+name,import.meta.url)));
test('stable largest-remainder allocation and total conservation',()=>{
  assert.deepEqual(allocate([1,1,1],2),[1,1,0]);
  assert.deepEqual(allocate([0,7,3],7),[0,5,2]);
  for(let i=1;i<1000;i++){const p=allocate([13,44,9,0,3],i);assert.equal(p.reduce((a,b)=>a+b,0),i);assert.equal(p[3],0);}
  assert.throws(()=>allocate([0,0],2));assert.throws(()=>allocate([1],0));
});
test('all source presets are valid and preview preserves exact inputs',()=>{
  for(const name of ['riyadh-airport.json','jeddah-makkah.json','million-requests.json']){
    const initial=fixture(name),v=inspect(initial);
    const updated=configure(initial,{name:initial.name,seed:initial.seed,fleet:v.fleet,requests:v.requests});
    assert.deepEqual(updated,initial);
    const custom=configure(initial,{name:'Lab test',seed:123,fleet:7,requests:1001});
    assert.equal(inspect(custom).requests,1001);assert.equal(inspect(custom).fleet,7);
    assert.deepEqual(custom.routes,initial.routes);assert.deepEqual(custom.tariff,initial.tariff);
  }
});
test('unsafe input and unsupported graph mode rejected',()=>{
  const x=fixture('riyadh-airport.json');
  for(const bad of [-1,0,NaN,Infinity,1.2,'','99999999999999999999'])assert.throws(()=>integer(bad,1,1000000,'invalid'));
  assert.throws(()=>inspect({...x,routes:{kind:'pinned_graph'}}));
  assert.throws(()=>inspect({...x,seed:Number.MAX_SAFE_INTEGER+1}));
  assert.throws(()=>inspect({...x,zones:[]}));
  assert.throws(()=>inspect({...x,name:'<'.repeat(121)}));
});
test('progress and terminal report provenance',()=>{
  const report=fixture('reports/riyadh-airport.report.json');
  const detail={status:'completed',scenario_sha256:report.scenario_sha256,total_requests:report.total_requests,seed:report.seed,fleet_size:report.fleet_size,report};
  assert.ok(reportValid(detail));
  for(const invalid of [{status:'failed'},{scenario_sha256:'wrong'},{total_requests:1},{fleet_size:1},{seed:0},{report:{...report,synthetic:false}},{report:{...report,route_evidence:{kind:'pinned_graph_centroids'}}}])assert.ok(!reportValid({...detail,...invalid}));
  assert.deepEqual(progress({total_requests:100,processed_requests:120}),{max:100,value:100});
  assert.deepEqual(progress(null),{max:1,value:0});
  assert.ok(active({status:'queued'}));assert.ok(active({status:'running'}));assert.ok(!active({status:'completed'}));
});
