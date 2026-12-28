'use strict';
// UI-06. Explicitly opted-in replay of every run in one synthetic evidence
// bundle on an EMPTY disposable schema-6 Lab. No deletion, no retries.
// Input  LAB_EVIDENCE_FILE, an absolute path to the original evidence JSON.
// Output LAB_STUDY_DIR/{replayed-evidence,comparison}.json, created once.
// A different report is retained and flagged as drift with a failing exit code.
const fs = require('node:fs');
const path = require('node:path');
const {createHash, randomUUID} = require('node:crypto');
const {isDeepStrictEqual: equal} = require('node:util');
const {setTimeout: sleep} = require('node:timers/promises');

const env = process.env;
const origin = env.LAB_QA_ORIGIN;
const dir = env.LAB_STUDY_DIR;
const src = env.LAB_EVIDENCE_FILE;
const replayName = 'replayed-evidence.json';
const comparisonName = 'comparison.json';
class ReplayError extends Error {}
const check = (ok, reason) => { if (!ok) throw new ReplayError(reason); };
const sha = data => createHash('sha256').update(data).digest('hex');
const versioned = s => typeof s === 'string' && s.trim().length > 0 &&
  s.length <= 256 && !/[\p{Cc}\p{Cs}]/u.test(s) &&
  !/^(unknown|unversioned(-local-build)?)$/i.test(s.trim());

function preflight() {
  check(env.SPECTOR_LAB_MODE === 'sandbox' && env.LAB_QA_DISPOSABLE === 'yes', 'Disposable sandbox required');
  const db = new URL(env.SPECTOR_LAB_DATABASE_URL);
  check(['postgresql:', 'postgres:'].includes(db.protocol) && db.hostname === '127.0.0.1' &&
    db.pathname === '/spector_lab_test' && !db.hash &&
    [...db.searchParams.keys()].every(k => k === 'sslmode'), 'Expected loopback test database');
  check(/^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}$/.test(origin) &&
    env.SPECTOR_LAB_BIND === new URL(origin).host, 'Origin must match local Lab listener');
  check(/^[a-f0-9]{64}$/i.test(env.SPECTOR_LAB_TOKEN ?? ''), 'Invalid QA token');
  check(src && dir && path.isAbsolute(src) && path.isAbsolute(dir), 'Use absolute paths');
  const stat = fs.lstatSync(dir);
  check(stat.isDirectory() && stat.uid === process.getuid() && (stat.mode & 0o077) === 0 &&
    fs.realpathSync(dir) === path.resolve(dir), 'Expected a private, canonical output directory');
  for (const name of [replayName, comparisonName]) {
    check(!fs.lstatSync(path.join(dir, name), {throwIfNoEntry:false}), 'Output already exists');
  }
}

function sourceBytes(limit) {
  const stat = fs.lstatSync(src);
  check(stat.isFile() && stat.size > 0 && stat.size <= limit, 'Invalid source file');
  const fd = fs.openSync(src, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW | fs.constants.O_NONBLOCK);
  try {
    const current = fs.fstatSync(fd);
    check(current.dev === stat.dev && current.ino === stat.ino && current.size === stat.size, 'Source changed');
    const data = Buffer.alloc(stat.size + 1);
    const n = fs.readSync(fd, data, 0, data.length, 0);
    check(n === stat.size, 'Partial read or file grew during read');
    return data.subarray(0, n);
  } finally { fs.closeSync(fd); }
}

async function call(endpoint, body, status = 200) {
  const response = await fetch(origin + '/v1/lab' + endpoint, {
    method: body ? 'POST' : 'GET', redirect:'error', signal:AbortSignal.timeout(15000),
    headers: {Authorization:'Bearer ' + env.SPECTOR_LAB_TOKEN, 'Content-Type':'application/json'},
    body: body && JSON.stringify(body),
  });
  check(response.status === status, 'Unexpected Lab response ' + response.status);
  return response.json();
}

async function main() {
  preflight();
  const {openEvidence, sealEvidence, MAX_BYTES} = await import('../src/evidence-bundle.js');
  const {RECIPE_FORMAT, validateRecipe} = await import('../src/recipe.js');
  const {generatedValid} = await import('../src/contracts.js');
  const {registryValid, sameRun, evidenceReady} = await import('../src/overview.js');
  const bytes = sourceBytes(MAX_BYTES);
  const originals = await openEvidence(new TextDecoder('utf-8', {fatal:true}).decode(bytes));
  const config = await call('/config');
  check(config?.runtime_mode === 'sandbox' && config.api_version === 1 && config.max_workers === 1 &&
    config.benchmark?.operator_baseline_available === false && versioned(config.build) &&
    config.max_retained >= originals.length, 'Incompatible sandbox build');
  check(equal(await call('/runs'), []), 'Use a fresh empty registry');

  // Validate the entire batch against this service before the first enqueue.
  // Generation manifests are evidence. The wire format accepts references only.
  const jobs = originals.map(d => {
    check(versioned(d.execution_build) && versioned(d.submitted_build), 'Unversioned source run');
    const {format, ...inputs} = validateRecipe({
      format:RECIPE_FORMAT, scenario:d.scenario, generation:d.generation?.reference ?? null,
      twin:d.twin, benchmark:d.benchmark, spatial:d.spatial, commercial:d.commercial,
    }, config);
    check(d.total_requests <= config.max_requests && d.fleet_size <= config.max_fleet,
      'Source exceeds service limits');
    return {source:d, payload:{run_id:randomUUID(), ...inputs}};
  });
  check(new Set([...originals.map(r => r.run_id), ...jobs.map(j => j.payload.run_id)]).size === jobs.length * 2,
    'Run identity collision');
  for (const {source, payload} of jobs) if (payload.generation) {
    const {input} = payload.generation;
    const generated = await call('/scenarios/generate', input);
    check(generatedValid(generated, input, config.generator) && equal(generated.scenario, source.scenario) &&
      equal(generated.generation, source.generation), 'Generated source differs from this catalog');
  }

  const verified = [], comparisons = [];
  async function registry() {
    const rows = await call('/runs');
    check(registryValid(rows, config.max_retained) && rows.length === verified.length &&
      verified.every(t => rows.some(r => equal(r, t))), 'Registry changed during replay');
  }
  const fresh = [];
  for (const {source, payload} of jobs) {
    await registry();
    const accepted = await call('/runs', payload, 202);
    check(registryValid([accepted], 1) && accepted.run_id === payload.run_id &&
      accepted.status === 'queued' && accepted.submitted_build === config.build, 'Invalid submission receipt');
    const deadline = performance.now() + 930000;
    let processed = 0, row;
    for (;;) {
      check(performance.now() < deadline, 'Worker deadline exceeded');
      await sleep(350);
      const all = await call('/runs');
      row = all.find(r => r.run_id === accepted.run_id);
      check(registryValid(all, config.max_retained) && all.length === verified.length + 1 &&
        sameRun(row, accepted) && !row.cancellation_requested && row.processed_requests >= processed,
        'Unexpected progress or registry change');
      if (row.status === 'completed') break;
      check(['queued', 'running'].includes(row.status), 'Worker failed to complete the recipe');
      processed = row.processed_requests;
    }
    const detail = await call('/runs/' + payload.run_id);
    const {scenario, report, ...receipt} = detail;
    check(equal(receipt, row) && row.submitted_build === config.build && row.execution_build === config.build &&
      row.error_code === null && evidenceReady(detail), 'Unverified worker result');
    verified.push(receipt);
    fresh.push(detail);
    const identity = ['scenario_sha256', 'scenario_name', 'seed', 'fleet_size', 'total_requests',
      'generation', 'twin', 'commercial', 'benchmark', 'spatial'];
    const changed = identity.filter(field => !equal(source[field], receipt[field]));
    if (!equal(source.scenario, scenario)) changed.push('scenario');
    const matches = equal(report, source.report);
    comparisons.push({
      source_run_id:source.run_id, replay_run_id:row.run_id,
      source_submitted_build:source.submitted_build, source_execution_build:source.execution_build,
      replay_build:row.execution_build, scenario_sha256:source.scenario_sha256,
      replay_scenario_sha256:row.scenario_sha256, logical_visits:source.total_requests,
      changed_identity_fields:changed, report_equal:matches,
      status:!changed.length && matches ? 'matched' : 'drift',
    });
  }
  await registry();
  const sealed = await sealEvidence(fresh);
  check(equal(await openEvidence(sealed), fresh), 'Replay evidence failed round trip');
  const status = comparisons.every(x => x.status === 'matched') ? 'matched' : 'drift';
  const summary = {
    version:1, kind:'lab_evidence_replay', synthetic:true, status,
    source_file_sha256:sha(bytes), replay_file_sha256:sha(sealed), verifying_build:config.build,
    comparison:'Exact JSON values for each report and recipe. Run IDs and builds are tracked separately. Execution timestamps are excluded.',
    count:comparisons.length, logical_visits:comparisons.reduce((n, c) => n + c.logical_visits, 0),
    runs:comparisons,
  };
  check(sha(sourceBytes(MAX_BYTES)) === summary.source_file_sha256, 'Original evidence file changed');
  preflight();
  for (const [name, data] of [[replayName, sealed], [comparisonName, JSON.stringify(summary, null, 2) + '\n']]) {
    fs.writeFileSync(path.join(dir, name), data, {flag:'wx', mode:0o600});
  }
  console.log('Evidence replay', status, summary.count, 'runs,', summary.logical_visits, 'logical visits');
  if (status !== 'matched') process.exitCode = 1;
}

main().catch(error => {
  // Do not echo source payloads, URLs or environment data on a failed check.
  const reason = error instanceof ReplayError ? error.message : 'Invalid input or local service failure';
  console.error('Evidence replay stopped.', reason);
  process.exitCode = 1;
});
