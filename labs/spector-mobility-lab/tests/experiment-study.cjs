'use strict';
// UI-04 paired experiment harness. Disposable loopback Lab only, unaffiliated synthetic data.
// Submits four synthetic jobs. Supply a fresh, disposable schema-6 sandbox.
// Set LAB_STUDY_DIR to an existing, private output directory without prior receipts.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
const env=process.env,dir=env.LAB_STUDY_DIR,origin=env.LAB_QA_ORIGIN;
assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
assert.equal(env.LAB_QA_DISPOSABLE,'yes');
const db=new URL(env.SPECTOR_LAB_DATABASE_URL);
assert.equal(db.hostname,'127.0.0.1');
assert.equal(db.pathname,'/spector_lab_test');
assert.match(origin,/^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.SPECTOR_LAB_BIND,new URL(origin).host);
assert.match(env.SPECTOR_LAB_TOKEN,/^[a-f0-9]{64}$/);
assert.ok(dir && fs.statSync(dir).isDirectory());
const call=async (endpoint,payload)=>{
 const r=await fetch(origin+'/v1/lab'+endpoint,{method:payload?'POST':'GET',headers:{'Authorization':'Bearer '+env.SPECTOR_LAB_TOKEN,'Content-Type':'application/json'},body:payload&&JSON.stringify(payload),redirect:'error',signal:AbortSignal.timeout(15000)});
 if(!r.ok)throw new Error([endpoint,r.status,(await r.text()).slice(0,170)].join(' '));
 return r.json();
};
const studies=[
 // Same eight hours as the 19,000-request case, preserving the ~44.7 requests/vehicle ratio.
 // Two separate stress arms, +25% demand and +15% travel time. No joint arm.
 {id:'airport',name:'Riyadh · Airport pressure',preset:'riyadh-airport',requests:5000,fleet:112,n:10},
 // Repeat UI-03 at the exact original fleet, workload and name over ten consecutive seeds.
 {id:'limited',name:'Riyadh · 25% fleet capacity',preset:'riyadh-airport',requests:19000,fleet:425,n:10,baseOnly:true},
 // 15 requests per initial vehicle across the 24h catalog day, illustrative.
 {id:'pilgrimage',name:'Jeddah–Makkah · Pilgrimage',region:'jeddah_makkah',profile:'pilgrimage_stress',requests:4500,fleet:300,n:12},
 // Non-commercial aggregate control. Inter-city pickups exceed the 900s eligibility limit.
 {id:'corridor',name:'Jeddah–Makkah · Regional corridor',preset:'jeddah-makkah',requests:4500,fleet:1030,n:12,coarse:true}
];
(async()=>{
 const cfg=await call('/config');
 assert.equal(cfg.runtime_mode,'sandbox'); assert.equal(cfg.benchmark.operator_baseline_available,false);
 assert.equal(cfg.benchmark.max_requests,200000);assert.equal(cfg.commercial.currency,'SAR');
 assert.equal((await call('/runs')).length,0);
 const {inspect,configure,generationInput,generatedValid,benchmarkInput,benchmarkVariants}=await import('../src/contracts.js');
 const {evidenceReady}=await import('../src/overview.js');
 const {readExperiment}=await import('../src/experiment-data.js');
 const jobs=[];
 let pairs=0,visits=0;
 for(const spec of studies){
  const {id,name,preset,region,profile,requests,fleet,n,baseOnly,coarse}=spec;
  let scenario,generation;
  if(preset){
   const original=await call('/presets/'+preset);
   assert.equal(original.seed,42);
   scenario=configure(original,{name,requests,fleet,seed:42});
  }else{
   const input=generationInput({name,requests,fleet,seed:42,region,profile,traffic:100});
   const got=await call('/scenarios/generate',input);assert.ok(generatedValid(got,input,cfg.generator));
   scenario=got.scenario;generation=got.generation.reference;
  }
  const benchmark=benchmarkInput({repetitions:n,demand:baseOnly?100:125,traffic:baseOnly?100:115},scenario,cfg.benchmark);
  const data={scenario,generation,benchmark,run_id:crypto.randomUUID()};
  if(!coarse){data.twin=cfg.twin.defaults;data.commercial=cfg.commercial.defaults;}
  const plan=benchmarkVariants(scenario,benchmark);
  assert.ok(plan.total<200000);
  console.log('PLAN',id,JSON.stringify({name,...inspect(scenario),start:42,end:41+n,arms:plan.variants.map(v=>[v.arm,v.requests]),visits:plan.total,tick:scenario.tick_seconds,vehicles:scenario.zones.map(z=>z.initial_vehicles)}));
  jobs.push({spec,plan,data});
  assert.ok(!fs.existsSync(path.join(dir,id+'.json')),id+' exists');
 }
 for(const {spec,plan,data} of jobs){
  const {id,n,coarse}=spec;
  const row=await call('/runs',data);assert.equal(row.run_id,data.run_id);
  const deadline=Date.now()+925000;
  for(;;){
   const q=(await call('/runs')).find(q=>q.run_id===row.run_id);
   assert.ok(q,'missing queued job');assert.equal(q.total_requests,plan.total);
   if(q.status==='completed')break;
   assert.ok(['queued','running'].includes(q.status),id+' '+q.status+' '+q.error_code);
   assert.ok(Date.now()<deadline,'benchmark timeout');
   await new Promise(r=>setTimeout(r,450));
  }
  const d=await call('/runs/'+row.run_id),r=d.report;
  assert.equal(d.status,'completed');assert.equal(d.processed_requests,plan.total);
  assert.deepEqual(d.scenario,data.scenario);assert.deepEqual(d.benchmark,data.benchmark);
  assert.deepEqual(d.commercial,data.commercial??null);assert.deepEqual(d.twin,data.twin??null);
  assert.equal(d.submitted_build,cfg.build);assert.equal(d.execution_build,cfg.build);
  assert.equal(r.report_kind,'paired_benchmark');assert.equal(r.synthetic,true);assert.equal(r.runtime_mode,'sandbox');
  assert.equal(r.operator_baseline_available,false);assert.equal(r.variants.length,plan.variants.length);
  assert.ok(evidenceReady(d),'existing evidence validation failed on '+id);
  assert.ok(readExperiment(d),'experiment reader rejected '+id);
  for(const [index,v] of r.variants.entries()){
   assert.equal(v.arm,plan.variants[index].arm);assert.equal(v.requests_per_seed,plan.variants[index].requests);
   assert.deepEqual(v.pairs.map(p=>p.seed),Array.from({length:n},(_,i)=>42+i));
   if(!coarse){
    assert.equal(v.analysis.version,1);
    const ids=v.analysis.stats.map(q=>q.metric);
    for(const required of ['passenger_cancelled','empty_meters','combined_low_halalas','combined_base_halalas','combined_high_halalas'])assert.ok(ids.includes(required));
    for(const pair of v.pairs)for(const side of ['baseline','spector'])assert.ok(Number.isSafeInteger(pair[side].passenger_cancelled));
   }
   pairs+=v.pairs.length;visits+=v.pairs.length*v.requests_per_seed;
   const metric=(v.analysis?.stats||[]).find(q=>q.metric==='combined_base_halalas');
   const completed=v.stats.find(q=>q.metric==='completed');
   const deltas=coarse?[]:v.pairs.map(p=>p.commercial.spector.cases[1].combined_contribution_halalas-p.commercial.baseline.cases[1].combined_contribution_halalas);
   console.log('OBS',id,v.arm,JSON.stringify({completed:completed.mean_delta_milli/1000,halala_deltas:deltas,commercial:metric}));
  }
  const raw=JSON.stringify(d);
  assert.doesNotMatch(raw,/bearer|secret|password|token|postgres:|\/workspace\/|\/Users\/|<\/script/i);
  fs.writeFileSync(path.join(dir,id+'.json'),raw,{flag:'wx',mode:0o600});
  console.log('PASS',id,Buffer.byteLength(raw),'bytes',d.scenario_sha256,r.experiment_sha256,d.execution_build);
 }
 assert.deepEqual([pairs,visits],[112,703628]);
 console.log('PASS four studies, 112 pairs, 703628 logical request visits');
})().catch(e=>{console.error(e.stack?.slice(0,650));process.exitCode=1});
