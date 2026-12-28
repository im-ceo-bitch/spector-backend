// Read-only acceptance check for a disposable local Lab. Populate it first with
// a UI-04 three-arm, hybrid commercial benchmark and a coarse benchmark without
// economics. No fixed run IDs, seed values or Saudi scenario names are required.
// LAB_QA_EMPTY=yes instead checks the initial state on an empty registry.
'use strict';
const assert=require('node:assert/strict');
const {join}=require('node:path');
const {chromium,webkit}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const env=process.env,origin=env.LAB_QA_ORIGIN,token=env.SPECTOR_LAB_TOKEN;
assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.LAB_QA_DISPOSABLE,'yes');
assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
const database=new URL(env.SPECTOR_LAB_DATABASE_URL);
assert.ok(['localhost','127.0.0.1','[::1]'].includes(database.hostname));
assert.equal(database.pathname,'/spector_lab_test');
assert.match(token??'',/^[a-f0-9]{64}$/);
const useWebKit=env.LAB_WEBKIT==='1',engine=useWebKit?webkit:chromium;
const runs=origin+'/v1/lab/runs';

// Check the localized signed mean against the Rust statistic, independently
// of the browser's reader. Do not subtract two separately rounded UI means.
function checkMean(text,raw,metric){
  if(raw===null){assert.equal(text.trim(),'—');return;}
  const monetary=metric.startsWith('combined_');
  assert.ok(Number.isSafeInteger(raw));
  const shown=text.replace(/[\u061c\u200e\u200f\u2066-\u2069,٬\s]/gu,'')
    .replace(/[٠-٩]/gu,c=>String(c.codePointAt(0)-0x660)).replace('٫','.').replace('−','-');
  assert.match(shown,/^[+-]?\d+(?:\.\d+)?$/);
  const places=(shown.split('.')[1]||'').length;
  if(monetary)assert.ok(places>=2&&places<=5,'Expected SAR precision, received '+shown);
  const divisor=monetary||metric.endsWith('_bps')?100:metric==='empty_meters'?1000:1;
  const expected=raw/(1000*divisor);
  assert.equal(Math.sign(Number(shown)),Math.sign(raw),'Delta lost its sign or rounded to zero');
  if(expected>0)assert.ok(shown.startsWith('+'),'Missing positive sign');
  assert.ok(Math.abs(Number(shown)-expected)<=0.5*10**(-places)+Number.EPSILON*Math.max(1,Math.abs(expected)),
    'Displayed '+shown+' instead of '+expected);
}

(async()=>{
  const browser=await engine.launch({headless:true,executablePath:(useWebKit?env.WEBKIT_PATH:env.CHROMIUM_PATH)||undefined});
  const page=await browser.newPage({viewport:{width:1440,height:1050},locale:'en-US',serviceWorkers:'block'});
  const errors=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('console',m=>{if(m.type()==='error')errors.push(m.text());});
  await page.route('**/*',route=>{
    const req=route.request();
    if(!req.url().startsWith(origin+'/')||req.method()!=='GET'){
      errors.push('Forbidden network request on the read-only page: '+req.method());
      return route.abort();
    }
    return route.continue();
  });
  const el=id=>page.locator('#'+id);
  const click=id=>el(id).click();
  const visible=id=>el(id).waitFor({state:'visible'});
  const options=id=>el(id).evaluate(s=>Array.from(s.options,o=>o.value));
  const settle=()=>page.evaluate(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve()))));
  const open=()=>page.locator('[data-view=experiment]').click();
  async function get(suffix=''){
    const response=await page.request.get(runs+suffix,{headers:{Authorization:'Bearer '+token},maxRedirects:0});
    assert.equal(response.status(),200);
    return response.json();
  }
  async function capture(name){
    if(!env.LAB_SCREENSHOT_DIR||useWebKit)return;
    await page.evaluate(()=>document.fonts.ready);
    await settle();
    await page.screenshot({path:join(env.LAB_SCREENSHOT_DIR,'experiment-'+name+'.png'),fullPage:true});
  }
  async function selectRun(d){
    if(await el('xp-run').inputValue()!==d.run_id)await el('xp-run').selectOption(d.run_id);
    await visible('xp-ready');
    await settle();
    assert.equal(await el('xp-run').inputValue(),d.run_id);
    assert.ok(await el('xp-state').isHidden());
    assert.equal(await page.locator('#xp-arms button[data-arm]').count(),d.report.variants.length);
  }
  async function verify(variant,metric){
    await settle();
    const stat=[...variant.stats,...(variant.analysis?.stats??[])].find(q=>q.metric===metric);
    assert.ok(stat,metric+' missing from source');
    const money=metric.startsWith('combined_');
    assert.equal(await el('xp-metric').inputValue(),money?'combined':metric);
    checkMean(await el('xp-value').innerText(),stat.mean_delta_milli,metric);
    assert.equal(await page.locator('#xp-bars button').count(),variant.pairs.length);
    assert.deepEqual(await options('xp-seed'),variant.pairs.map(p=>String(p.seed)));
  }
  async function setup(){
    await click(env.LAB_QA_EMPTY==='yes'?'xp-setup':'xp-new');
    await visible('pane-settings');
    assert.equal(await el('simulation-mode').inputValue(),'twin');
    assert.ok(await el('bench-enabled').isChecked());
    assert.ok(await el('econ-enabled').isChecked());
    assert.equal(await page.locator('dialog[open]').count(),0);
  }
  async function lock(){
    await click('lock');
    await visible('gate');
    assert.equal(await el('token').inputValue(),'');
    for(const id of ['xp-run','xp-seed'])assert.deepEqual(await options(id),[]);
    assert.equal(await page.locator('#xp-bars button').count(),0);
    for(const id of ['xp-ledger','xp-value','xp-hashes'])assert.equal((await el(id).textContent()).trim(),'');
    assert.deepEqual(errors,[]);
  }
  try{
    const registry=await get(),eligible=registry.filter(r=>r.status==='completed'&&r.benchmark);
    await page.goto(origin);
    await el('token').fill(token);
    await click('connect');
    await visible('workspace');
    if(env.LAB_QA_EMPTY==='yes'){
      assert.equal(registry.length,0);
      await open();
      await visible('xp-setup');
      await visible('xp-state');
      assert.ok(await el('xp-ready').isHidden());
      await setup();
      await lock();
      console.log('PASS Experiment Lab',engine.name(),'empty registry, setup and lock');
      return;
    }
    const plain=eligible.find(row=>!row.twin&&!row.commercial);
    assert.ok(plain,'Prepare a completed coarse benchmark without commercial inputs');
    const coarse=await get('/'+encodeURIComponent(plain.run_id));
    // Prefer exercising a non-zero effect for the sign and unit checks. A
    // control with exact ties is also a valid prepared database.
    let hybrid;
    for(const row of eligible.filter(r=>r.twin&&r.commercial)){
      const d=await get('/'+encodeURIComponent(row.run_id));
      if(d.report?.variants?.length!==3||!d.report.variants.every(v=>v.analysis?.version===1))continue;
      hybrid=d;
      if(d.report.variants.some(v=>v.analysis.stats.some(q=>q.metric==='combined_base_halalas'&&q.mean_delta_milli!==0)))break;
    }
    assert.ok(hybrid,'Prepare a completed hybrid commercial comparison with demand and traffic arms');
    for(const d of [hybrid,coarse]){
      assert.equal(d.report.report_kind,'paired_benchmark');
      assert.equal(d.report.synthetic,true);
      assert.equal(d.report.runtime_mode,'sandbox');
      assert.equal(d.report.operator_baseline_available,false);
    }
    await open();
    await visible('xp-ready');
    assert.deepEqual((await options('xp-run')).sort(),eligible.map(r=>r.run_id).sort());
    await selectRun(coarse);
    const control=coarse.report.variants.find(v=>v.arm==='base');
    await verify(control,'completed');
    assert.ok(await el('xp-market').isHidden());
    assert.ok(!(await options('xp-metric')).includes('combined'));
    await selectRun(hybrid);
    const arm=name=>hybrid.report.variants.find(v=>v.arm===name);
    const chooseArm=name=>page.locator('#xp-arms button[data-arm="'+name+'"]').click();
    const chooseCase=i=>page.locator('#xp-costs button[data-case="'+i+'"]').click();
    await visible('xp-market');
    await verify(arm('base'),'combined_base_halalas');
    const rows=page.locator('#xp-effect button');
    assert.equal(await rows.count(),hybrid.report.variants.length);
    for(const [i,condition] of hybrid.report.variants.entries()){
      await rows.nth(i).click();
      assert.equal(await rows.nth(i).getAttribute('aria-pressed'),'true');
      await verify(condition,'combined_base_halalas');
      const q=condition.analysis.stats.find(x=>x.metric==='combined_base_halalas');
      checkMean(await rows.nth(i).locator('bdi').first().textContent(),q.mean_delta_milli,q.metric);
    }
    await chooseArm('base');
    await capture('desktop');
    for(const name of ['demand','traffic','base']){
      const v=arm(name);
      await chooseArm(name);
      await verify(v,'combined_base_halalas');
      for(const [i,label] of [[0,'low'],[2,'high'],[1,'base']]){
        await chooseCase(i);
        await verify(v,'combined_'+label+'_halalas');
      }
      for(const id of ['completed','completed_bps','passenger_cancelled','no_supply','p95_pickup_seconds','empty_meters']){
        await el('xp-metric').selectOption(id);
        await verify(v,id);
        if(id==='passenger_cancelled'){
          const colors=await page.locator('#xp-bars button i').evaluateAll(nodes=>nodes.map(n=>n.className));
          for(const [i,p] of v.pairs.entries()){
            const d=p.spector.passenger_cancelled-p.baseline.passenger_cancelled;
            assert.equal(colors[i],d===0?'':d<0?'good':'loss');
          }
        }
        if(id==='completed_bps')assert.match(await el('xp-means').textContent(),/%/);
      }
      await el('xp-metric').selectOption('combined');
    }
    await chooseArm('traffic');
    await chooseCase(2);
    const v=arm('traffic'),seeds=v.pairs.map(p=>String(p.seed));
    await verify(v,'combined_high_halalas');
    const bars=page.locator('#xp-bars button');
    await bars.last().click();
    assert.equal(await el('xp-seed').inputValue(),seeds.at(-1));
    await el('xp-seed').selectOption(seeds[0]);
    await bars.nth(1).focus();
    await page.keyboard.press('Enter');
    assert.equal(await el('xp-seed').inputValue(),seeds[1]);
    const summary=page.locator('#xp-audit > summary');
    if(!await el('xp-audit').evaluate(n=>n.open))await summary.click();
    await visible('xp-ledger');
    assert.match(await el('xp-ledger').innerText(),/\d/);
    // The read-only registry refresh must preserve state, proof and focus.
    await el('xp-seed').focus();
    const receipt=await page.waitForResponse(r=>r.url()===runs&&r.request().method()==='GET',{timeout:15000});
    assert.ok(receipt.ok());
    await receipt.finished();
    await settle();
    assert.equal(await page.evaluate(()=>document.activeElement.id),'xp-seed');
    assert.equal(await el('xp-run').inputValue(),hybrid.run_id);
    assert.equal(await el('xp-seed').inputValue(),seeds[1]);
    assert.ok(await el('xp-ledger').isVisible());
    await verify(v,'combined_high_halalas');
    for(const width of [1440,1024,768,390,320]){
      await page.setViewportSize({width,height:900});
      for(const lang of ['ar','en']){
        if(await page.locator('html').getAttribute('lang')!==lang)await click('language');
        assert.equal(await page.locator('html').getAttribute('dir'),lang==='ar'?'rtl':'ltr');
        await verify(v,'combined_high_halalas');
        await page.evaluate(()=>document.fonts.ready);
        assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'overflow '+width+' '+lang);
        if(width===390)await capture('mobile-'+lang);
      }
    }
    await click('xp-proof');
    await visible('report-body');
    assert.equal(await el('report-caption').textContent(),hybrid.scenario_name);
    await click('report-experiment');
    await visible('xp-ready');
    assert.equal(await el('xp-run').inputValue(),hybrid.run_id);
    await selectRun(coarse);
    assert.ok(await el('xp-market').isHidden());
    await verify(control,'completed');
    await setup();
    await open();
    await visible('xp-ready');
    await lock();
    console.log('PASS Experiment Lab',engine.name(),'read-only, raw deltas, costs, arms, seeds, polling, RTL, layout, evidence, setup and lock');
  }finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
