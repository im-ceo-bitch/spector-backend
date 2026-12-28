import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createSeries, makeLoad, scales} from '../src/performance-series.js';
import {validateScenario} from '../src/recipe.js';

const fixture = path => JSON.parse(readFileSync(new URL('../../'+path+'.json',import.meta.url)));
const base = fixture('examples/simulation/million-requests');
const {twin,commercial} = fixture('docs/mobility-lab/lab-06-evidence/assumed/twin');
const config = {max_requests:1_000_000,max_fleet:100_000,
  twin:{version:1,defaults:twin},commercial:{version:1,defaults:commercial}};
const build = 'series-fixture';
const id = i => '10000000-0000-4000-a000-'+String(i).padStart(12,'0');

test('each preset retains the Riyadh route model, control plans and exact phase and fleet totals',()=>{
  const before=structuredClone({base,config});
  const sizes=[[1_000,43],[10_000,425],[100_000,4250],[1_000_000,42500]];
  assert.deepEqual([...scales],sizes);
  for(const [requests,fleet] of sizes){
    const plan=makeLoad(base,{...config,max_requests:requests,max_fleet:fleet},requests);
    const {scenario:s}=plan;
    assert.deepEqual(plan,{scenario:s,twin,commercial});
    assert.deepEqual(validateScenario(s),{requests,fleet,horizon:validateScenario(base).horizon});
    assert.deepEqual(s.phases.map(p=>p.requests),[requests/4,requests/2,requests/4]);
    assert.deepEqual(s.routes,base.routes);
    assert.equal(s.seed,42);
    if(requests===1_000_000)assert.deepEqual(s,base);
    s.zones[0].initial_vehicles++;
    plan.twin.offer_seconds++;
    plan.commercial.low_cost_bps++;
    assert.deepEqual({base,config},before);
  }
});

test('unsupported scales, missing caps and invalid backend plans cannot make a workload',()=>{
  for(const size of [null,0,999,2000,1_000_001,'1000',NaN])assert.throws(()=>makeLoad(base,config,size));
  for(const patch of [{max_requests:999},{max_fleet:42},{max_fleet:undefined},{max_requests:NaN},
    {max_requests:'1000'},{max_fleet:43.5},{commercial:null},{twin:null},{twin:{version:2,defaults:twin}},
    {commercial:{version:1,defaults:{...commercial,low_cost_bps:-1}}}]){
    assert.throws(()=>makeLoad(base,{...config,...patch},1000));
  }
  assert.throws(()=>makeLoad({...base,routes:{kind:'pinned_graph'}},config,1000));
});

// Each POST remains pending until the test delivers its acknowledgement.
// Registry snapshots are delivered independently, without timer assumptions.
function harness(){
  const plan=makeLoad(base,config,1000);
  const posts=[],accepted=[];
  let online=true,seq=0;
  const series=createSeries({
    uuid:()=>id(++seq),available:()=>online,notify:r=>{if(r)accepted.push(r.run_id);},
    submit:body=>new Promise((resolve,reject)=>posts.push({
      body:structuredClone(body),resolve,reject,
    })),
  });
  return {...series,posts,accepted,plan,offline:()=>{online=false;},
    launch:(count=3,size=1000)=>series.start(plan,size,count,build)};
}

function row(post,status='queued',patch={}){
  const {run_id,scenario,twin,commercial}=post.body;
  return {run_id,scenario_name:scenario.name,scenario_sha256:'a'.repeat(64),seed:scenario.seed,
    total_requests:1000,fleet_size:43,processed_requests:status==='completed'?1000:0,
    submitted_build:build,execution_build:status==='queued'?null:build,created_at_ms:1000,
    started_at_ms:status==='queued'?null:1100,finished_at_ms:status==='completed'?2000:null,
    status,cancellation_requested:false,error_code:null,benchmark:null,generation:null,spatial:null,
    twin,commercial,...patch};
}

test('only 1, 3 or 5 sequential submissions run, each with an independent ID and frozen review',async()=>{
  for(const count of [1,3,5]){
    const h=harness(),snapshot=structuredClone(h.plan);
    for(const n of [0,2,4,6,'1',NaN])assert.equal(h.launch(n),false);
    assert.equal(h.launch(count,2000),false);
    assert.equal(h.launch(count),true);
    h.plan.twin.offer_seconds++;
    h.plan.scenario.seed++;
    for(let i=0;i<count;i++){
      const current=h.posts[i];
      assert.deepEqual(current.body,{...snapshot,run_id:id(i+1)});
      assert.deepEqual(h.state(),{phase:'posting',count,done:i,id:id(i+1)});
      h.observe([row(current,'completed')]); // A poll can win the race with POST.
      h.retry();
      assert.equal(h.launch(count),false);
      current.resolve(row(current));
      await Promise.resolve();
      h.observe([row(current),row(current,'completed',{run_id:id(99)})]);
      h.observe([row(current,'running')]);
      assert.deepEqual(h.state(),{phase:'waiting',count,done:i,id:id(i+1)});
      assert.equal(h.posts.length,i+1);
      h.observe([row(current,'completed')]);
      h.observe([row(current,'completed')]); // Old completion must not advance the next POST.
    }
    assert.equal(h.state(),null);
    assert.equal(h.posts.length,count);
    assert.deepEqual(h.accepted,h.posts.map(p=>p.body.run_id));
  }
});

test('explicit retries after transport errors keep the exact payload and idempotency key',async()=>{
  const h=harness();
  h.launch();
  const first=h.posts[0];
  h.plan.scenario.name='unreviewed change';
  for(const [i,status] of [0,500,503].entries()){
    h.posts[i].reject({status});
    await Promise.resolve();
    h.observe([]);
    h.observe([row(first,'completed',{run_id:id(99)})]);
    assert.equal(h.state().phase,'uncertain');
    assert.equal(h.posts.length,i+1);
    h.retry();
    h.retry();
    assert.equal(h.posts.length,i+2);
    assert.equal(JSON.stringify(h.posts[i+1].body),JSON.stringify(first.body));
  }
  h.posts.at(-1).resolve(row(first,'completed'));
  await Promise.resolve();
  h.observe([row(first,'completed')]);
  assert.deepEqual(h.state(),{phase:'posting',count:3,done:1,id:id(2)});
  assert.deepEqual(h.posts.at(-1).body,{...first.body,run_id:id(2)});
  assert.deepEqual(h.accepted,[id(1)]);
  h.stop();
});

test('a registry match can recover a lost acknowledgement without a retry and pins the first digest',async()=>{
  for(const phase of ['running','completed']){
    const h=harness();
    h.launch(1);
    const post=h.posts[0];
    post.reject({status:0});
    await Promise.resolve();
    h.observe([row(post,phase)]);
    h.retry();
    if(phase==='running'){
      assert.equal(h.state().phase,'waiting');
      h.observe([row(post,'completed',{scenario_sha256:'b'.repeat(64)})]);
      assert.equal(h.state().phase,'failed');
    }else assert.equal(h.state(),null);
    assert.equal(h.posts.length,1);
  }
});

test('rejections, foreign acknowledgements and inconsistent registry records stop the series',async()=>{
  for(const status of [400,401,409,413,422,429]){
    const h=harness();
    h.launch();
    h.posts[0].reject({status});
    await Promise.resolve();
    assert.equal(h.state().phase,'failed');
    h.retry();
    h.observe([row(h.posts[0],'completed')]);
    assert.equal(h.launch(),false);
    assert.equal(h.posts.length,1);
  }
  const mismatch=[{run_id:id(99)},{submitted_build:'other'},{seed:43},{scenario_name:'edited'},
    {fleet_size:44},{total_requests:1001},{scenario_sha256:'invalid'},{commercial:null},
    {twin:{...twin,offer_seconds:20}},{generation:{}},{spatial:{}},{benchmark:{}}];
  for(const patch of mismatch){
    const h=harness();
    h.launch();
    h.posts[0].resolve(row(h.posts[0],'queued',patch));
    await Promise.resolve();
    assert.equal(h.state().phase,'failed',JSON.stringify(patch));
    assert.deepEqual(h.accepted,[]);
  }
  for(const patch of [...mismatch,null,{execution_build:'other'},{processed_requests:999},
    {scenario_sha256:'b'.repeat(64)},{status:'failed'},{status:'cancelled'},
    {error_code:'interrupted_worker'},{status:'running',cancellation_requested:true}]){
    const h=harness();
    h.launch();
    const post=h.posts[0];
    post.resolve(row(post));
    await Promise.resolve();
    h.observe(patch?[row(post,'completed',patch)]:[]);
    h.observe([row(post,'completed')]);
    assert.equal(h.state().phase,'failed',JSON.stringify(patch));
    assert.equal(h.state().done,0);
    assert.equal(h.posts.length,1);
  }
});

test('a later POST must acknowledge the same scenario digest as the previous repetition',async()=>{
  const h=harness();
  h.launch();
  const first=h.posts[0];
  first.resolve(row(first));
  await Promise.resolve();
  h.observe([row(first,'completed')]);
  const next=h.posts[1];
  next.resolve(row(next,'queued',{scenario_sha256:'b'.repeat(64)}));
  await Promise.resolve();
  assert.deepEqual(h.state(),{phase:'failed',count:3,done:1,id:id(2)});
  assert.deepEqual(h.accepted,[id(1)]);
});

test('stopping and immediately restarting ignores both late success and late failure',async()=>{
  for(const success of [true,false]){
    const h=harness();
    h.launch();
    h.stop();
    h.stop();
    assert.equal(h.state(),null);
    assert.equal(h.launch(1),true);
    const [abandoned,current]=h.posts;
    current.resolve(row(current));
    await Promise.resolve();
    if(success)abandoned.resolve(row(abandoned));
    else abandoned.reject({status:503});
    await Promise.resolve();
    assert.deepEqual(h.state(),{phase:'waiting',count:1,done:0,id:id(2)});
    assert.deepEqual(h.accepted,[id(2)]);
    h.observe([row(abandoned,'completed'),row(current,'completed')]);
    assert.equal(h.state(),null);
    assert.equal(h.posts.length,2);
  }
});

test('no new POST after losing availability before launch, retry or the next repetition',async()=>{
  for(const point of ['launch','retry','repeat']){
    const h=harness();
    if(point!=='launch'){
      h.launch();
      const post=h.posts[0];
      if(point==='retry')post.reject({status:0});
      else post.resolve(row(post));
      await Promise.resolve();
    }
    h.offline();
    if(point==='retry')h.retry();
    else if(point==='repeat')h.observe([row(h.posts[0],'completed')]);
    assert.equal(h.launch(),false);
    assert.equal(h.state(),null);
    assert.equal(h.posts.length,point==='launch'?0:1);
  }
});
