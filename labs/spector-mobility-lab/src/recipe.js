// Portable Studio inputs only. Rust owns generation, validation at submission and execution.
// A generation reference must also be regenerated and compared before the UI adopts it.
import {
  ownEqual as sameScenario, inspect, generationInput, twinConfigValid, twinRates, benchmarkInput,
  spatialScenarioValid, spatialPlanInput, commercialPlanValid,
} from './contracts.js';

export const RECIPE_FORMAT = 'spector.lab.studio.v1';
export const MAX_RECIPE_BYTES = 512 * 1024; // Includes pretty-printing. Compact limits apply separately.
const optional = ['generation', 'twin', 'benchmark', 'spatial', 'commercial'];
const bytes = value => new TextEncoder().encode(value).length;
const check = (ok, message) => { if (!ok) throw new Error(message); };
const uint = (n, min, max, field) =>
  check(Number.isSafeInteger(n) && n >= min && n <= max, 'Invalid ' + field);
const matches = (s, pattern) => typeof s === 'string' && pattern.test(s);
function fields(value, keys, label, allowed = []) {
  check(value && typeof value === 'object' && Object.getPrototypeOf(value) === Object.prototype &&
    keys.every(k => Object.hasOwn(value, k)) &&
    Object.keys(value).every(k => keys.includes(k) || allowed.includes(k)), 'Invalid ' + label + ' fields');
}
function label(s, field) {
  check(typeof s === 'string' && s.trim() && bytes(s) <= 120 &&
    !/[\p{Cc}\p{Cs}]/u.test(s), 'Invalid ' + field);
}
function leg(value) {
  fields(value, ['meters', 'seconds'], 'route leg');
  uint(value.meters, 1, 2_000_000, 'leg distance');
  uint(value.seconds, 1, 172_800, 'leg duration');
}

export {sameScenario};

// Only synthetic upfront assumptions from the v1 centroid simulation are portable.
// Validate the input envelope; there is no fare calculation in Studio.
function tariff(t, start, horizon) {
  const amounts = ['base_halalas', 'per_km_halalas', 'per_minute_halalas', 'booking_halalas',
    'fixed_discount_halalas', 'min_halalas', 'max_halalas'];
  fields(t, ['id', 'code', 'version', 'market', 'service_class', 'kind', 'source', 'approval_ref',
    'graph_sha256', 'valid_from_ms', 'valid_until_ms', 'quote_ttl_seconds', ...amounts,
    'multiplier_bps', 'max_multiplier_bps', 'tax', 'platform_share_bps', 'avoid_tolls'], 'tariff', ['terms']);
  fields(t.tax, ['mode', 'vat_bps', 'treatment_ref'], 'tax');
  check(t.terms == null && t.kind === 'app_upfront' && t.source === 'synthetic' &&
    typeof t.avoid_tolls === 'boolean', 'Expected a synthetic upfront tariff');
  check(matches(t.id, /^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/i) && /[1-9a-f]/i.test(t.id) &&
    matches(t.graph_sha256, /^[a-f0-9]{64}$/) &&
    [t.code, t.approval_ref, t.tax.treatment_ref].every(v => matches(v, /^[\w.:/-]{1,120}$/)) &&
    ['riyadh','jeddah','makkah','madinah','dammam','saudi_national'].includes(t.market) &&
    ['economy','comfort','business','xl','premium'].includes(t.service_class), 'Invalid tariff identity');
  uint(t.version, 1, 0xffffffff, 'tariff version');
  uint(t.valid_from_ms, 1, start, 'tariff start');
  uint(t.valid_until_ms, start + horizon * 1000 + 1, Number.MAX_SAFE_INTEGER, 'tariff end');
  uint(t.quote_ttl_seconds, 10, 900, 'quote duration');
  for (const k of amounts) uint(t[k], 0, 10_000_000, k);
  check(t.min_halalas <= t.max_halalas && t.max_halalas > 0, 'Invalid tariff cap');
  uint(t.multiplier_bps, 10000, 20000, 'tariff multiplier');
  uint(t.max_multiplier_bps, t.multiplier_bps, 20000, 'maximum multiplier');
  uint(t.platform_share_bps, 0, 10000, 'platform share');
  check(t.tax.mode === 'not_charged' ? t.tax.vat_bps === 0 :
    ['inclusive','exclusive'].includes(t.tax.mode) && t.tax.vat_bps === 1500, 'Invalid synthetic tax policy');
}

// Rust prepares every reachable leg in each phase, including phases with zero requests.
// Bound the worst input duration only, without constructing a route or simulating trips.
function checkDurations(s, network, trafficScale = 10000, corridor) {
  const peak = phases => Math.ceil(Math.max(...phases.map(p => p.traffic_bps)) * trafficScale / 10000);
  const limit = (seconds, bps) => check(seconds * bps <= 172800 * 10000, 'Traffic-adjusted duration exceeds 48 hours');
  const max = peak(s.phases);
  if (s.routes.kind === 'assumed') {
    for (const z of s.zones) {
      limit(z.local_pickup.seconds, max);
      limit(z.local_ride.seconds, max);
    }
    for (const row of s.routes.rows) for (const cell of row) if (cell) limit(cell.seconds, max);
  } else {
    for (const matrix of [network.data.pickup, network.data.passenger]) {
      for (const row of matrix) for (const cell of row) if (cell.leg) limit(cell.leg.seconds, max);
      if (corridor) {
        const {from,to,start_phase,end_phase,extra_bps} = corridor;
        const leg = matrix[from][to].leg;
        if (leg) limit(leg.seconds, Math.ceil(peak(s.phases.slice(start_phase,end_phase)) * extra_bps / 10000));
      }
    }
  }
}

export function validateScenario(s, network) {
  fields(s, ['name', 'seed', 'start_at_ms', 'tick_seconds', 'batch_size', 'max_pickup_seconds',
    'pickup_sla_seconds', 'zones', 'phases', 'routes', 'tariff', 'economics'], 'scenario');
  label(s.name, 'scenario name');
  uint(s.seed, 0, Number.MAX_SAFE_INTEGER, 'seed');
  uint(s.start_at_ms, 1000, 4_102_444_800_000, 'start time');
  uint(s.tick_seconds, 10, 120, 'tick');
  uint(s.batch_size, 1, 32, 'batch size');
  uint(s.max_pickup_seconds, 1, 1800, 'maximum pickup');
  uint(s.pickup_sla_seconds, 1, s.max_pickup_seconds + s.tick_seconds, 'pickup SLA');
  const totals = inspect(s, true);
  const n = s.zones.length;
  const ids = new Set();
  for (const z of s.zones) {
    fields(z, ['id','name','center','initial_vehicles','local_pickup','local_ride'], 'zone');
    check(matches(z.id, /^[\w-]{1,40}$/) && !ids.has(z.id), 'Invalid or duplicate zone ID');
    ids.add(z.id);
    label(z.name, 'zone name');
    uint(z.initial_vehicles, 0, 100000, 'zone vehicles');
    fields(z.center, ['lon','lat'], 'center');
    const {lon, lat} = z.center;
    check(Number.isFinite(lon) && Number.isFinite(lat) && lon >= 33 && lon <= 57 && lat >= 15 && lat <= 34,
      'Zone outside the Saudi simulation envelope');
    leg(z.local_pickup);
    leg(z.local_ride);
  }
  for (const p of s.phases) {
    fields(p, ['name','duration_seconds','requests','traffic_bps','flows'], 'phase');
    label(p.name, 'phase name');
    uint(p.duration_seconds, 1, 604800, 'phase duration');
    check(p.duration_seconds % s.tick_seconds === 0, 'Phase duration must align with the tick');
    uint(p.requests, 0, 1000000, 'phase requests');
    uint(p.traffic_bps, 5000, 30000, 'phase traffic');
    // Assumed and pinned scenarios permit sparse, directed OD, including same-zone rides.
    check(Array.isArray(p.flows) && p.flows.length >= 1 && p.flows.length <= n * n, 'Invalid flow count');
    const seen = new Set();
    for (const f of p.flows) {
      fields(f, ['from','to','weight'], 'flow');
      uint(f.from, 0, n - 1, 'origin');
      uint(f.to, 0, n - 1, 'destination');
      uint(f.weight, 1, 1_000_000, 'flow weight');
      const key = f.from * n + f.to;
      check(!seen.has(key), 'Duplicate origin and destination');
      seen.add(key);
    }
  }
  if (s.routes.kind === 'pinned_graph') {
    fields(s.routes, ['kind'], 'pinned route source');
    check(spatialScenarioValid(s, network), 'Pinned spatial network mismatch');
  } else {
    fields(s.routes, ['kind','rows'], 'route source');
    const {rows} = s.routes;
    check(Array.isArray(rows) && rows.length === n, 'Invalid route matrix');
    for (const [i,row] of rows.entries()) {
      check(Array.isArray(row) && row.length === n && row[i] === null, 'Invalid matrix row or diagonal');
      for (const cell of row) if (cell !== null) leg(cell);
    }
  }
  checkDurations(s, network);
  tariff(s.tariff, s.start_at_ms, totals.horizon);
  fields(s.economics, ['cost_per_km_halalas','cost_per_busy_hour_halalas'], 'economics');
  for (const cost of Object.values(s.economics)) uint(cost, 0, 100000, 'cost assumption');
  return totals;
}

function generationReference(ref, s, totals, config) {
  const i = ref.input;
  // Unique in-range pairs are already checked. A generated day must also have a dense matrix.
  check(typeof config?.version === 'string' && matches(config.catalog_sha256, /^[a-f0-9]{64}$/) &&
    s.routes.kind === 'assumed' && s.phases.length === 24 &&
    s.phases.every(p => p.duration_seconds === 3600 && p.flows.length === s.zones.length ** 2),
    'Invalid generated day or generator unavailable');
  check(['riyadh','jeddah_makkah','madinah','eastern'].includes(i?.region) &&
    ['weekday','weekend','airport_peak','ramadan_night','pilgrimage_stress'].includes(i.profile) &&
    (i.profile !== 'pilgrimage_stress' || ['jeddah_makkah','madinah'].includes(i.region)),
    'Invalid generator region or profile');
  const input = generationInput({region:i.region, profile:i.profile, name:s.name, seed:s.seed,
    requests:totals.requests, fleet:totals.fleet, traffic:i.traffic_scale_bps / 100});
  check(sameScenario(ref, {generator_version:config.version, catalog_sha256:config.catalog_sha256, input}),
    'Generation reference mismatch');
}

export function validateRecipe(recipe, config) {
  fields(recipe, ['format', 'scenario'], 'recipe', optional);
  const {format, scenario:s} = recipe;
  check(format === RECIPE_FORMAT, 'Unsupported Studio recipe version');
  const out = {format, scenario:s};
  for (const k of optional) if (Object.hasOwn(recipe,k) && recipe[k] !== null) {
    check(recipe[k] && typeof recipe[k] === 'object' && !Array.isArray(recipe[k]), 'Invalid ' + k);
    out[k] = recipe[k];
  }
  const {generation, twin, benchmark, spatial, commercial} = out;
  const network = config?.spatial?.available === true ? config.spatial.network : undefined;
  const totals = validateScenario(s, network);
  if (generation) generationReference(generation, s, totals, config?.generator);
  if (twin) check(config?.twin?.version === 1 && twinConfigValid(config.twin.defaults) &&
    twinConfigValid(twin) && twinRates.every(k => twin[k] % 100 === 0), 'Invalid or unavailable twin plan');
  // Reconstruct control values and require exact equality. Refuse silently rounded plans.
  if (benchmark) {
    const percent = n => n === null ? 100 : n / 100;
    const plan = benchmarkInput({repetitions:benchmark.repetitions, demand:percent(benchmark.demand_bps),
      traffic:percent(benchmark.traffic_bps)}, s, config?.benchmark);
    check(sameScenario(plan, benchmark), 'Invalid benchmark plan');
  }
  check(Boolean(spatial) === (s.routes.kind === 'pinned_graph'), 'Spatial plan and route source mismatch');
  if (spatial) {
    const c = spatial.corridor;
    const plan = spatialPlanInput(network, s, c ? {enabled:true, from:c.from, to:c.to,
      start:c.start_phase, end:c.end_phase - 1, factor:c.extra_bps / 100} : {enabled:false});
    check(sameScenario(plan, spatial), 'Invalid spatial plan');
  }
  if (benchmark?.traffic_bps || spatial?.corridor) {
    checkDurations(s, network, benchmark?.traffic_bps ?? 10000, spatial?.corridor);
  }
  if (commercial) check(config?.commercial?.version === 1 && commercialPlanValid(config.commercial.defaults) &&
    commercialPlanValid(commercial), 'Invalid or unavailable commercial assumptions');
  const {format:_, ...payload} = out;
  check(bytes(JSON.stringify({...payload, run_id:'0'.repeat(36)})) <= 136 * 1024, 'Submit body exceeds 136 KiB');
  return structuredClone(out);
}

// JSON.parse accepts duplicate keys and discards all but the last. Check validated JSON
// tokens before adoption, including escaped spellings of the same key.
export function uniqueKeys(text) {
  const stack = [];
  for (const [token] of text.matchAll(/"(?:\\.|[^"\\])*"\s*:?|[{}\[\]]/g)) {
    if (token === '{' || token === '[') {
      check(stack.length < 16, 'Recipe nesting limit exceeded');
      stack.push(new Set());
    } else if (token === '}' || token === ']') stack.pop();
    else if (token.endsWith(':')) {
      const key = JSON.parse(token.slice(0, -1));
      const keys = stack.at(-1);
      check(!keys.has(key), 'Duplicate JSON field');
      keys.add(key);
    }
  }
}

export function readSetupJSON(text) {
  check(typeof text === 'string' && text.length <= MAX_RECIPE_BYTES && bytes(text) <= MAX_RECIPE_BYTES,
    'Recipe exceeds 512 KiB');
  let value;
  try { value = JSON.parse(text); }
  catch { throw new Error('Invalid Studio JSON'); }
  uniqueKeys(text);
  return value;
}

export function parseRecipe(text, config) {
  return validateRecipe(readSetupJSON(text), config);
}
