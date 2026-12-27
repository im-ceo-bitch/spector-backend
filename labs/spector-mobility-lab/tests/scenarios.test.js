import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {allocate,catalogValid,generationInput,generatedValid,generationMatches,odMatrix} from '../src/contracts.js';
const raw=readFileSync(new URL('../../spector-lab/data/saudi-catalog-v1.json',import.meta.url));
const template=readFileSync(new URL('../../examples/simulation/jeddah-makkah.json',import.meta.url));
const c=JSON.parse(raw);
const version='spector-saudi-scenario-v1';
const hash=createHash('sha256');
for(const bytes of [Buffer.from(version),raw,template]){
  const size=Buffer.alloc(8);size.writeBigUInt64BE(BigInt(bytes.length));hash.update(size);hash.update(bytes);
}
const digest=hash.digest('hex');
const config={version,catalog_sha256:digest};
const catalog={generator_version:version,catalog_sha256:digest,catalog:c};

test('catalog integrity and 18 supported region/profile combinations',()=>{
  assert.ok(catalogValid(catalog,config));
  assert.ok(!catalogValid({...catalog,catalog_sha256:'0'.repeat(64)},config));
  const regions=new Set(),profiles=new Set();let combos=0,zones=0;
  for(const p of c.profiles){
    assert.ok(!profiles.has(p.id));profiles.add(p.id);
    assert.equal(p.hour_weights.length,24);assert.equal(p.traffic.length,24);
    assert.ok(p.hour_weights.every(x=>Number.isInteger(x)&&x>=1&&x<=100));
    assert.ok(p.traffic.every(x=>Number.isInteger(x)&&x>=8000&&x<=16000));
    for(const total of [1,1000,1000000])assert.equal(allocate(p.hour_weights,total).reduce((a,b)=>a+b),total);
  }
  for(const r of c.regions){
    assert.ok(!regions.has(r.id));regions.add(r.id);
    assert.equal(new Set(r.zones.map(z=>z.id)).size,r.zones.length);zones+=r.zones.length;
    assert.ok(r.zones.some(z=>z.airport===100));
    assert.ok(r.zones.every(z=>z.lat_e6>=16000000&&z.lat_e6<=33000000&&z.lon_e6>=34000000&&z.lon_e6<=56000000));
    for(const p of c.profiles)if(p.id!=='pilgrimage_stress'||r.pilgrimage_profile)combos++;
    for(const total of [1,100000])assert.equal(allocate(r.zones.map(z=>z.fleet),total).reduce((a,b)=>a+b),total);
  }
  assert.equal(combos,18);assert.equal(zones,18);
});
test('seed, traffic and totals strictly bounded',()=>{
  const ui={name:'Madinah',region:'madinah',profile:'ramadan_night',seed:'42',requests:'1000',fleet:'100',traffic:'125'};
  assert.deepEqual(generationInput(ui),{name:'Madinah',region:'madinah',profile:'ramadan_night',seed:42,requests:1000,fleet:100,traffic_scale_bps:12500});
  for(const invalid of [{traffic:151},{traffic:74},{requests:'1000001'},{fleet:0},{seed:'9007199254740992'},{name:' '},{region:''}])assert.throws(()=>generationInput({...ui,...invalid}));
});
test('generated response checks exact inputs and OD weights (mock response, not Rust output)',()=>{
  const input=generationInput({name:'fixture',region:'riyadh',profile:'weekday',seed:'42',requests:24,fleet:100,traffic:100});
  const scenario=JSON.parse(template);
  scenario.name=input.name;scenario.seed=input.seed;scenario.zones.forEach((z,i)=>z.initial_vehicles=i?0:100);
  const n=scenario.zones.length;
  scenario.phases=Array.from({length:24},(_,hour)=>({name:String(hour),duration_seconds:3600,requests:1,traffic_bps:10000,flows:Array.from({length:n*n},(_,i)=>({from:Math.floor(i/n),to:i%n,weight:i+1}))}));
  const m={reference:{generator_version:version,catalog_sha256:digest,input},dataset_id:c.dataset_id,data_mode:'synthetic',route_method:'assumed_integer_planar_detour_v1',scenario_sha256:'a'.repeat(64),license:c.license,assumptions:['fixture only']};
  const response={scenario,generation:m};
  assert.ok(generatedValid(response,input,config));
  assert.ok(!generatedValid(response,{...input,seed:43},config));
  assert.ok(!generationMatches({...m,data_mode:'partner_aggregated'},{seed:42,total_requests:24,fleet_size:100,scenario_name:'fixture',scenario_sha256:m.scenario_sha256}));
  const od=odMatrix(scenario,0);
  assert.equal(od.length,n);assert.ok(Math.abs(od.flat().reduce((a,b)=>a+b)-100)<1e-9);
  const corrupt=structuredClone(response);corrupt.scenario.phases[0].flows[1]=corrupt.scenario.phases[0].flows[0];
  assert.ok(!generatedValid(corrupt,input,config));
});
