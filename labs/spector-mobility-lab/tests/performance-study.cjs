'use strict';
// UI-05. Opt-in, serialized repeatability study for one private schema-6 Lab.
// Start a fresh disposable service with a new 0700 SPECTOR_LAB_PERF_DIR.
// LAB_STUDY_DIR must be a private output directory. Never delete prior runs.
// Each mode needs a separate sandbox. Default "study" writes study.json.
// Debug controls: queue, capacity, rss (SPECTOR_LAB_RSS_LIMIT_MIB=1),
// time (SPECTOR_LAB_TIME_LIMIT_S=1). Set the limit on the worker and test.
// Capacity cancels only its own eight newly submitted jobs.
const assert=require('node:assert/strict');
const {randomUUID}=require('node:crypto');
const fs=require('node:fs');
const path=require('node:path');
const {setTimeout:sleep}=require('node:timers/promises');

const env=process.env,origin=env.LAB_QA_ORIGIN;
const dir=env.LAB_STUDY_DIR,profileDir=env.SPECTOR_LAB_PERF_DIR;
const mode=process.argv[2]??'study';
const levels=[
  {requests:1000,fleet:43,n:5},
  {requests:10000,fleet:425,n:5},
  {requests:100000,fleet:4250,n:5},
  {requests:1000000,fleet:42500,n:3},
];

function preflight(){
  assert.ok(process.argv.length<=3&&['study','queue','capacity','rss','time'].includes(mode),'Invalid study mode');
  if(mode==='rss')assert.equal(env.SPECTOR_LAB_RSS_LIMIT_MIB,'1');
  if(mode==='time')assert.equal(env.SPECTOR_LAB_TIME_LIMIT_S,'1');
  assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
  assert.equal(env.LAB_QA_DISPOSABLE,'yes');
  const db=new URL(env.SPECTOR_LAB_DATABASE_URL);
  assert.ok(['postgres:','postgresql:'].includes(db.protocol));
  assert.equal(db.hostname,'127.0.0.1');
  assert.equal(db.pathname,'/spector_lab_test');
  assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
  assert.equal(env.SPECTOR_LAB_BIND,new URL(origin).host);
  assert.ok(/^[a-f0-9]{64}$/i.test(env.SPECTOR_LAB_TOKEN??''),'Invalid QA token');
  for(const folder of [dir,profileDir]){
    assert.ok(folder&&path.isAbsolute(folder),'An absolute private directory is required');
    const stat=fs.lstatSync(folder);
    assert.ok(stat.isDirectory()&&(stat.mode&0o077)===0&&stat.uid===process.getuid(),'Check directory ownership and permissions');
  }
  assert.notEqual(fs.realpathSync(dir),fs.realpathSync(profileDir));
  assert.deepEqual(fs.readdirSync(profileDir),[],'Start with an empty profile directory');
  for(const name of [mode+'.json','study.json',...levels.map(l=>'first-'+l.requests+'.json')]){
    assert.ok(!fs.existsSync(path.join(dir,name)),'Study output already exists');
  }
}

async function call(endpoint,payload,expected=payload?202:200){
  const response=await fetch(origin+'/v1/lab'+endpoint,{
    method:payload?'POST':'GET',redirect:'error',signal:AbortSignal.timeout(15000),
    headers:{Authorization:'Bearer '+env.SPECTOR_LAB_TOKEN,'Content-Type':'application/json'},
    body:payload&&JSON.stringify(payload),
  });
  if(response.status!==expected)throw Error(endpoint+' HTTP '+response.status);
  if(expected===429)assert.equal(response.headers.get('retry-after'),'3');
  return response.json();
}

function save(name,evidence){
  const json=JSON.stringify(evidence);
  assert.ok(!/bearer|secret|password|token|postgres(?:ql)?:|\/workspace\/|\/Users\/|<\/script/i.test(json),'Unsafe output');
  fs.writeFileSync(path.join(dir,name),json,{flag:'wx',mode:0o600});
}

// A successful SQL finish can become visible slightly before its local sidecar.
async function awaitProfile(row,parseProfiles){
  const file=path.join(profileDir,row.run_id+'.json');
  const deadline=performance.now()+10000;
  let stat;
  while(!(stat=fs.lstatSync(file,{throwIfNoEntry:false}))){
    if(performance.now()>=deadline)throw Error('Worker profile missing for '+row.run_id);
    await sleep(40);
  }
  assert.ok(stat.isFile()&&stat.size>0&&stat.size<=65536);
  const observed=parseProfiles([fs.readFileSync(file,'utf8')],[row]).get(row.run_id);
  assert.ok(observed,'Profile does not match the completed registry row');
  return observed;
}

async function main(){
  preflight();
  const {inspect}=await import('../src/contracts.js');
  const {makeLoad}=await import('../src/performance-series.js');
  const {evidenceReady,registryValid,sameRun}=await import('../src/overview.js');
  const {parseProfiles}=await import('../src/performance-data.js');
  const cfg=await call('/config');
  assert.equal(cfg.runtime_mode,'sandbox');
  assert.equal(cfg.api_version,1);
  assert.equal(cfg.max_workers,1);
  assert.ok(cfg.max_retained>=19);
  assert.ok(cfg.build&&cfg.build!=='unversioned-local-build','Compile with SPECTOR_LAB_BUILD_ID');
  assert.equal(cfg.commercial.currency,'SAR');
  assert.equal(cfg.twin.version,1);
  assert.deepEqual(await call('/runs'),[],'Use a fresh registry');
  const preset=await call('/presets/million-requests');
  assert.deepEqual(inspect(preset),{requests:1000000,fleet:42500,horizon:86400});
  assert.equal(preset.seed,42);

  // Exercise the exact same validated hybrid recipe as the live UI.
  function planFor(requests,warm=false){
    const plan=makeLoad(preset,cfg,requests);
    const {fleet}=levels.find(l=>l.requests===requests);
    assert.deepEqual(inspect(plan.scenario),{requests,fleet,horizon:86400});
    assert.equal(plan.scenario.seed,42);
    assert.deepEqual(plan.twin,cfg.twin.defaults);
    assert.deepEqual(plan.commercial,cfg.commercial.defaults);
    if(requests===1000000)assert.deepEqual(plan.scenario,preset);
    if(warm)plan.scenario.name='Riyadh · Warm-up';
    return plan;
  }

  async function submit(plan){
    const id=randomUUID();
    const row=await call('/runs',{run_id:id,...plan});
    assert.ok(registryValid([row],1)&&row.run_id===id&&row.status==='queued');
    assert.equal(row.total_requests,inspect(plan.scenario).requests);
    assert.equal(row.submitted_build,cfg.build);
    return row;
  }

  async function detail(row,plan){
    const d=await call('/runs/'+row.run_id);
    assert.ok(sameRun(row,d)&&d.status===row.status);
    for(const [k,v] of Object.entries(plan))assert.deepEqual(d[k],v);
    if(row.status==='completed'){
      assert.ok(evidenceReady(d)&&d.report.report_kind==='hybrid_twin');
      assert.equal(d.submitted_build,cfg.build);
      assert.equal(d.execution_build,cfg.build);
      assert.equal(d.processed_requests,row.total_requests);
    }else assert.equal(d.report,null);
    return d;
  }

  if(mode!=='study')return control({cfg,planFor,submit,detail,registryValid,sameRun,parseProfiles});

  const measured=new Map();
  const warm={requests:10000,n:1,warm:true};
  let warmId,worker,previousFinish=0;
  for(const {requests,n,warm:isWarm} of [warm,...levels]){
    const plan=planFor(requests,isWarm);
    let reference;
    for(let i=0;i<n;i++){
      const accepted=await submit(plan);
      const id=accepted.run_id;
      assert.ok(accepted.created_at_ms>=previousFinish,'Unexpected overlapping jobs or clock movement');
      const deadline=performance.now()+930000;
      let row,last=0;
      for(;;){
        await sleep(300);
        const all=await call('/runs');
        assert.ok(registryValid(all,cfg.max_retained));
        assert.equal(all.length,measured.size+(warmId?2:1),'Registry changed during measurement');
        row=all.find(r=>r.run_id===id);
        assert.ok(row&&sameRun(accepted,row)&&row.processed_requests>=last);
        last=row.processed_requests;
        if(row.status==='completed')break;
        assert.ok(['queued','running'].includes(row.status),'Job ended with '+row.status+' / '+row.error_code);
        assert.ok(performance.now()<deadline,'Timed out waiting for worker');
      }
      assert.ok(Number.isSafeInteger(row.started_at_ms)&&Number.isSafeInteger(row.finished_at_ms));
      assert.ok(row.created_at_ms<=row.started_at_ms&&row.started_at_ms<=row.finished_at_ms);
      previousFinish=row.finished_at_ms;
      const d=await detail(row,plan);
      if(requests===1000000){
        // Frozen identifiers from the earlier UI-03 hybrid workload.
        assert.equal(d.scenario_sha256,'a8573614d8a8f15e8a86ebf67a3d86d2ef2de9afdf2bb08aa03fbce05e05cc03');
        assert.equal(d.report.workload_sha256,'927ff883d75ea3196c142a06f4cce28298e55c6b69c8f25c1cb65415f3993356');
        assert.equal(d.report.baseline.event_sha256,'b639b8b8dbfeb7b4f7e46c689c4c54e7cd4f8d1b7248ff8420b8559213eb4107');
        assert.equal(d.report.spector.event_sha256,'99834d0a29cde31e0cadcf795a20ffb3327bb9043ad3914cb72cb3ed3d00c1f0');
      }
      const profile=await awaitProfile(row,parseProfiles);
      const settings=[profile.build,profile.platform,profile.arch,profile.debug_assertions,
        profile.time_limit_s,profile.rss_limit_mib];
      if(isWarm)worker=settings;
      else assert.deepEqual(settings,worker,'Worker configuration changed during measurement');
      console.log(isWarm?'WARM-UP':'MEASURE',requests,i+1,
        'queue_ms',row.started_at_ms-row.created_at_ms,'run_ms',row.finished_at_ms-row.started_at_ms,
        'profile_us',profile.elapsed_us,'sampled_peak_kib',profile.peak_rss_kib);
      if(isWarm){warmId=id;continue;}
      if(i===0){
        reference=d;
        save('first-'+requests+'.json',d);
      }else{
        assert.equal(d.scenario_sha256,reference.scenario_sha256);
        assert.deepEqual(d.report,reference.report,'Deterministic report changed between repetitions');
      }
      measured.set(id,{row,profile});
    }
  }
  const registry=await call('/runs');
  assert.ok(registryValid(registry,19)&&registry.some(r=>r.run_id===warmId));
  const rows=registry.filter(r=>r.run_id!==warmId);
  assert.equal(rows.length,18);
  assert.equal(rows.reduce((s,r)=>s+r.total_requests,0),3555000);
  const profiles=rows.map(r=>{
    const item=measured.get(r.run_id);
    assert.ok(item);assert.deepEqual(item.row,r);
    return item.profile;
  });
  save('study.json',{version:1,kind:'lab_performance_study',rows,profiles});
  console.log('PASS 18 measured runs, 3,555,000 synthetic requests, 1 serial worker, warm-up excluded');
}

// Controls are separate from timed repetitions. Simultaneous admissions
// stress the queue only. They are not concurrent passenger connections.
async function control({cfg,planFor,submit,detail,registryValid,sameRun,parseProfiles}){
  assert.equal(cfg.max_pending,8);
  const count=mode==='queue'?3:mode==='capacity'?cfg.max_pending:1;
  const plan=planFor(mode==='queue'?100000:1000000);
  const accepted=await Promise.all(Array.from({length:count},()=>submit(plan)));
  const owned=new Map(accepted.map(r=>[r.run_id,r]));
  assert.equal(owned.size,count);
  const until=performance.now()+120000;
  let rows,maxQueue=0,maxRunning=0,capacityRejected=false;
  for(;;){
    rows=await call('/runs');
    assert.ok(registryValid(rows,count)&&rows.length===count&&
      rows.every(r=>sameRun(owned.get(r.run_id),r)),'Registry changed during control');
    const queued=rows.filter(r=>r.status==='queued'),running=rows.filter(r=>r.status==='running');
    assert.ok(running.length<=1);
    maxQueue=Math.max(maxQueue,queued.length);
    maxRunning=Math.max(maxRunning,running.length);
    if(mode==='capacity'&&running.length&&!capacityRejected){
      assert.equal(queued.length,count-1);
      const problem=await call('/runs',{run_id:randomUUID(),...plan},429);
      assert.equal(problem.code,'capacity');
      capacityRejected=true;
      // Prevent promotion of another queued job before the running one stops.
      const cancel=r=>call('/runs/'+r.run_id+'/cancel',{},200);
      await Promise.all(queued.map(cancel));
      await cancel(running[0]);
    }
    if(!queued.length&&!running.length)break;
    assert.ok(performance.now()<until,'Timed out waiting for control');
    await sleep(50);
  }

  const details=await Promise.all(rows.map(r=>detail(r,plan)));
  const profiles=[];
  if(mode==='queue'){
    assert.ok(rows.every(r=>r.status==='completed'));
    const order=[...rows].sort((a,b)=>a.started_at_ms-b.started_at_ms);
    // Verify overlap of submissions and absence of parallel execution with
    // persisted timestamps, even if a short run fell between polling ticks.
    assert.ok(order.every(r=>r.created_at_ms<order[0].finished_at_ms),'Burst did not fill the queue');
    let last=0;
    for(const r of order){
      assert.ok(Number.isSafeInteger(r.started_at_ms)&&Number.isSafeInteger(r.finished_at_ms));
      assert.ok(r.started_at_ms>=last&&r.started_at_ms>=r.created_at_ms&&r.finished_at_ms>r.started_at_ms);
      last=r.finished_at_ms;
    }
    for(const d of details){
      assert.equal(d.scenario_sha256,details[0].scenario_sha256);
      assert.deepEqual(d.report,details[0].report);
    }
    for(const r of rows)profiles.push(await awaitProfile(r,parseProfiles));
  }else{
    if(mode==='capacity'){
      assert.ok(capacityRejected&&maxRunning===1);
      assert.equal(rows.filter(r=>r.started_at_ms!==null).length,1);
      assert.ok(rows.every(r=>r.status==='cancelled'&&r.cancellation_requested&&r.error_code===null));
    }else{
      assert.equal(rows[0].status,'failed');
      assert.equal(rows[0].error_code,mode==='rss'?'memory_budget_exceeded':'time_budget_exceeded');
    }
    await sleep(350);
    assert.deepEqual(fs.readdirSync(profileDir),[],'Unexpected profile for incomplete job');
  }
  save(mode+'.json',{version:1,kind:'lab_performance_control',mode,maxQueue,maxRunning,capacityRejected,rows,profiles});
  console.log('PASS',mode,'runs',rows.length,'observed queued/running maxima',maxQueue,maxRunning,
    rows[0].error_code??rows[0].status,capacityRejected?'HTTP 429, Retry-After 3':'');
}

main().catch(e=>{console.error(String(e.message).slice(0,360));process.exitCode=1;});
