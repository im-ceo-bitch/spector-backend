// Explicit opt-in. The caller provides a fresh spector_lab_test, never a shared installation.
const assert=require('node:assert/strict');
const useWebKit=process.env.LAB_WEBKIT==='1';
const {chromium,webkit}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const {writeFileSync}=require('node:fs');
const {join}=require('node:path');
const origin=process.env.LAB_QA_ORIGIN;
assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(process.env.SPECTOR_LAB_MODE,'sandbox');
assert.equal(new URL(process.env.SPECTOR_LAB_DATABASE_URL).pathname,'/spector_lab_test');
assert.equal(process.env.LAB_QA_DISPOSABLE,'yes');
const token=process.env.SPECTOR_LAB_TOKEN;
assert.match(token,/^[a-f0-9]{64}$/);
(async()=>{
  const browser=await (useWebKit?webkit:chromium).launch({headless:true,executablePath:(useWebKit?process.env.WEBKIT_PATH:process.env.CHROMIUM_PATH)||undefined});
  const page=await browser.newPage({viewport:{width:1440,height:1050},acceptDownloads:true});
  const errors=[];
  page.on('pageerror',e=>errors.push(e.message));
  page.on('console',m=>{if(m.type()==='error')errors.push(m.text());});
  page.on('request',r=>{if(!r.url().startsWith(origin+'/')&&!r.url().startsWith('blob:'))errors.push('unexpected origin');});
  const click=id=>page.locator('#'+id).click();
  const view=name=>page.locator('[data-view="'+name+'"]').click();
  const capture=async name=>{
    if(!process.env.LAB_SCREENSHOT_DIR||useWebKit)return;
    await page.evaluate(()=>document.fonts.ready);
    await page.waitForTimeout(320);
    await page.screenshot({path:join(process.env.LAB_SCREENSHOT_DIR,name+'.png'),fullPage:true});
  };
  try{
    const response=await page.goto(origin);
    assert.match(response.headers()['content-security-policy'],/font-src 'self'/);
    await capture('access');
    await page.fill('#token',token);await click('connect');
    await page.waitForFunction(()=>document.querySelector('#cc-message').textContent==='No experiments yet.');
    await capture('empty');
    for(const [name,mode,benchmark,n] of [
      ['Jeddah · Makkah corridor','coarse',false,4500],
      ['Riyadh · Demand sensitivity','coarse',true,1200],
      ['Riyadh · Airport and city','twin',false,19000]
    ]) {
      await click('cc-new');
      await click('tab-scenario');
      if(n===4500)await capture('studio');
      const preset=n===4500?'jeddah-makkah':'riyadh-airport';
      if(await page.inputValue('#preset')!==preset){
        await page.selectOption('#preset',preset);
        await page.waitForFunction(()=>!document.querySelector('#launch').disabled);
      }
      await page.fill('#requests',String(n));await page.fill('#scenario-name',name);
      await click('tab-settings');
      await page.selectOption('#simulation-mode',mode);
      await page.locator('#bench-enabled').setChecked(benchmark);
      await click('launch');
      // The engine rounds demand upward per period. 317 + 672 + 513 = 1,502.
      if(benchmark)assert.match(await page.innerText('#review-facts'),/8,106/);
      const result=page.waitForResponse(r=>r.url()===origin+'/v1/lab/runs'&&r.request().method()==='POST');
      await click('confirm-run');const accepted=await result;
      assert.equal(accepted.status(),202);
      const submitted=await accepted.json();
      if(benchmark)assert.equal(submitted.total_requests,8106);
      await page.waitForFunction(id=>document.querySelector('#current-id').textContent===id&&document.querySelector('#current-state').textContent==='Completed',submitted.run_id,{timeout:120000});
      if(await page.locator('#feedback').isVisible())await click('dismiss');
      await view('overview');await page.locator('#cc-ready').waitFor({state:'visible'});
      assert.equal(await page.inputValue('#cc-run'),submitted.run_id);
      assert.equal(await page.locator('.cc-tile').count(),4);
      assert.equal(await page.locator('#cc-map').isVisible(),n!==4500);
      const raw=await page.request.get(origin+'/v1/lab/runs/'+submitted.run_id,{headers:{Authorization:'Bearer '+token}});
      const d=await raw.json();assert.equal(d.report.synthetic,true);assert.equal(d.status,'completed');
      const r=d.report;
      const rides=benchmark?r.variants[0].stats.find(q=>q.metric==='completed').spector_mean_milli/1000:
        mode==='twin'?r.spector.app.completed+r.spector.street.completed:r.spector.metrics.counts.completed_by_horizon;
      assert.equal(await page.locator('.trips .cc-value').textContent(),new Intl.NumberFormat('en-US',{maximumFractionDigits:2}).format(rides));
      if(process.env.LAB_SCREENSHOT_DIR)writeFileSync(join(process.env.LAB_SCREENSHOT_DIR,n+'.json'),JSON.stringify(d));
      console.log('Verified',name,'logical workload',d.total_requests,'completed',rides);
      await page.locator('.trips').click();await page.locator('#metric-dialog').waitFor();
      if(benchmark)assert.match(await page.innerText('#metric-interval'),/95%/);
      await page.keyboard.press('Escape');
      await click('cc-proof');await page.locator('#report-body').waitFor({state:'visible'});
      const download=page.waitForEvent('download');await click('export');
      const exported=JSON.parse(require('node:fs').readFileSync(await (await download).path()));
      assert.deepEqual(exported.report,r);
      await view('overview');
    }
    await capture('command-center');
    await page.locator('.wait').click();await capture('metric');await click('close-metric');
    await click('theme');await capture('dark');
    await click('language');await capture('ar');
    assert.equal(await page.locator('html').getAttribute('dir'),'rtl');
    for(const width of [320,390,768,1024,1440]){
      await page.setViewportSize({width,height:900});
      for(const lang of ['ar','en']){
        if(await page.locator('html').getAttribute('lang')!==lang)await click('language');
        for(const v of ['studio','history','report','overview']){
          await view(v);
          assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'overflow '+width+' '+lang+' '+v);
        }
        if(width===390)await capture('mobile-'+lang);
      }
    }
    await page.focus('#cc-run');
    if(useWebKit)await page.selectOption('#cc-run',{index:1});else await page.keyboard.press('ArrowDown');
    assert.equal(await page.evaluate(()=>document.activeElement.id),'cc-run');
    await page.locator('#cc-ready').waitFor({state:'visible'});
    await click('lock');
    assert.equal(await page.locator('#workspace tbody tr').count(),0);
    assert.equal(await page.locator('#cc-metrics > *').count(),0);
    assert.deepEqual(errors,[]);
    console.log('PASS Rust API, SQL store, three executions, four views, five widths, two locales, export, lock');
  }catch(e){
    console.error('Visible feedback:',(await page.innerText('#feedback-message')).slice(0,150),'errors:',errors);
    throw e;
  }finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
