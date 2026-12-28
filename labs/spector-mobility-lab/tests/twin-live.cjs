// Read-only acceptance check for a disposable Lab. Run after command-center-live.cjs
// and studio-live.cjs on the same fresh database, once per browser.
const assert = require('node:assert/strict');
const {join} = require('node:path');
const {chromium,webkit} = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const env=process.env;
const origin=env.LAB_QA_ORIGIN, token=env.SPECTOR_LAB_TOKEN;
assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
assert.equal(env.LAB_QA_DISPOSABLE,'yes');
assert.equal(new URL(env.SPECTOR_LAB_DATABASE_URL).pathname,'/spector_lab_test');
assert.match(token??'',/^[a-f0-9]{64}$/);
const useWebKit=env.LAB_WEBKIT==='1';

(async()=>{
  const engine=useWebKit?webkit:chromium;
  const executablePath=(useWebKit?env.WEBKIT_PATH:env.CHROMIUM_PATH)||undefined;
  const browser=await engine.launch({headless:true,executablePath});
  const page=await browser.newPage({viewport:{width:1440,height:1050},locale:'en-US'});
  const runs=origin+'/v1/lab/runs', errors=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('console',m=>{if(m.type()==='error')errors.push(m.text());});
  page.on('request',r=>{
    if(!r.url().startsWith(origin+'/'))errors.push('Unexpected external request');
    if(r.method()!=='GET')errors.push('Replay performed a write');
  });
  const el=id=>page.locator('#'+id);
  const click=id=>el(id).click();
  const visible=id=>el(id).waitFor({state:'visible'});
  const pressed=id=>el(id).getAttribute('aria-pressed');
  const values=id=>el(id).evaluate(select=>[...select.options].map(o=>o.value));
  const position=async()=>Number(await el('dt-slider').inputValue());
  const settle=()=>page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
  const focusId=()=>page.evaluate(()=>document.activeElement.id);
  async function get(url) {
    const response=await page.request.get(url,{headers:{Authorization:'Bearer '+token},maxRedirects:0});
    assert.equal(response.status(),200);
    return response.json();
  }
  async function capture(name) {
    if(!env.LAB_SCREENSHOT_DIR||useWebKit)return;
    await page.evaluate(()=>document.fonts.ready);
    await settle();
    await page.screenshot({path:join(env.LAB_SCREENSHOT_DIR,'twin-'+name+'.png'),fullPage:true});
  }
  async function seek(second) {
    await el('dt-slider').evaluate((slider,value)=>{
      slider.value=String(value);
      slider.dispatchEvent(new Event('input',{bubbles:true}));
      slider.dispatchEvent(new Event('change',{bubbles:true}));
    },second);
    await settle();
    assert.equal(await position(),second);
  }

  try {
    const registry=await get(runs);
    const eligible=registry.filter(r=>r.status==='completed'&&r.twin&&!r.benchmark);
    const target=eligible.find(r=>r.total_requests===19000);
    const alternate=eligible.find(r=>r!==target);
    const coarse=registry.find(r=>r.status==='completed'&&!r.twin&&!r.benchmark);
    assert.ok(target&&alternate&&eligible.length>=3&&coarse&&registry.some(r=>r.benchmark),
      'First run the Command Center and Studio live suites in this database');
    const detail=await get(runs+'/'+target.run_id);
    const report=detail.report;
    assert.equal(report.report_kind,'hybrid_twin');
    assert.equal(report.synthetic,true);
    assert.equal(report.runtime_mode,'sandbox');
    const frames=report.spector.replay.frames;
    const horizon=report.horizon_seconds;
    // Compare the rendered values directly with the raw stored observations.
    // This check deliberately bypasses the browser decoder and its time search.
    async function verifyFrame(which,second) {
      await settle();
      const row=report[which].replay.frames.findLast(r=>r[0]<=second);
      const actual=await page.evaluate(expected=>{
        const fmt=new Intl.NumberFormat(document.documentElement.lang==='ar'?'ar-SA':'en-US');
        const strings=selector=>[...document.querySelectorAll(selector)].map(n=>n.textContent.trim());
        return {expected:expected.map(n=>fmt.format(n)),values:[
          ...strings('#dt-states dd'),...strings('#dt-counts strong')
        ]};
      },row.slice(1,10));
      assert.deepEqual(actual.values,actual.expected,which+' at '+second+' from observation '+row[0]);
      assert.equal(await pressed('dt-'+which),'true');
      assert.equal(await position(),second);
    }

    await page.goto(origin);
    await el('token').fill(token);
    await click('connect');
    await visible('cc-ready');
    await el('cc-run').selectOption(coarse.run_id);
    await visible('cc-ready');
    assert.ok(await el('cc-twin').isHidden());
    await el('cc-run').selectOption(alternate.run_id);
    await visible('cc-twin');
    await click('cc-twin');
    await visible('dt-ready');
    assert.equal(await el('dt-run').inputValue(),alternate.run_id);
    assert.deepEqual((await values('dt-run')).sort(),eligible.map(r=>r.run_id).sort());
    await el('dt-run').focus();
    await el('dt-run').selectOption(target.run_id);
    await visible('dt-ready');
    assert.equal(await el('dt-run').inputValue(),target.run_id);
    assert.equal(await focusId(),'dt-run');
    assert.equal(Number(await el('dt-slider').getAttribute('max')),horizon);
    assert.equal((await values('dt-phase')).length,detail.scenario.phases.length);
    await click('dt-spector');
    await seek(0);
    await verifyFrame('spector',0);
    await click('dt-next');
    await verifyFrame('spector',frames[1][0]);
    await click('dt-back');
    await verifyFrame('spector',0);
    await seek(frames[2][0]-1);
    await verifyFrame('spector',frames[2][0]-1);
    await el('dt-phase').selectOption('1');
    const boundary=detail.scenario.phases[0].duration_seconds;
    await verifyFrame('spector',boundary);
    await capture('period');
    // This fixture has different fleet and service counts at the horizon.
    assert.notDeepEqual(frames.at(-1).slice(1,10),report.baseline.replay.frames.at(-1).slice(1,10));
    await seek(horizon);
    await verifyFrame('spector',horizon);
    await click('dt-baseline');
    await verifyFrame('baseline',horizon);
    await click('dt-spector');
    await verifyFrame('spector',horizon);

    await seek(boundary);
    const layer=await pressed('dt-layer');
    assert.ok(['true','false'].includes(layer));
    await click('dt-layer');
    assert.equal(await pressed('dt-layer'),String(layer==='false'));
    await click('dt-layer');
    assert.equal(await pressed('dt-layer'),layer);
    const zones=page.locator('#dt-zones button');
    assert.equal(await zones.count(),detail.scenario.zones.length);
    await zones.first().click();
    await visible('dt-clear-zone');
    await click('dt-clear-zone');
    assert.ok(await el('dt-clear-zone').isHidden());
    await click('dt-ride');
    assert.equal(await pressed('dt-ride'),'true');
    await click('dt-any');
    const speeds=await values('dt-speed');
    assert.ok(speeds.length>1);
    await el('dt-speed').selectOption(speeds[0]);
    await click('dt-follow');
    await visible('dt-release');
    assert.ok((await el('dt-leg-info').textContent()).trim().length>0);
    await click('dt-release');
    assert.ok(await el('dt-release').isHidden());

    // Exercise the real registry poll while the clock is running. A fresh load
    // of the same detail would reset the slider or keyboard focus.
    await seek(boundary);
    await click('dt-play');
    await page.waitForFunction(t=>Number(document.getElementById('dt-slider').value)>t,boundary);
    await el('dt-slider').focus();
    const beforePoll=await position();
    const poll=await page.waitForResponse(r=>r.url()===runs&&r.request().method()==='GET',{timeout:15000});
    assert.ok(poll.ok());
    await poll.finished();
    await settle();
    assert.ok((await position())>=beforePoll,'Registry refresh reset playback');
    assert.equal(await focusId(),'dt-slider');
    const afterPoll=await position();
    await page.waitForFunction(t=>Number(document.getElementById('dt-slider').value)>t,afterPoll);
    await click('dt-play');
    const paused=await position();
    await verifyFrame('spector',paused);
    await page.waitForTimeout(150);
    assert.equal(await position(),paused);
    assert.equal(await el('dt-run').inputValue(),target.run_id);

    await click('dt-proof');
    await visible('report-body');
    assert.equal(await el('report-caption').textContent(),target.scenario_name);
    await click('report-twin');
    await visible('dt-ready');
    await seek(boundary);
    for(const width of [1440,1024,768,390,320]){
      await page.setViewportSize({width,height:900});
      for(const lang of ['ar','en']){
        if(await page.locator('html').getAttribute('lang')!==lang)await click('language');
        assert.equal(await page.locator('html').getAttribute('dir'),lang==='ar'?'rtl':'ltr');
        await verifyFrame('spector',boundary);
        assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'overflow '+width+' '+lang);
        if(lang==='ar')assert.match(await el('dt-leg-info').textContent(),/\u2066\d+:\d\d:\d\d–\d+:\d\d:\d\d\u2069/);
        if(width===390)await capture('mobile-'+lang);
      }
    }
    await click('language');
    await page.locator('[data-view=overview]').click();
    await visible('cc-ready');
    assert.equal(await el('cc-run').inputValue(),target.run_id);
    await page.locator('[data-view=twin]').click();
    await visible('dt-ready');
    assert.equal(await el('dt-run').inputValue(),target.run_id);
    await click('lock');
    await visible('gate');
    assert.equal(await el('token').inputValue(),'');
    for(const id of ['dt-run','dt-phase','dt-leg'])assert.deepEqual(await values(id),[],id);
    assert.equal(await page.locator('#dt-zones button,#dt-counts strong,#dt-states dd').count(),0);
    assert.deepEqual(errors,[]);
    console.log('PASS Digital Twin',engine.name(),'read-only, selection, raw frames, policy switch, controls, poll, RTL, widths and lock');
  }catch(e){
    console.error('Digital Twin test failed. Visible hint:',(await el('dt-hint').textContent({timeout:1000}).catch(()=>''))?.slice(0,140),'errors:',errors);
    throw e;
  }finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
