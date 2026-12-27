import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {inspect,configure,reportValid,spatialNetworkValid,spatialScenarioValid,spatialPlanInput,routeEvidenceValid} from '../src/contracts.js';
const fixture=name=>JSON.parse(readFileSync(new URL('../../examples/simulation/'+name,import.meta.url)));
const anchors=JSON.parse(readFileSync(new URL('../../spector-lab/data/riyadh-anchors-v1.json',import.meta.url)));
function make(){
  // Contract-only mock cells, NOT result of routing. Native API tests use real graph.
  const cell={status:'reachable',leg:{meters:1000,seconds:120},origin_snap_cm:1,destination_snap_cm:2,segments:3,segments_without_posted_speed:2};
  const rows=()=>Array.from({length:5},()=>Array.from({length:5},()=>structuredClone(cell)));
  const network={network_sha256:'a'.repeat(64),data:{schema_version:1,graph_sha256:'fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0',graph_profile:'saudi-taxi-v1',cost_model:'saudi-taxi-static-v1',avoid_tolls:false,anchors,source:{region:'sa-riyadh-ruh',manifest_sha256:'821b18c37fa47ebffc9df8cce561ae805f85e0c8fd74842db429fc7ef43c4268',map_release:'2026-12-24-map01',upstream_release:'geofabrik-gcc-261224',dataset:'osm-riyadh',license:'ODbL-1.0',attribution:'© OpenStreetMap contributors; fixture'},pickup:rows(),passenger:rows()}};
  network.data.pickup[1][0]={status:'unreachable'};
  const s=fixture('riyadh-airport.json');s.routes={kind:'pinned_graph'};s.tariff.graph_sha256=network.data.graph_sha256;s.tariff.avoid_tolls=false;
  s.zones=anchors.map(a=>({id:a.zone_id,name:a.zone_id,center:{lon:a.pickup_e7[0]/1e7,lat:a.pickup_e7[1]/1e7},initial_vehicles:20,local_pickup:{...cell.leg},local_ride:{...cell.leg}}));
  s.phases=[{...s.phases[0],duration_seconds:600,requests:100,traffic_bps:10000},{...s.phases[0],duration_seconds:600,requests:100,traffic_bps:12000}];
  const spatial=spatialPlanInput(network,s,{enabled:true,from:0,to:1,start:1,end:1,factor:150});
  const phase_traffic=s.phases.map((p,i)=>{
    const f=p.traffic_bps,active=i===1;
    const matrix=k=>network.data[k].map((row,x)=>row.map((c,y)=>c.status==='reachable'?Math.ceil(c.leg.seconds*(active&&x===0&&y===1?18000:f)/10000):null));
    const pickup_seconds=matrix('pickup'),passenger_seconds=matrix('passenger');
    return {phase:i,traffic_bps:f,effective_corridor_bps:active?18000:null,pickup_seconds,passenger_seconds,eligible_pickup_cells:pickup_seconds.flat().filter(x=>x!==null&&x<=s.max_pickup_seconds).length};
  });
  return {scenario:s,spatial,report:{route_evidence:{kind:'pinned_regional',network,plan:structuredClone(spatial),plan_sha256:'b'.repeat(64),phase_traffic}}};
}
test('pinned route requires exact network, anchors, mode and policy',()=>{
  const d=make(),n=d.report.route_evidence.network,s=d.scenario;
  assert.ok(spatialNetworkValid(n));assert.ok(spatialScenarioValid(s,n));assert.throws(()=>inspect(s));
  assert.equal(inspect(s,true).fleet,100);
  assert.equal(inspect(configure(s,{name:'new',seed:12,requests:500,fleet:200},true),true).requests,500);
  let bad=structuredClone(n);bad.data.anchors[0]=null;assert.ok(!spatialNetworkValid(bad));
  bad=structuredClone(s);bad.zones[0].center.lon+=0.1;assert.ok(!spatialScenarioValid(bad,n));
  bad=structuredClone(s);bad.zones[0].local_pickup.seconds=1;assert.ok(!spatialScenarioValid(bad,n));
  for(const vals of [{from:0,to:0,start:0,end:1,factor:150},{from:0,to:1,start:1,end:0,factor:150},{from:0,to:1,start:0,end:1,factor:201}])assert.throws(()=>spatialPlanInput(n,s,{enabled:true,...vals}));
});
test('traffic evidence preserves direction, nulls, exact factor and pin',()=>{
  assert.ok(routeEvidenceValid(make()));
  for(const mutate of [
    d=>d.spatial.network_sha256='c'.repeat(64),d=>d.report.route_evidence.plan.corridor.to=2,
    d=>d.report.route_evidence.phase_traffic[0].pickup_seconds[1][0]=0,
    d=>d.report.route_evidence.phase_traffic[1].passenger_seconds[1][0]=216,
    d=>d.report.route_evidence.phase_traffic[1].pickup_seconds[0][1]=120,
    d=>d.report.route_evidence.phase_traffic[1].eligible_pickup_cells=0,
    d=>d.spatial=null,d=>d.scenario.routes={kind:'assumed'},d=>d.generation={},
  ]){const d=make();mutate(d);assert.ok(!routeEvidenceValid(d));}
});
test('optional actual API report artifacts pass the same UI contract', {skip:!process.env.SPECTOR_LAB_TEST_REPORTS},()=>{
  for(const file of process.env.SPECTOR_LAB_TEST_REPORTS.split(',')){
    const detail=JSON.parse(readFileSync(file));assert.ok(reportValid(detail),file);
  }
});
