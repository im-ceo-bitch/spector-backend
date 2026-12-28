import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {RECIPE_FORMAT, MAX_RECIPE_BYTES, validateScenario, sameScenario, parseRecipe, validateRecipe} from '../src/recipe.js';

const fixture = path => JSON.parse(readFileSync(new URL('../../' + path + '.json', import.meta.url)));
const preset = (name='riyadh-airport') => fixture('examples/simulation/' + name);
const evidence = path => fixture('docs/mobility-lab/' + path);
const pinned = evidence('lab-06-evidence/pinned/twin');
const generated = evidence('lab-05-evidence/generated');
const reference = generated.generation.reference;
const network = pinned.report.route_evidence.network;
const config = {
  generator:{version:reference.generator_version, catalog_sha256:reference.catalog_sha256},
  twin:{version:1, defaults:pinned.twin},
  commercial:{version:1, defaults:pinned.commercial},
  benchmark:{version:1, available:true, core_contract:'core05-cardinality-eta-age-v1'},
  spatial:{available:true, network},
};
function recipe(d) {
  return structuredClone({format:RECIPE_FORMAT, scenario:d.scenario, generation:d.generation?.reference ?? null,
    twin:d.twin ?? null, benchmark:d.benchmark ?? null, spatial:d.spatial ?? null, commercial:d.commercial ?? null});
}
function rejectEdits(original, edits) {
  for (const edit of edits) {
    const copy = structuredClone(original);
    edit(copy);
    assert.throws(() => validateRecipe(copy, config), Error, String(edit));
  }
}

test('real presets accept sparse OD, zero demand intervals, idle zones, unreachable legs and exact basis points', () => {
  for (const name of ['riyadh-airport', 'jeddah-makkah', 'million-requests']) {
    const scenario = preset(name);
    const r = {format:'spector.lab.studio.v1', scenario};
    assert.deepEqual(parseRecipe(JSON.stringify(r)), r);
  }
  const s = preset();
  s.name = 'اختبار "مطار" { }';
  s.phases[0].flows = [{from:0,to:0,weight:1}];
  s.phases[0].traffic_bps = 10001;
  s.phases[0].requests = 0;
  s.zones[0].initial_vehicles = 0;
  s.routes.rows[0][1] = null;
  assert.deepEqual(validateScenario(s), {
    requests:s.phases.reduce((a,p)=>a+p.requests,0),
    fleet:s.zones.reduce((a,z)=>a+z.initial_vehicles,0),
    horizon:s.phases.reduce((a,p)=>a+p.duration_seconds,0),
  });
  const result = parseRecipe(JSON.stringify(recipe({scenario:s})));
  assert.deepEqual(result, {format:RECIPE_FORMAT, scenario:s});
});

test('retained runs round-trip as inputs only, without carrying over identifiers, reports or mutable aliases', () => {
  for (const source of ['assumed','pinned']) for (const mode of ['coarse','twin','benchmark','benchmark-revalue','all-rejected']) {
    const raw = recipe(evidence('lab-06-evidence/' + source + '/' + mode));
    const before = structuredClone(raw);
    const clean = Object.fromEntries(Object.entries(raw).filter(([,v])=>v !== null));
    assert.deepEqual(parseRecipe(JSON.stringify(raw, null, 2), config), clean);
    const out = validateRecipe(raw, config);
    assert.deepEqual(out, clean);
    out.scenario.zones[0].name = 'local edit';
    assert.deepEqual(raw, before);
  }
  assert.throws(() => validateRecipe(pinned, config));
  assert.throws(() => validateRecipe({...recipe(pinned), run_id:pinned.run_id}, config));
});

test('generated recipes carry only a reference matching the active catalog, day and totals', () => {
  const original = recipe(generated);
  const clean = parseRecipe(JSON.stringify(original), config);
  assert.deepEqual(clean.generation, reference);
  assert.equal(clean.scenario.phases.length, 24);
  rejectEdits(original, [
    r=>r.generation=generated.generation,
    r=>r.generation.catalog_sha256='0'.repeat(64),
    r=>r.generation.generator_version='v9',
    r=>r.generation.input.seed++,
    r=>r.generation.input.name+=' ',
    r=>r.generation.input.requests++,
    r=>r.generation.input.fleet++,
    r=>r.generation.input.traffic_scale_bps++,
    r=>r.generation.input.profile='pilgrimage_stress',
    r=>r.scenario.phases[0].duration_seconds-=r.scenario.tick_seconds,
    r=>r.scenario.phases[0].flows.pop(),
  ]);
  // The caller must compare the complete server-regenerated scenario even for matching totals.
  clean.scenario.phases[0].flows[0].weight++;
  assert.equal(sameScenario(clean.scenario, generated.scenario), false);
});

test('scenario guards enforce Rust bounds and strict JSON types across nested models', () => {
  const cases = [
    s=>s.seed='42', s=>s.seed=2**53, s=>s.start_at_ms=999, s=>s.batch_size=33, s=>s.tick_seconds=0,
    s=>s.pickup_sla_seconds=s.max_pickup_seconds+s.tick_seconds+1, s=>s.max_pickup_seconds=1801,
    s=>s.name='ط'.repeat(61), s=>s.name='\u0085', s=>s.name='\ud800',
    s=>s.zones[0].name=' ', s=>s.zones[0].id=s.zones[1].id, s=>s.zones[0].id='bad id',
    s=>s.zones[0].center.lon='46', s=>s.zones[0].center.lat=14, s=>s.zones[0].center.lon=Infinity,
    s=>s.zones[0].initial_vehicles='4', s=>s.zones[0].initial_vehicles=100000,
    s=>s.zones.forEach(z=>z.initial_vehicles=0), s=>s.zones[0].local_pickup.seconds=0,
    s=>s.phases[0].duration_seconds++, s=>s.phases[0].duration_seconds=604800,
    s=>s.phases[0].traffic_bps=4999, s=>s.phases[0].traffic_bps=30001,
    s=>s.phases[0].requests='2', s=>s.phases[0].requests=1000000, s=>s.phases.forEach(p=>p.requests=0),
    s=>s.phases[0].flows=[], s=>s.phases[0].flows.push(s.phases[0].flows[0]),
    s=>s.phases[0].flows[0].from=s.zones.length, s=>s.phases[0].flows[0].to=false,
    s=>s.phases[0].flows[0].weight=0, s=>s.phases[0].flows[0].extra=1,
    s=>s.routes.rows.pop(), s=>s.routes.rows[0][0]={meters:1,seconds:1},
    s=>s.routes.rows[1][0]={meters:1,seconds:172801}, s=>s.routes.kind='other',
    s=>s.economics.cost_per_km_halalas=100001, s=>s.tariff.source='operator_attested',
    s=>s.tariff.terms={}, s=>s.tariff.kind='meter_estimate', s=>s.tariff.platform_share_bps=10001,
    s=>s.tariff.valid_until_ms=s.start_at_ms+validateScenario(s).horizon*1000,
    s=>s.tariff.tax.vat_bps=0, s=>s.tariff.id='00000000-0000-0000-0000-000000000000',
  ];
  for (const edit of cases) {
    const s = preset();
    edit(s);
    assert.throws(() => validateScenario(s), Error, String(edit));
  }
});

test('preflight checks adjusted route limits, including the traffic sensitivity arm', () => {
  const r = recipe(evidence('lab-06-evidence/assumed/benchmark'));
  for (const p of r.scenario.phases) p.traffic_bps = 10000;
  r.scenario.zones[0].local_ride.seconds = 172800;
  assert.doesNotThrow(() => validateScenario(r.scenario));
  assert.throws(() => validateRecipe(r, config), /duration/);
  r.scenario.phases[0].traffic_bps++;
  assert.throws(() => validateScenario(r.scenario), /duration/);
});

test('plans require available engines and exact values, including the exclusive corridor end', () => {
  const r = recipe(evidence('lab-06-evidence/pinned/benchmark'));
  r.spatial.corridor={from:0,to:1,start_phase:0,end_phase:r.scenario.phases.length,extra_bps:12000};
  r.commercial.low_cost_bps=8001;
  assert.deepEqual(validateRecipe(r, config).spatial.corridor, r.spatial.corridor);
  assert.equal(validateRecipe(r, config).commercial.low_cost_bps, 8001);
  for (const key of ['twin','benchmark','commercial','spatial']) {
    assert.throws(() => validateRecipe(r, {...config,[key]:undefined}));
  }
  rejectEdits(r, [
    x=>x.spatial=null, x=>x.spatial.network_sha256='0'.repeat(64), x=>x.spatial.corridor.from=1,
    x=>x.spatial.corridor.end_phase++, x=>x.spatial.corridor.extra_bps++,
    x=>x.scenario.zones[0].center.lon+=0.1, x=>x.scenario.routes.rows=[],
    x=>x.twin.initial_offline_bps++, x=>x.twin.airport_fifo='true', x=>x.commercial.low_cost_bps=4000,
    x=>x.benchmark.traffic_bps++, x=>x.benchmark.demand_bps='12500', x=>x.benchmark.repetitions=13,
    x=>x.benchmark.extra=true, x=>x.scenario.seed=Number.MAX_SAFE_INTEGER,
    x=>x.scenario.phases[0].requests=100000, x=>x.scenario.phases[0].traffic_bps=30000,
  ]);
  assert.throws(() => validateRecipe({...recipe({scenario:preset()}), spatial:r.spatial}, config));
});

test('import rejects ambiguous JSON, extra fields and excessive UTF-8 size or nesting', () => {
  const text = JSON.stringify({format:RECIPE_FORMAT,scenario:preset()});
  for (const data of ['[', '[]', 'null', text.replace('studio.v1','studio.v2'),
    '{"__proto__":{},'+text.slice(1), '{"fo\\u0072mat":null,'+text.slice(1),
    text.replace('"seed":','"seed":8,"seed":'), '['.repeat(17)+']'.repeat(17)]) {
    assert.throws(() => parseRecipe(data, config));
  }
  assert.throws(() => parseRecipe('ط'.repeat(MAX_RECIPE_BYTES/2 + 1)), /512 KiB/);
  const s = preset();
  s.name='Q'.repeat(120);
  s.phases[0].flows[0].extra='x'.repeat(128*1024);
  assert.throws(() => validateScenario(s), /128 KiB/);
});

test('object insertion order does not affect a replay, array order and value types do', () => {
  assert.ok(sameScenario({a:1,b:[{x:1,y:2},null]}, {b:[{y:2,x:1},null],a:1}));
  assert.ok(!sameScenario([1,2], [2,1]));
  assert.ok(!sameScenario([], {}));
  assert.ok(!sameScenario({n:1}, {n:'1'}));
});
