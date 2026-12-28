import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {
  runTiming, groupPeers, summarize, validateProfile, parseProfiles,
  MAX_PROFILE_COUNT, MAX_PROFILE_BYTES, MAX_PROFILE_TOTAL_BYTES,
} from '../src/performance-data.js';

const archived = JSON.parse(readFileSync(
  new URL('../../docs/mobility-lab/lab-06-evidence/assumed/twin.json',import.meta.url)));
const uuid = i => '10000000-0000-4000-a000-'+i.toString(16).padStart(12,'0');
function row(i=1,ms=2000) {
  const {report,scenario,...metadata} = archived;
  return structuredClone({...metadata,run_id:uuid(i),created_at_ms:1000,started_at_ms:1250,finished_at_ms:1250+ms});
}
function native(r=row()) {
  return {
    version:1, kind:'lab_worker_profile', run_id:r.run_id, scenario_sha256:r.scenario_sha256,
    build:r.execution_build, platform:'linux', arch:'x86_64', debug_assertions:true,
    total_requests:r.total_requests, time_limit_s:900, rss_limit_mib:64,
    elapsed_us:1_990_500, peak_rss_kib:64*1024, cpu_ms:1890,
    samples:[[0,0,59900],[1_000_000,0,63000],[1_720_000,101,60800],[1_990_500,r.total_requests,61660]],
  };
}
const bundle = profiles => JSON.stringify({version:1,kind:'lab_worker_profiles',profiles});

test('queue and execution are distinct, a shared pair of policy runs counts visits once',()=>{
  const r=row();
  assert.deepEqual(runTiming(r),{queueMs:250,runMs:2000,visitsPerSecond:51});
  assert.deepEqual(runTiming({...r,started_at_ms:1000,finished_at_ms:1001}),
    {queueMs:0,runMs:1,visitsPerSecond:102000});
  assert.deepEqual(runTiming({...r,status:'queued',started_at_ms:null,finished_at_ms:null}),
    {queueMs:null,runMs:null,visitsPerSecond:null});
  assert.deepEqual(runTiming({...r,status:'running',finished_at_ms:null}),
    {queueMs:250,runMs:null,visitsPerSecond:null});
  for (const status of ['failed','cancelled']) {
    assert.deepEqual(runTiming({...r,status}),{queueMs:250,runMs:2000,visitsPerSecond:null});
  }
  for (const patch of [{processed_requests:101},{cancellation_requested:true},{error_code:'failed'},
    {total_requests:0,processed_requests:0},{total_requests:NaN},{total_requests:1_000_001,processed_requests:1_000_001}]) {
    assert.equal(runTiming({...r,...patch}).visitsPerSecond,null);
  }
});

test('missing, reversed, non-finite and sub-millisecond registry clocks leave rates unavailable',()=>{
  for (const times of [{created_at_ms:1251},{finished_at_ms:1250},{finished_at_ms:1249},
    {started_at_ms:NaN},{created_at_ms:null},{created_at_ms:-1},{started_at_ms:'1250'},
    {started_at_ms:1.5},{finished_at_ms:Infinity},{finished_at_ms:8640000000000001}]) {
    const timing = runTiming({...row(),...times});
    assert.equal(timing.runMs,null);
    assert.equal(timing.visitsPerSecond,null);
  }
  assert.deepEqual(runTiming(null),{queueMs:null,runMs:null,visitsPerSecond:null});
});

test('matching runs need a known common build, identical scenario, seed, fleet and all five plans',()=>{
  const a=row(),b=row(2),c=row(3);
  b.twin=Object.fromEntries(Object.entries(b.twin).reverse());
  c.created_at_ms-=10;
  const rows=[c,a,b];
  assert.deepEqual(groupPeers(a,rows).map(r=>r.run_id),rows.map(r=>r.run_id));
  assert.deepEqual(groupPeers(a,[a,a]),[]);
  for (const build of ['unversioned-local-build','unknown',' ',null]) {
    const unlabelled={...a,submitted_build:build,execution_build:build};
    assert.deepEqual(groupPeers(unlabelled,[unlabelled]),[]);
  }
  for (const patch of [
    {execution_build:'other'},{submitted_build:'other'},{execution_build:'other',submitted_build:'other'},
    {scenario_sha256:'c'.repeat(64)},{seed:b.seed+1},{fleet_size:b.fleet_size+1},
    {processed_requests:5,total_requests:5},{generation:{id:'different'}},{twin:null},
    {commercial:{...b.commercial,low_cost_bps:5100}},{benchmark:{repetitions:5}},
    {spatial:{network:{digest:'different'}}},{status:'cancelled'},{finished_at_ms:b.started_at_ms},
  ]) {
    assert.deepEqual(groupPeers(a,[{...b,...patch},a]),[a]);
  }
  const sparse=row(4);delete sparse.twin;
  assert.deepEqual(groupPeers(a,[sparse,a]),[a]);
});

test('median duration and median rate are independent, P95 is nearest rank over timed completions',()=>{
  const invalid=[{...row(),status:'failed'},row(4,0)];
  assert.deepEqual(summarize(invalid),{
    count:0,medianMs:null,p95Ms:null,minMs:null,maxMs:null,medianRate:null,
  });
  assert.deepEqual(summarize([row()]),{
    count:1,medianMs:2000,p95Ms:2000,minMs:2000,maxMs:2000,medianRate:51,
  });
  const values=[row(1,8000),row(2,1000),...invalid];
  const snapshot=structuredClone(values);
  assert.deepEqual(summarize(values),{
    count:2,medianMs:4500,p95Ms:8000,minMs:1000,maxMs:8000,medianRate:(102+12.75)/2,
  });
  assert.deepEqual(values,snapshot);
  const twenty=Array.from({length:20},(_,i)=>row(i+1,20-i));
  assert.equal(summarize(twenty).p95Ms,19);
  assert.equal(summarize([...twenty,row(21,1000)]).p95Ms,20);
  assert.equal(summarize(twenty).medianMs,10.5);
});

test('native traces retain exact worker clocks, skipped peaks and explicit unavailable readings',()=>{
  const r=row(),p=native(r);
  assert.equal(validateProfile(p,r),true);
  assert.equal(validateProfile(p,{...r,finished_at_ms:r.started_at_ms}),true);
  const noGuard={...p,platform:'macos',arch:'aarch64',debug_assertions:false,rss_limit_mib:null,cpu_ms:null};
  const samples=p.samples.map(([t,n])=>[t,n,null]);
  assert.ok(validateProfile({...noGuard,samples},r));
  assert.ok(validateProfile({...noGuard,samples,peak_rss_kib:null},r));
  samples[2][2]=p.peak_rss_kib;
  assert.ok(validateProfile({...noGuard,samples},r));
  delete noGuard.cpu_ms;
  assert.ok(validateProfile(noGuard,r));
  const tiny={...p,elapsed_us:1,cpu_ms:0,samples:[[0,0,1],[1,102,1]]};
  assert.ok(validateProfile(tiny,r));
  const full=Array.from({length:256},(_,i)=>[i, i===255?102:0,100]);
  assert.ok(validateProfile({...p,samples:full,elapsed_us:255},r));
});

test('reject foreign or invalid telemetry, impossible progress, broken clocks and guard violations',()=>{
  const r=row();
  for (const patch of [{run_id:uuid(42)},{scenario_sha256:'a'.repeat(64)},{status:'running'},
    {processed_requests:50},{submitted_build:'changed'},{execution_build:'changed'},{error_code:'interrupted'}]) {
    assert.equal(validateProfile(native(),{...r,...patch}),false);
  }
  for(const edit of [
    p=>p.version++,p=>p.kind='new',p=>p.total_requests++,p=>p.build='another',
    p=>p.extra=true,p=>delete p.debug_assertions,p=>p.platform='../path',p=>p.arch='\n',
    p=>p.cpu_ms=-1,p=>p.cpu_ms=2**53,p=>p.cpu_ms='3',p=>p.cpu_ms=0.5,
    p=>p.time_limit_s=901,p=>p.time_limit_s=1,p=>p.time_limit_s=0,
    p=>p.rss_limit_mib=0,p=>p.rss_limit_mib=1048577,p=>p.rss_limit_mib=63,
    p=>p.peak_rss_kib=62999,p=>p.peak_rss_kib=null,p=>p.elapsed_us++,
    p=>p.elapsed_us=Infinity,p=>p.samples[0][0]=1,p=>p.samples[0][1]=1,
    p=>p.samples[1][2]=null,p=>p.samples[2][2]=0,p=>p.samples[2][1]=103,
    p=>p.samples[2][0]=p.samples[1][0],p=>p.samples[2][1]=0.5,
    p=>p.samples[3][1]--,p=>p.samples[2].push(4),p=>p.samples.shift(),
    p=>p.samples.splice(0,4),p=>p.samples=[...p.samples,...Array(253).fill([1,1,1])],
    p=>{p.samples[1][1]=52;p.samples[2][1]=51;},
  ]) {
    const edited=native();edit(edited);
    assert.equal(validateProfile(edited,r),false,String(edit));
  }
});

test('import is atomic across bundles and native files, with no duplicate JSON keys or duplicate runs',()=>{
  const rows=[row(),row(2),row(3)],p=rows.map(native);
  const first=JSON.stringify(p[0]),second=bundle(p.slice(1));
  const all=parseProfiles([first,second],rows);
  assert.deepEqual([...all],p.map(a=>[a.run_id,a]));
  const escaped=String.raw`{"\u0076ersion":1,`+first.slice(1);
  for (const texts of [[],[first,first],[first,bundle(p)],[bundle([])],[bundle([p[0],p[0]])],
    [second,escaped],[first,'{'],['[]'],['null'],[null],[second,JSON.stringify(native(row(4)))],
    [second.replace('"profiles"', '"version":1,"profiles"')],[second.replace('"version"', '"extra":null,"version"')]]) {
    assert.throws(()=>parseProfiles(texts,rows),Error);
  }
  assert.throws(()=>parseProfiles([first],[rows[0],rows[0]]),Error);
});

test('the import envelope bounds file count, total bytes and per-native-file bytes',()=>{
  const rows=Array.from({length:MAX_PROFILE_COUNT},(_,i)=>row(i+1));
  const p=rows.map(native),single=JSON.stringify(p[0]);
  assert.equal(parseProfiles([bundle(p)],rows).size,MAX_PROFILE_COUNT);
  assert.equal(parseProfiles([single.padEnd(MAX_PROFILE_BYTES)],rows).size,1);
  assert.throws(()=>parseProfiles([single.padEnd(MAX_PROFILE_BYTES+1)],rows));
  assert.throws(()=>parseProfiles([bundle(p).padEnd(MAX_PROFILE_TOTAL_BYTES+1)],rows));
  assert.throws(()=>parseProfiles(Array(MAX_PROFILE_COUNT+1).fill(single),rows));
  assert.throws(()=>parseProfiles([bundle([...p,p[0]])],rows));
});
