// Read only retained hybrid-twin evidence. Validation never fills gaps in a replay.
import {evidenceReady} from './overview.js';
import {twinStates} from './contracts.js';
import {validateScenario} from './recipe.js';

const counters = ['requests','completed','no_supply','passenger_cancelled'];
const maxFrames = 265, maxLegs = 512;
const check = ok => { if (!ok) throw new Error('Inconsistent twin replay'); };
const uint = n => Number.isSafeInteger(n) && n >= 0;
const equal = (a,b) => a.length === b.length && a.every((n,i)=>n === b[i]);
const sum = values => values.reduce((total,n)=>total+n,0);

function tuple(row, size) {
  check(Array.isArray(row) && row.length === size);
  for (const n of row) check(uint(n));
}

/** Index of the last observation at or before this time, or -1 before the first. */
export function locateFrame(frames, second) {
  if (!Number.isFinite(second)) return -1;
  let lo=0, hi=frames.length;
  while (lo < hi) {
    const mid = lo + Math.floor((hi-lo)/2);
    if (frames[mid].second <= second) lo=mid+1;
    else hi=mid;
  }
  return lo-1;
}

// Phase boundaries are mandatory, even when they fall between sampling ticks.
function timeline(s, horizon) {
  const stride = s.tick_seconds * Math.ceil(horizon/s.tick_seconds/240);
  const times = new Set([0]);
  for (let t=stride;t<horizon;t+=stride) times.add(t);
  let start=0, offset=0;
  const phases=s.phases.map((p,index)=>{
    const phase={...p,index,start,offset};
    start+=p.duration_seconds;
    offset+=p.requests;
    times.add(start);
    return phase;
  });
  // Cumulative demand follows the exact per-tick integer allocation. This is a
  // consistency check on recorded counts, never a source of missing observations.
  const frames=[...times].sort((a,b)=>a-b).map(second=>{
    const p=phases.find(v=>second<=v.start+v.duration_seconds);
    return {second,requests:p.offset+Math.floor((second-p.start)*p.requests/p.duration_seconds)};
  });
  return {frames,phases};
}

function snapshotFrames(policy, s) {
  const n=s.zones.length;
  return Array.from(policy.snapshots,q=>{
    tuple(q.available_by_zone,n);
    const {idle,offering,pickup,occupied,offline}=q.fleet;
    const zones=q.available_by_zone.slice();
    if (q.second===0) {
      check(offering+pickup+occupied===0);
      check(zones.every((count,i)=>count<=s.zones[i].initial_vehicles));
    }
    return {second:q.second,idle,offering,pickup,occupied,offline,zones,
      requests:null,completed:null,no_supply:null,passenger_cancelled:null};
  });
}

function readFrames(policy, detail, times, snapshots) {
  const rows=policy.replay.frames, n=detail.scenario.zones.length;
  check(Array.isArray(rows) && rows.length===times.length && rows.length<=maxFrames);
  const totals=Object.fromEntries(counters.map(k=>[k,policy.app[k]+policy.street[k]]));
  const frames=[];
  for (const [i,row] of rows.entries()) {
    tuple(row,10+n);
    const [second,idle,offering,pickup,occupied,offline,requests,completed,no_supply,passenger_cancelled,...zones]=row;
    const f={second,idle,offering,pickup,occupied,offline,requests,completed,no_supply,passenger_cancelled,zones};
    check(second===times[i].second && requests===times[i].requests);
    check(idle+offering+pickup+occupied+offline===detail.fleet_size && sum(zones)===idle);
    check(offering+pickup+occupied+completed+no_supply+passenger_cancelled<=requests);
    check(counters.every(k=>f[k]>=(frames.at(-1)?.[k]??0) && f[k]<=totals[k]));
    frames.push(f);
  }
  check(counters.every(k=>frames.at(-1)[k]===totals[k]));
  for (const snap of snapshots) {
    const frame=frames[locateFrame(frames,snap.second)];
    check(snap.second===frame.second && twinStates.every(k=>snap[k]===frame[k]) && equal(snap.zones,frame.zones));
  }
  return frames;
}

function duration(detail, phase, kind, from, to) {
  const s=detail.scenario, traffic=detail.report.route_evidence.phase_traffic;
  if (s.routes.kind==='pinned_graph') {
    const matrix=kind===0?'pickup_seconds':'passenger_seconds';
    return traffic[phase.index][matrix][from][to];
  }
  const leg=from===to?s.zones[from][kind===0?'local_pickup':'local_ride']:s.routes.rows[from][to];
  return leg && Math.ceil(leg.seconds*phase.traffic_bps/10000);
}

function ordered(a,b) {
  for (let i=0;i<a.length;i++) if (a[i]!==b[i]) return a[i]<b[i];
  return false;
}

function readLegs(policy, detail, phases, frames, workload) {
  const s=detail.scenario, horizon=detail.report.horizon_seconds;
  const rows=policy.replay.legs, n=s.zones.length;
  check(Array.isArray(rows) && rows.length<=maxLegs);
  const vehicles=new Map(), requests=new Map(), legs=[];
  const complete=rows.length<maxLegs, observed=[0,0];
  const prefix=new Map();
  for (const event of policy.trace) {
    if (event.to==='pickup' || event.to==='occupied') {
      prefix.set(2*event.request_id+Number(event.to==='occupied'),event);
    }
  }
  const changes=Array.from(frames,()=>[0,0,0]);
  for (const [i,row] of rows.entries()) {
    tuple(row,7);
    const [start,end,vehicle,request,kind,from,to]=row;
    check(!i || ordered(rows[i-1],row));
    check(start<horizon && end>start && end-start<=172800);
    check(vehicle<detail.fleet_size && request<detail.total_requests && kind<=1 && from<n && to<n);
    check(start>=(vehicles.get(vehicle)??0));
    vehicles.set(vehicle,end);
    const p=phases.find(v=>request<v.offset+v.requests);
    check(duration(detail,p,kind,from,to)===end-start);
    // IDs are issued in order. The matrix is from the request phase even when
    // pickup or boarding falls in the next phase.
    const tick=s.tick_seconds;
    const due=p.start+tick*Math.ceil((request-p.offset+1)*(p.duration_seconds/tick)/p.requests);
    const departure=due+detail.twin.offer_seconds;
    if (kind===0) {
      check(start===departure && end-start<=s.max_pickup_seconds);
      check(p.flows.some(f=>f.from===to));
    } else {
      check(start>departure && start-departure<=s.max_pickup_seconds);
      check(p.flows.some(f=>f.from===from && f.to===to));
    }
    const event=prefix.get(2*request+kind);
    if (event) check(event.second===start && event.vehicle_id===vehicle && event.zone===from);
    else check(policy.event_count>policy.trace.length && start>=policy.trace.at(-1).second);
    observed[kind]+=Math.min(end,horizon)-start;
    const prior=requests.get(request);
    if (complete && kind===1) check(prior);
    if (prior) check(prior.kind===0 && kind===1 && prior.vehicle===vehicle && prior.end===start && prior.to===from);
    const leg={start,end,vehicle,request,kind,from,to};
    requests.set(request,leg);
    legs.push(leg);
    // Both policies see the same passenger origin/destination. Vehicle origins
    // and start times can legitimately differ across the two policies.
    const od=workload.get(request)??{};
    const origin=kind===0?to:from;
    check(od.origin===undefined || od.origin===origin);
    if (kind===1) {
      check(od.destination===undefined || od.destination===to);
      od.destination=to;
    }
    od.origin=origin;
    workload.set(request,od);
    // Count only sampled legs actually active at each recorded instant [start,end).
    // The sample is a lower bound, never a substitute for the fleet totals.
    const first=locateFrame(frames,start-1)+1, after=locateFrame(frames,end-1)+1;
    changes[first][kind]++;
    if (after<changes.length) {
      changes[after][kind]--;
      if (kind===1) changes[after][2]++;
    }
  }
  // Below the retention limit all positive-duration legs are present. At the
  // horizon a transition can change state while consuming zero modeled seconds.
  for (const [kind,seconds] of observed.entries()) {
    const total=policy.fleet_state_seconds[kind+2];
    check(complete ? seconds===total : seconds<=total);
  }
  let pickups=0,rides=0,finished=0;
  for (const [i,f] of frames.entries()) {
    pickups+=changes[i][0];rides+=changes[i][1];finished+=changes[i][2];
    check(pickups<=f.pickup && rides<=f.occupied && finished<=f.completed);
    if (complete) {
      check(finished===f.completed);
      if (f.second<horizon) check(pickups===f.pickup && rides===f.occupied);
    }
  }
  return legs;
}

/** Returns null for an unsupported run or an inconsistent pair. An absent
 * replay on both policies selects exact legacy observations only. */
export function decodeReplay(detail) {
  try {
    const report=detail?.report;
    if (report?.report_kind!=='hybrid_twin' || !evidenceReady(detail)) return null;
    validateScenario(detail.scenario,report.route_evidence.network);
    const horizon=report.horizon_seconds;
    const full=Object.hasOwn(report.baseline,'replay');
    check(full===Object.hasOwn(report.spector,'replay'));
    const grid=full?timeline(detail.scenario,horizon):null;
    const workload=new Map();
    function policy(p) {
      const snapshots=snapshotFrames(p,detail.scenario);
      if (!full) return {frames:snapshots,legs:[]};
      check(p.replay?.version===1 && Object.keys(p.replay).length===3);
      const frames=readFrames(p,detail,grid.frames,snapshots);
      return {frames,legs:readLegs(p,detail,grid.phases,frames,workload)};
    }
    const baseline=policy(report.baseline), spector=policy(report.spector);
    check(equal(baseline.frames[0].zones,spector.frames[0].zones));
    return {mode:full?'full':'snapshots',horizon,baseline,spector};
  } catch { return null; }
}
