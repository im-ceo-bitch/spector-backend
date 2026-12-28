// Opt-in end-to-end test. A real, disposable Rust Lab + PostgreSQL must already be running.
// May follow command-center-live.cjs. It keeps all existing runs and adds two small ones.
// Set LAB_WEBKIT=1 to use WEBKIT_PATH instead of CHROMIUM_PATH.
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {chromium, webkit} = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const env = process.env;
const origin = env.LAB_QA_ORIGIN;
const token = env.SPECTOR_LAB_TOKEN;
assert.match(origin ?? '', /^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.SPECTOR_LAB_MODE, 'sandbox');
assert.equal(env.LAB_QA_DISPOSABLE, 'yes');
assert.equal(new URL(env.SPECTOR_LAB_DATABASE_URL).pathname, '/spector_lab_test');
assert.ok(/^[a-f0-9]{64}$/.test(token ?? ''), 'Expected a disposable sandbox token');
const useWebKit = env.LAB_WEBKIT === '1';

(async () => {
  const engine = useWebKit ? webkit : chromium;
  const executablePath = (useWebKit ? env.WEBKIT_PATH : env.CHROMIUM_PATH) || undefined;
  const browser = await engine.launch({headless:true, executablePath});
  const page = await browser.newPage({viewport:{width:1440,height:1050}, acceptDownloads:true, locale:'en-US'});
  const errors = [];
  const runsURL = origin + '/v1/lab/runs';
  const generationURL = origin + '/v1/lab/scenarios/generate';
  const submissions = [];
  page.on('pageerror', e => errors.push(e.message));
  page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
  page.on('request', r => {
    if (!r.url().startsWith(origin + '/') && !r.url().startsWith('blob:')) errors.push('Unexpected origin');
    if (r.url() === runsURL && r.method() === 'POST') submissions.push(r.postDataJSON());
  });
  const byId = id => page.locator('#' + id);
  const click = id => byId(id).click();
  const fill = (id,value) => byId(id).fill(String(value));
  const select = (id,value) => byId(id).selectOption(value);
  const input = id => byId(id).inputValue();
  const view = name => page.locator('[data-view="' + name + '"]').click();
  const waitPost = url => page.waitForResponse(r => r.url() === url && r.request().method() === 'POST');
  async function tab(name) {
    await click('tab-' + name);
    await byId('pane-' + name).waitFor({state:'visible'});
    assert.equal(await byId('tab-' + name).getAttribute('aria-pressed'), 'true');
  }
  async function dismiss() {
    if (await byId('feedback').isVisible()) await click('dismiss');
  }
  async function capture(name) {
    if (!env.LAB_SCREENSHOT_DIR || useWebKit) return;
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({path:join(env.LAB_SCREENSHOT_DIR, 'studio-' + name + '.png'), fullPage:true, animations:'disabled'});
  }
  async function save() {
    const [download] = await Promise.all([page.waitForEvent('download'), click('save-setup')]);
    assert.equal(await download.failure(), null);
    const text = readFileSync(await download.path(),'utf8');
    assert.ok(!text.includes(token), 'Credentials leaked into the setup download');
    const data = JSON.parse(text);
    assert.equal(data.format, 'spector.lab.studio.v1');
    assert.ok(!('run_id' in data) && !('report' in data));
    return data;
  }
  async function openGenerated(recipe, valid) {
    // The changed flow remains valid JSON and has the original totals, so the real
    // generator must be called to detect it. Opening never submits a run.
    await dismiss();
    const [response] = await Promise.all([
      waitPost(generationURL),
      byId('setup-file').setInputFiles({
        name:'studio.json', mimeType:'application/json', buffer:Buffer.from(JSON.stringify(recipe)),
      }),
    ]);
    assert.ok(response.ok(), 'Server regeneration failed');
    assert.deepEqual(response.request().postDataJSON(), recipe.generation.input);
    if (valid) {
      await byId('pane-scenario').waitFor({state:'visible'});
      await byId('demand-panel').waitFor({state:'visible'});
    } else {
      await page.locator('#feedback[data-error="true"]').waitFor({state:'visible'});
      assert.match(await byId('feedback-message').innerText(), /generator|original setup/i);
    }
    await dismiss();
    assert.equal(submissions.length, 0);
  }
  async function execute(recipe) {
    const before = submissions.length;
    const {format, ...expected} = recipe;
    await dismiss();
    await click('launch');
    await byId('studio-review').waitFor({state:'visible'});
    assert.equal(await byId('review-name').textContent(), recipe.scenario.name);
    assert.equal(submissions.length, before, 'Review must not enqueue a run');
    if (!before) {
      await capture('review');
      await click('back-review');
      await byId('studio-review').waitFor({state:'hidden'});
      assert.equal(submissions.length, before, 'Returning to the editor submitted a run');
      await click('launch');
      await byId('studio-review').waitFor({state:'visible'});
    }
    const [accepted] = await Promise.all([waitPost(runsURL), click('confirm-run')]);
    assert.equal(accepted.status(), 202);
    const {run_id:id} = await accepted.json();
    assert.match(id, /^[a-f0-9-]{36}$/);
    assert.equal(submissions.length, before + 1);
    assert.deepEqual(submissions[before], {run_id:id,...expected}, 'Submission differs from exported setup');
    await page.waitForFunction(runId =>
      document.querySelector('#current-id').textContent === runId &&
      ['completed','failed','cancelled'].includes(document.querySelector('#current-state').dataset.status),
      id, {timeout:120000});
    assert.equal(await byId('current-state').getAttribute('data-status'), 'completed');
    await dismiss();
    await click('open-report');
    await byId('report-body').waitFor({state:'visible'});
    assert.equal(await byId('report-caption').textContent(), recipe.scenario.name);
    const response = await page.request.get(runsURL + '/' + id, {headers:{Authorization:'Bearer ' + token}});
    assert.equal(response.status(), 200);
    const detail = await response.json();
    assert.equal(detail.status, 'completed');
    assert.equal(detail.run_id, id);
    assert.equal(detail.total_requests, recipe.scenario.phases.reduce((n,p)=>n+p.requests,0));
    assert.equal(detail.processed_requests, detail.total_requests);
    assert.equal(detail.fleet_size, recipe.scenario.zones.reduce((n,z)=>n+z.initial_vehicles,0));
    assert.deepEqual(detail.scenario, recipe.scenario);
    assert.deepEqual(detail.generation?.reference, recipe.generation);
    if (!recipe.generation) assert.equal(detail.generation, null);
    for (const k of ['twin','benchmark','spatial','commercial']) assert.deepEqual(detail[k], recipe[k] ?? null);
    assert.equal(detail.report.synthetic, true);
    assert.equal(detail.report.runtime_mode, 'sandbox');
    assert.equal(detail.report.report_kind, 'hybrid_twin');
    assert.equal(detail.report.scenario_sha256, detail.scenario_sha256);
    assert.equal(detail.report.total_requests, detail.total_requests);
    assert.equal(detail.report.fleet_size, detail.fleet_size);
    assert.equal(detail.report.seed, recipe.scenario.seed);
    if (detail.generation) assert.equal(detail.generation.scenario_sha256, detail.scenario_sha256);
    console.log('Verified', recipe.generation ? 'generated' : 'manual', id, detail.total_requests, 'logical requests');
    await view('studio');
    return detail;
  }
  async function verifyDraftLocked() {
    assert.ok(await byId('launch').isDisabled(), 'Draft must block review');
    if (await byId('tab-settings').isEnabled()) await click('tab-settings');
    assert.ok(await byId('pane-allocation').isVisible(), 'Dirty draft lost on tab switch');
    assert.ok(await byId('pane-settings').isHidden());
    await dismiss();
  }

  try {
    await page.goto(origin);
    await fill('token', token);
    await click('connect');
    await view('studio');
    await tab('scenario');
    await click('source-day');
    await select('gen-region', 'riyadh');
    await select('gen-profile', 'airport_peak');
    await fill('gen-traffic', 107);
    await fill('requests', 1200);
    await fill('fleet', 120);
    await fill('seed', 571);
    await fill('scenario-name', 'Studio · Riyadh airport arrivals');
    const [response] = await Promise.all([waitPost(generationURL), click('generate')]);
    assert.ok(response.ok());
    const generated = await response.json();
    assert.equal(generated.scenario.phases.length, 24);
    assert.deepEqual(generated.generation.reference.input, {
      region:'riyadh', profile:'airport_peak', traffic_scale_bps:10700, name:'Studio · Riyadh airport arrivals',
      requests:1200, fleet:120, seed:571,
    });
    await byId('demand-panel').waitFor({state:'visible'});
    await dismiss();
    await click('chart-traffic');
    assert.equal(await byId('chart-traffic').getAttribute('aria-pressed'), 'true');
    await click('chart-demand');
    await capture('day');
    const details = byId('demand-panel');
    if (!(await details.evaluate(n=>n.open))) await details.locator('summary').click();
    assert.equal(await page.locator('#od-hour option').count(), 24);
    await select('od-hour', '0');
    assert.equal(await page.locator('#od-body tr').count(), generated.scenario.zones.length);
    assert.ok((await byId('catalog-label').innerText()).includes(generated.generation.reference.catalog_sha256));
    await details.locator('summary').click();

    await tab('settings');
    await select('simulation-mode', 'twin');
    await fill('twin-driver_reject_bps', 7);
    await byId('bench-enabled').uncheck();
    await byId('econ-enabled').check();
    await fill('econ-busy_per_hour_halalas', '18.75');
    const original = await save();
    assert.deepEqual(original.scenario, generated.scenario);
    assert.deepEqual(original.generation, generated.generation.reference);
    assert.equal(original.twin.driver_reject_bps, 700);
    assert.equal(original.commercial.busy_per_hour_halalas, 1875);

    // Switch settings before importing. A rejected file must not partially restore them.
    await select('simulation-mode', 'coarse');
    await byId('econ-enabled').uncheck();
    const before = await save();
    const altered = structuredClone(original);
    altered.scenario.phases[0].flows[0].weight++;
    await openGenerated(altered, false);
    assert.deepEqual(await save(), before, 'Rejected import modified the active setup');
    await openGenerated(original, true);
    assert.deepEqual(await save(), original);
    await tab('settings');
    assert.equal(await input('simulation-mode'), 'twin');
    assert.equal(Number(await input('twin-driver_reject_bps')), 7);
    assert.equal(Number(await input('econ-busy_per_hour_halalas')), 18.75);
    await tab('scenario');
    const first = await execute(original);
    await fill('seed', 638);
    await view('report');
    page.once('dialog',dialog=>dialog.dismiss());
    await click('reuse-setup');
    assert.equal(await input('seed'),'638');
    page.once('dialog',dialog=>dialog.accept());
    const [replay]=await Promise.all([waitPost(generationURL),click('reuse-setup')]);
    assert.ok(replay.ok());
    await byId('studio-view').waitFor({state:'visible'});
    await dismiss();
    assert.deepEqual(await save(),original,'Reusing the report must restore all inputs');
    assert.equal(submissions.length,1,'Reuse must not launch a second job');

    await tab('allocation');
    const z = original.scenario.zones[0];
    const p = original.scenario.phases[0];
    assert.equal(Number(await input('zone-0')), z.initial_vehicles);
    assert.equal(Number(await input('phase-0')), p.requests);
    assert.equal(Number(await input('time-0')), p.traffic_bps/100);
    await fill('zone-0', -1);
    await fill('time-0', '300.01');
    await verifyDraftLocked();
    if (await byId('apply-distribution').isEnabled()) await click('apply-distribution');
    assert.equal(await input('fleet'), '120');
    assert.equal(await input('requests'), '1200');
    assert.ok(await byId('launch').isDisabled());
    await dismiss();
    await click('discard-distribution');
    assert.equal(Number(await input('zone-0')), z.initial_vehicles);
    assert.equal(Number(await input('time-0')), p.traffic_bps/100);
    assert.deepEqual(await save(), original, 'Discard changed the committed setup');

    await fill('zone-0', z.initial_vehicles + 2);
    await fill('phase-0', p.requests + 3);
    await fill('time-0', '117.25');
    await verifyDraftLocked();
    await capture('distribution');
    await click('apply-distribution');
    assert.ok(await byId('pane-allocation').isVisible());
    await dismiss();
    await tab('scenario');
    assert.equal(await input('fleet'), '122');
    assert.equal(await input('requests'), '1203');
    assert.ok(await byId('demand-panel').isHidden());
    const expected = structuredClone(original);
    delete expected.generation;
    expected.scenario.zones[0].initial_vehicles += 2;
    expected.scenario.phases[0].requests += 3;
    expected.scenario.phases[0].traffic_bps = 11725;
    assert.deepEqual(await save(), expected, 'Manual edits drifted or retained the generator reference');
    const second = await execute(expected);
    assert.notEqual(first.run_id, second.run_id);
    assert.notEqual(first.scenario_sha256, second.scenario_sha256);
    assert.equal(submissions.length, 2);
    await click('lock');
    await byId('gate').waitFor({state:'visible'});
    assert.deepEqual(errors, []);
    console.log('PASS Studio',engine.name(), 'live generation, import integrity, draft isolation, review, two reports');
  } catch (error) {
    console.error('Visible feedback:', (await byId('feedback-message').textContent({timeout:1500}).catch(()=>''))?.slice(0,180), 'errors:', errors);
    throw error;
  } finally {
    await browser.close();
  }
})().catch(error => { console.error(error); process.exitCode=1; });
