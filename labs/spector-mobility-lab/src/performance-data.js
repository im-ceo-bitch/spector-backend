// UI-05. Keep PostgreSQL wall-clock intervals separate from monotonic worker
// observations. Completed request visits count a shared workload only once.
import {ownEqual} from './contracts.js';
import {registryValid} from './overview.js';
import {uniqueKeys} from './recipe.js';

export const MAX_PROFILE_COUNT = 128;
export const MAX_PROFILE_BYTES = 64 * 1024;
export const MAX_PROFILE_TOTAL_BYTES = 8 * 1024 * 1024;

const integer = (n, min, max = Number.MAX_SAFE_INTEGER) =>
  Number.isSafeInteger(n) && n >= min && n <= max;
const clock = t => integer(t, 0, 8640000000000000);
const completed = r => r?.status === 'completed' && r.cancellation_requested === false &&
  r.error_code === null && integer(r.total_requests, 1, 1_000_000) &&
  r.processed_requests === r.total_requests;
const buildKnown = b => typeof b === 'string' && b.trim().length > 0 &&
  b.length <= 256 && !/[\p{Cc}\p{Cs}]/u.test(b);
const terminal = new Set(['completed', 'failed', 'cancelled']);

export function runTiming(row) {
  const {created_at_ms:created, started_at_ms:start, finished_at_ms:end, status} = row ?? {};
  const queueMs = (status === 'running' || terminal.has(status)) &&
    clock(created) && clock(start) && start >= created ? start - created : null;
  // A same-millisecond completion is below the database clock resolution.
  const runMs = queueMs !== null && terminal.has(status) && clock(end) && end > start
    ? end - start : null;
  const visitsPerSecond = runMs !== null && completed(row) ? 1000 * row.total_requests / runMs : null;
  return {queueMs, runMs, visitsPerSecond};
}

const plans = ['generation','twin','benchmark','commercial','spatial'];
function comparable(r) {
  return runTiming(r).visitsPerSecond !== null && buildKnown(r.execution_build) &&
    r.submitted_build === r.execution_build &&
    !/^(?:unknown|unversioned(?:-local-build)?)$/i.test(r.execution_build.trim()) &&
    plans.every(key => Object.hasOwn(r,key) && (r[key] === null ||
      (typeof r[key] === 'object' && !Array.isArray(r[key]))));
}

// A scenario digest does not include every optional plan. Compare all five,
// independent of JSON key order. Keep registry order and the reference itself.
export function groupPeers(row, runs) {
  if (!registryValid([row],1) || !comparable(row) || !registryValid(runs,MAX_PROFILE_COUNT)) return [];
  return runs.filter(r => comparable(r) && r.scenario_sha256 === row.scenario_sha256 &&
    r.seed === row.seed && r.fleet_size === row.fleet_size && r.total_requests === row.total_requests &&
    r.execution_build === row.execution_build && plans.every(key => ownEqual(r[key],row[key])));
}

function median(sorted) {
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid-1] + sorted[mid]) / 2;
}

// Pass a matching cohort from groupPeers. Median rates use each execution's
// original, unrounded rate. P95 is a nearest rank across executions.
export function summarize(rows) {
  const valid = rows.map(runTiming).filter(t => t.visitsPerSecond !== null);
  const count = valid.length;
  if (!count) return {count, medianMs:null, p95Ms:null, minMs:null, maxMs:null, medianRate:null};
  const ordered = key => valid.map(t => t[key]).sort((a,b) => a-b);
  const times = ordered('runMs');
  return {
    count, medianMs:median(times), p95Ms:times[Math.ceil(count * 95 / 100)-1],
    minMs:times[0], maxMs:times[count-1], medianRate:median(ordered('visitsPerSecond')),
  };
}

const profileKeys = ['version','kind','run_id','scenario_sha256','build','platform','arch',
  'debug_assertions','total_requests','time_limit_s','rss_limit_mib','elapsed_us','peak_rss_kib','samples'];
const cpuKeys = [...profileKeys, 'cpu_ms'];
const shape = (v,keys) => !!v && typeof v === 'object' && Object.getPrototypeOf(v) === Object.prototype &&
  Object.keys(v).length === keys.length && keys.every(k => Object.hasOwn(v,k));
const identifier = s => typeof s === 'string' && /^[a-zA-Z0-9_][a-zA-Z0-9_.-]{0,63}$/.test(s);

// Manual profile imports provide consistency checks only. No comparison to
// database milliseconds is valid for the worker's independent monotonic clock.
export function validateProfile(p,row) {
  if (!registryValid([row],1) || !completed(row) || !(shape(p,profileKeys) ||
      (shape(p,cpuKeys) && (p.cpu_ms === null || integer(p.cpu_ms,0)))) ||
      p.version !== 1 || p.kind !== 'lab_worker_profile' || p.run_id !== row.run_id ||
      p.scenario_sha256 !== row.scenario_sha256 || p.total_requests !== row.total_requests ||
      !buildKnown(p.build) || p.build !== row.execution_build || p.build !== row.submitted_build ||
      !identifier(p.platform) || !identifier(p.arch) || typeof p.debug_assertions !== 'boolean' ||
      !integer(p.time_limit_s,1,900) || !integer(p.elapsed_us,1,p.time_limit_s*1_000_000-1) ||
      !Array.isArray(p.samples) || !integer(p.samples.length,2,256)) return false;

  const limit = p.rss_limit_mib, peak = p.peak_rss_kib;
  if (limit !== null && (!integer(limit,1,1_048_576) || peak === null || peak > limit*1024)) return false;
  if (peak !== null && !integer(peak,1)) return false;
  let lastTime = -1, lastDone = 0;
  for (const point of p.samples) {
    if (!Array.isArray(point) || point.length !== 3) return false;
    const [us,done,kib] = point;
    if (!integer(us,lastTime+1,p.elapsed_us) || !integer(done,lastDone,p.total_requests) ||
        (lastTime === -1 && (us !== 0 || done !== 0))) return false;
    // A discarded intermediate observation may hold the peak. An active RSS
    // guard requires valid readings for every sample, including both endpoints.
    if (kib === null ? limit !== null : peak === null || !integer(kib,1,peak)) return false;
    lastTime = us;
    lastDone = done;
  }
  return lastTime === p.elapsed_us && lastDone === p.total_requests;
}

const bytes = s => new TextEncoder().encode(s).length;
const check = ok => { if (!ok) throw new Error('Invalid or unmatched worker profile'); };

// All-or-nothing import. A profile set can be a mix of native files and
// previously exported bundles. Only retained, completed jobs may receive data.
export function parseProfiles(texts,rows) {
  check(Array.isArray(texts) && integer(texts.length,1,MAX_PROFILE_COUNT) &&
    registryValid(rows,MAX_PROFILE_COUNT));
  const registry = new Map(rows.map(r => [r.run_id,r]));
  const results = new Map();
  let budget = MAX_PROFILE_TOTAL_BYTES;
  for (const text of texts) {
    check(typeof text === 'string' && text.length <= budget);
    const size = bytes(text);
    budget -= size;
    check(budget >= 0);
    let input;
    try {
      input = JSON.parse(text);
      uniqueKeys(text);
    } catch { throw new Error('Invalid worker profile JSON'); }
    const bundle = input?.kind === 'lab_worker_profiles';
    if (bundle) {
      check(shape(input,['version','kind','profiles']) && input.version === 1 &&
        Array.isArray(input.profiles) && integer(input.profiles.length,1,MAX_PROFILE_COUNT-results.size));
    } else check(size <= MAX_PROFILE_BYTES);
    for (const item of bundle ? input.profiles : [input]) {
      check(results.size < MAX_PROFILE_COUNT && !results.has(item?.run_id) &&
        validateProfile(item,registry.get(item?.run_id)));
      results.set(item.run_id,item);
    }
  }
  return results;
}
