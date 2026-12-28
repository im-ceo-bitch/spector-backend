import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {twinCountKeys} from '../src/contracts.js';
import {decodeReplay, locateFrame} from '../src/replay.js';

const fixture = name => JSON.parse(readFileSync(new URL('../../'+name+'.json',import.meta.url)));

// Contract fixture only. Two requests, a phase change during pickup and an
// occupied leg that continues beyond the last observable second.
function detail() {
  const scenario=fixture('examples/simulation/riyadh-airport');
  scenario.zones.forEach((z,i)=>z.initial_vehicles=i===1?2:0);
  scenario.zones[1].local_pickup.seconds=15;
  scenario.routes.rows[1][2].seconds=30;
  scenario.phases=[[30,1,10000],[90,1,20000],[60,0,10000]].map(([duration_seconds,requests,traffic_bps],i)=>({
    name:'Fixture '+i,duration_seconds,requests,traffic_bps,flows:[{from:1,to:2,weight:1}]
  }));
  const twin={street_hail_bps:0,driver_reject_bps:0,passenger_cancel_bps:0,pickup_failure_bps:0,
    initial_offline_bps:0,offer_seconds:15,patience_seconds:600,recovery_seconds:300,airport_fifo:true};
  const frames=[
    [0,2,0,0,0,0,0,0,0,0,0,2,0,0],
    [30,1,1,0,0,0,1,0,0,0,0,1,0,0],
    [60,1,0,0,1,0,1,0,0,0,0,1,0,0],
    [90,2,0,0,0,0,1,1,0,0,0,1,1,0],
    [120,1,1,0,0,0,2,1,0,0,0,0,1,0],
    [150,1,0,1,0,0,2,1,0,0,0,0,1,0],
    [180,1,0,0,1,0,2,1,0,0,0,0,1,0]
  ];
  const legs=[[45,60,0,0,0,1,1],[60,90,0,0,1,1,2],[135,165,1,1,0,1,1],[165,225,1,1,1,1,2]];
  const snapshots=[0,1,4,6].map(i=>{
    const [second,idle,offering,pickup,occupied,offline]=frames[i];
    return {second,fleet:{idle,offering,pickup,occupied,offline,airport_idle:0},available_by_zone:frames[i].slice(10)};
  });
  const trace=[
    [30,0,'idle','offering','offer_created'],[45,0,'offering','pickup','driver_accepted'],
    [60,0,'pickup','occupied','passenger_boarded'],[90,0,'occupied','idle','trip_completed'],
    [120,1,'idle','offering','offer_created'],[135,1,'offering','pickup','driver_accepted'],
    [165,1,'pickup','occupied','passenger_boarded']
  ].map(([second,vehicle_id,from,to,reason])=>({second,vehicle_id,request_id:vehicle_id,zone:second===90?2:1,from,to,reason}));
  const empty=Object.fromEntries(twinCountKeys.map(k=>[k,0])), hash='a'.repeat(64);
  const policy=policy=>structuredClone({
    policy,app:{...empty,requests:2,offered:2,accepted:2,boarded:2,completed:1,active_at_horizon:1},street:empty,
    p50_pickup_seconds:60,p95_pickup_seconds:75,airport_offers:0,airport_queue_wait_seconds_sum:0,
    fleet_state_seconds:[240,30,45,45,0],snapshots,event_count:trace.length,event_sha256:hash,trace,
    replay:{version:1,frames,legs}
  });
  const shared={scenario_name:scenario.name,scenario_sha256:hash,seed:scenario.seed,fleet_size:2,total_requests:2,twin};
  const report={...shared,report_kind:'hybrid_twin',schema_version:1,synthetic:true,runtime_mode:'sandbox',
    time_zone:'Asia/Riyadh',horizon_seconds:180,twin_sha256:hash,workload_sha256:hash,od_workload_sha256:hash,
    engine_version:'test-only',route_evidence:{kind:'assumed'},
    baseline:policy('greedy_nearest_eta_hybrid'),spector:policy('spector_max_cardinality_min_eta_hybrid')};
  return {...shared,status:'completed',processed_requests:2,scenario,report};
}

function reject(edits) {
  for (const edit of edits) {
    const d=detail();
    edit(d.report.spector.replay,d.report.spector,d);
    assert.equal(decodeReplay(d),null,String(edit));
  }
}

test('Twin replay retains exact observation values, local pickups and a clipped-horizon trip',()=>{
  const d=detail(), copy=structuredClone(d);
  const r=decodeReplay(d);
  assert.equal(r.mode,'full');
  assert.equal(r.horizon,180);
  assert.equal(r.baseline.frames.length,7);
  assert.deepEqual(r.spector.frames[5],{second:150,idle:1,offering:0,pickup:1,occupied:0,offline:0,
    requests:2,completed:1,no_supply:0,passenger_cancelled:0,zones:[0,0,1,0]});
  assert.deepEqual(r.spector.legs[0],{start:45,end:60,vehicle:0,request:0,kind:0,from:1,to:1});
  assert.deepEqual(r.spector.legs[3],{start:165,end:225,vehicle:1,request:1,kind:1,from:1,to:2});
  assert.deepEqual(d,copy);
  r.baseline.frames[0].zones[0]=99;
  assert.deepEqual(d,copy);
});

test('Seeking takes the last real observation without rounding up or extrapolating an event',()=>{
  const frames=decodeReplay(detail()).spector.frames;
  for (const [when,index] of [[-1,-1],[0,0],[59.999,1],[60,2],[60.001,2],[180,6],[181,6],[NaN,-1],[Infinity,-1]]) {
    assert.equal(locateFrame(frames,when),index);
  }
  assert.equal(locateFrame([],0),-1);
});

test('Archived hybrid records expose only retained snapshots, including pinned and all-rejected cases',()=>{
  for (const id of ['assumed/twin','assumed/all-rejected','pinned/twin','pinned/all-rejected']) {
    const d=fixture('docs/mobility-lab/lab-06-evidence/'+id);
    const r=decodeReplay(d);
    assert.equal(r.mode,'snapshots');
    for (const side of ['baseline','spector']) {
      assert.deepEqual(r[side].legs,[]);
      assert.equal(r[side].frames.length,d.scenario.phases.length+1);
      for (const [i,f] of r[side].frames.entries()) {
        assert.deepEqual(f.zones,d.report[side].snapshots[i].available_by_zone);
        assert.equal(f.second,d.report[side].snapshots[i].second);
        for (const k of ['requests','completed','no_supply','passenger_cancelled'])assert.equal(f[k],null);
      }
    }
  }
});

test('Unsupported records and partial replay extensions fail closed',()=>{
  for(const value of [null,{},fixture('docs/mobility-lab/lab-06-evidence/assumed/coarse'),
    fixture('docs/mobility-lab/lab-06-evidence/assumed/benchmark')])assert.equal(decodeReplay(value),null);
  reject([
    (_,p)=>delete p.replay,(_,p)=>p.replay=null,r=>r.version=2,r=>r.extra=true,
    r=>delete r.frames,r=>delete r.legs,r=>r.frames=new Array(266),r=>r.legs=new Array(513),
    (_,p,d)=>d.processed_requests--,(_,p,d)=>d.report.synthetic=false,
    (_,p,d)=>d.scenario.tick_seconds=0,(_,p,d)=>d.scenario.zones[0].center.lon=NaN
  ]);
});

test('Malformed sampling grids, fleet partitions, phase boundaries and cumulative counters are rejected',()=>{
  reject([
    r=>r.frames.pop(),r=>r.frames.splice(2,1),r=>r.frames[2][0]=61,r=>r.frames[2][0]=30,
    r=>r.frames[2].pop(),r=>r.frames[2][10]=-1,r=>r.frames[2][2]=0.5,r=>r.frames[2][1]='1',
    r=>r.frames[2][3]++,r=>r.frames[2][11]++,r=>r.frames[2][6]=2,r=>r.frames[3][7]=0,
    r=>r.frames[5][7]=0,r=>r.frames[5][8]++,r=>r.frames[6][9]++,
    r=>{r.frames[4][11]=1;r.frames[4][12]=0;},
    r=>{r.frames[2][4]=0;r.frames[2][2]=1;},
    (_,p)=>{p.fleet_state_seconds[0]--;p.fleet_state_seconds[2]++;}
  ]);
});

test('Sample bounds, request pairing, vehicle identity, trace, route and travel duration are checked',()=>{
  reject([
    r=>r.legs=[],r=>r.legs.pop(),r=>r.legs.reverse(),r=>r.legs.push(r.legs[3]),
    r=>r.legs[1].push(0),r=>r.legs[1][0]=180,r=>r.legs[1][1]=60,r=>r.legs[0][0]=44,
    r=>r.legs[1][1]=89,r=>r.legs[1][2]=2,r=>r.legs[1][2]=1,r=>r.legs[1][3]=2,
    r=>r.legs[2][4]=2,r=>r.legs[2][5]=-1,r=>r.legs[1][6]=4,r=>r.legs[1][6]=0,
    r=>r.legs[1][2]=Number.MAX_SAFE_INTEGER+1,r=>r.legs[3][3]=0,
    (_,p)=>p.trace[2].zone=2,(_,p,d)=>d.scenario.routes.rows[1][2]=null
  ]);
});

test('A genuine zero-movement timeline stays playable and preserves off-grid phase boundaries',()=>{
  const d=detail();
  d.scenario.phases[1].duration_seconds=7200;
  d.report.horizon_seconds=7290;
  Object.assign(d.twin,{initial_offline_bps:10000,recovery_seconds:8000});
  const boundaries=[0,30,7230,7290];
  // 243 ticks require a stride of two ticks. All three phase ends lie between regular frames.
  const times=[...Array.from({length:122},(_,i)=>i*60),...boundaries.slice(1)].sort((a,b)=>a-b);
  for(const policy of [d.report.baseline,d.report.spector]){
    Object.assign(policy,{
      app:{...policy.street,requests:2,no_supply:2},p50_pickup_seconds:null,p95_pickup_seconds:null,
      fleet_state_seconds:[0,0,0,0,14580],event_count:0,trace:[],
      snapshots:boundaries.map(second=>({
        second,fleet:{idle:0,offering:0,pickup:0,occupied:0,offline:2,airport_idle:0},available_by_zone:[0,0,0,0]
      })),
      replay:{version:1,legs:[],frames:times.map(second=>{
        const requests=Number(second>=30)+Number(second>=7230);
        return [second,0,0,0,0,2,requests,0,requests,0,0,0,0,0];
      })}
    });
  }
  const result=decodeReplay(d);
  assert.equal(result.mode,'full');
  assert.equal(result.spector.frames.length,125);
  assert.deepEqual(result.baseline.legs,[]);
  assert.equal(result.spector.frames.at(-1).no_supply,2);
  for (const policy of [d.report.baseline,d.report.spector]) policy.replay.frames.splice(1,1);
  assert.equal(decodeReplay(d),null);
});
