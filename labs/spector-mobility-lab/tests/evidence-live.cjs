'use strict';
// Read-only live browser QA. First run evidence-replay.cjs on an empty,
// private disposable Lab with the four UI-04 studies and optionally UI-05's
// million-request run. The same populated service can serve both browsers.
// LAB_WEBKIT=1 selects WebKit. Browser downloads stay in the temporary context.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const {chromium,webkit}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const env=process.env, origin=env.LAB_QA_ORIGIN, token=env.SPECTOR_LAB_TOKEN;
const engine=env.LAB_WEBKIT==='1'?webkit:chromium;
const cash='combined_base_halalas';
let stage='preflight';

function preflight(){
  assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
  assert.equal(env.LAB_QA_DISPOSABLE,'yes');
  assert.ok(/^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}$/.test(origin??''));
  assert.equal(new URL(origin).host,env.SPECTOR_LAB_BIND);
  const db=new URL(env.SPECTOR_LAB_DATABASE_URL);
  assert.ok(['postgres:','postgresql:'].includes(db.protocol)&&db.hostname==='127.0.0.1'&&
    db.pathname==='/spector_lab_test'&&!db.hash&&[...db.searchParams.keys()].every(k=>k==='sslmode'));
  assert.ok(/^[a-f0-9]{64}$/i.test(token??''));
}

async function get(route){
  const r=await fetch(origin+'/v1/lab'+route,{method:'GET',redirect:'error',signal:AbortSignal.timeout(15000),
    headers:{Authorization:'Bearer '+token}});
  assert.equal(r.status,200);
  return r.json();
}

function rawStats(variant,metric){
  return variant.stats.concat(variant.analysis?.stats??[]).find(row=>row.metric===metric);
}

async function main(){
  preflight();
  const {openEvidence}=await import('../src/evidence-bundle.js');
  const {registryValid,evidenceReady,sameRun}=await import('../src/overview.js');
  stage='completed replay fixtures';
  const cfg=await get('/config');
  assert.ok(cfg.runtime_mode==='sandbox'&&cfg.api_version===1&&cfg.max_workers===1);
  const rows=await get('/runs');
  assert.ok(registryValid(rows,cfg.max_retained)&&[4,5].includes(rows.length));
  assert.ok(rows.every(r=>r.status==='completed'&&r.execution_build===cfg.build));
  const details=[];
  for(const row of rows){
    const detail=await get('/runs/'+row.run_id);
    assert.ok(sameRun(row,detail)&&evidenceReady(detail)&&detail.report.synthetic);
    details.push(detail);
  }
  const [airport,limited,pilgrimage,corridor]=[112,425,300,1030].map(size=>
    details.find(r=>r.fleet_size===size&&r.benchmark));
  assert.ok(airport&&limited&&pilgrimage&&corridor);
  const million=details.find(r=>!r.benchmark&&r.total_requests===1000000&&r.twin);
  if(rows.length===5)assert.ok(million);

  const browser=await engine.launch({headless:true,executablePath:
    (engine===webkit?env.WEBKIT_PATH:env.CHROMIUM_PATH)||undefined});
  try{
    const page=await browser.newPage({viewport:{width:1440,height:960},locale:'en-US',colorScheme:'light',
      serviceWorkers:'block',acceptDownloads:true});
    page.setDefaultTimeout(15000);
    const el=id=>page.locator('#'+id);
    const click=id=>el(id).click();
    const read=id=>el(id).innerText();
    const visible=id=>el(id).waitFor({state:'visible'});
    const hidden=id=>el(id).waitFor({state:'hidden'});
    const settle=()=>page.evaluate(async()=>{
      await document.fonts.ready;
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve())));
    });
    const errors=[];
    page.on('pageerror',()=>errors.push('page error'));
    page.on('console',msg=>{if(msg.type()==='error')errors.push('console error');});
    let localImport=false;
    const allowed=new Set(['/v1/lab/config','/v1/lab/runs','/v1/lab/scenarios/catalog',
      '/v1/lab/presets/riyadh-airport',...rows.map(r=>'/v1/lab/runs/'+r.run_id)]);
    await page.route('**/*',route=>{
      const req=route.request(),url=new URL(req.url()),p=url.pathname;
      const asset=/^\/assets\/[a-zA-Z0-9_-]+\.(css|js|webp|png|woff2?|ttf|txt)$/.test(p);
      const publicRead=asset||p==='/'||p==='/favicon.ico';
      if(url.origin!==origin||url.search||url.hash||url.username||url.password||req.method()!=='GET'||
        req.postData()||(!publicRead&&!allowed.has(p))||(publicRead&&req.headers().authorization)||
        (localImport&&!publicRead&&p!=='/v1/lab/runs')){
        errors.push('unexpected traffic');
        return route.abort();
      }
      return route.continue();
    });

    async function branding(theme){
      await settle();
      const marks=await page.locator('.topbar .brand img').evaluateAll(async nodes=>{
        await Promise.all(nodes.map(img=>img.decode()));
        return nodes.map(img=>({
          file:new URL(img.currentSrc).pathname, width:img.naturalWidth,height:img.naturalHeight,
          variant:img.classList.contains('sl-light')?'light':img.classList.contains('sl-dark')?'dark':'',
          shown:!!(img.getClientRects().length&&getComputedStyle(img).display!=='none'&&
            getComputedStyle(img).visibility!=='hidden'&&+getComputedStyle(img).opacity>0),
        }));
      });
      assert.equal(marks.length,4);
      for(const tone of ['light','dark'])for(const kind of ['symbol','word']){
        const mark=marks.find(m=>m.file==='/assets/spector-'+kind+'-'+tone+'.png');
        assert.ok(mark&&mark.width>0&&mark.height>0&&mark.variant===tone);
        assert.equal(mark.shown,tone===theme);
      }
      assert.equal(await page.locator('.topbar .sl-labs').innerText(),'Labs');
    }

    async function select(d){
      await el('ev-run').selectOption(d.run_id);
      await page.waitForFunction(id=>!document.getElementById('ev-brief').hidden&&
        document.getElementById('ev-source').textContent.includes(id),d.run_id);
      assert.equal(await el('ev-run').inputValue(),d.run_id);
    }
    async function expectDelta(variant,metric){
      const stat=rawStats(variant,metric);
      assert.ok(stat);
      const money=metric===cash;
      const display=n=>new Intl.NumberFormat('en-US',{signDisplay:'exceptZero',
        minimumFractionDigits:money?2:0,maximumFractionDigits:money?2:3}).format(n/(money?100000:1000));
      assert.equal(await read('ev-delta'),display(stat.mean_delta_milli));
      if(stat.ci95_low_milli!=null)assert.equal(await page.locator('#ev-ci bdi').innerText(),
        display(stat.ci95_low_milli)+' … '+display(stat.ci95_high_milli));
      assert.equal(await page.locator('#ev-bars button').count(),variant.pairs.length);
    }

    stage='gate and four decoded image files';
    await page.goto(origin);
    await visible('gate');
    await branding('light');
    await click('theme');await branding('dark');await click('theme');
    await el('token').fill(token);
    await click('connect');
    await visible('workspace');
    await page.locator('[data-view=report]').click();
    await page.waitForFunction(n=>document.getElementById('ev-run').options.length===n,rows.length);
    stage='paired financial result and outcome selection';
    await select(limited);
    const base=limited.report.variants[0];
    await expectDelta(base,cash);
    assert.equal(await read('ev-delta'),'+91.07');
    assert.ok((await read('ev-tradeoff')).includes('cancellations'));
    const bars=page.locator('#ev-bars button');
    await bars.first().focus();await page.keyboard.press('End');
    assert.equal(await bars.last().getAttribute('aria-pressed'),'true');
    assert.ok((await read('ev-pointer')).includes(String(base.pairs.at(-1).seed)));
    for(const metric of ['completed','passenger_cancelled','no_supply',cash]){
      await page.locator('#ev-tiles button[data-tile="'+metric+'"]').click();
      await expectDelta(base,metric);
    }
    stage='airport stress conditions';
    await select(airport);
    const conditions=page.locator('#ev-conditions button');
    assert.equal(await conditions.count(),3);
    for(const [i,variant] of airport.report.variants.entries()){
      await conditions.nth(i).click();
      assert.equal(await conditions.nth(i).getAttribute('aria-pressed'),'true');
      await expectDelta(variant,cash);
    }
    stage='zero effect and absent commercial assumptions';
    await select(pilgrimage);
    await expectDelta(pilgrimage.report.variants[0],cash);
    await select(corridor);
    await expectDelta(corridor.report.variants[0],'completed');
    assert.equal(await page.locator('#ev-comparison [data-metric="'+cash+'"]').count(),0);
    if(million){
      stage='single-run uncertainty boundary';
      await select(million);
      assert.equal(await page.locator('#ev-bars button').count(),0);
      assert.equal(await page.locator('#ev-ci bdi').count(),0);
    }

    stage='presentation and keyboard return';
    await select(limited);
    await click('ev-present');
    assert.equal(await el('ev-present').getAttribute('aria-pressed'),'true');
    await hidden('ev-technical');
    await page.keyboard.press('Escape');
    await visible('ev-technical');
    assert.equal(await el('ev-present').getAttribute('aria-pressed'),'false');

    for(const width of [1440,1024,768,390,320]){
      await page.setViewportSize({width,height:900});
      for(const lang of ['ar','ru','en']){
        stage='layout '+lang+' '+width;
        await page.locator('#language').selectOption(lang);
        assert.equal(await page.locator('html').getAttribute('dir'),lang==='ar'?'rtl':'ltr');
        const theme=lang==='ar'?'dark':'light';
        if(await page.locator('html').getAttribute('data-theme')!==theme)await click('theme');
        await branding(theme);
        assert.equal(await el('ev-run').inputValue(),limited.run_id);
        const heading=await page.locator('#report-view h1').first().textContent();
        if(lang==='ar')assert.match(heading,/[\u0600-\u06ff]/);
        else if(lang==='ru'){assert.match(heading,/[А-Яа-яЁё]/);assert.equal(await read('ev-delta'),'+91,07');}
        else assert.equal(await read('ev-delta'),'+91.07');
        assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
        if(width<=390){
          for(const detail of [airport,pilgrimage,corridor,million,limited].filter(Boolean)){
            stage='mobile layout '+lang+' '+width+' fleet '+detail.fleet_size;
            await select(detail);await settle();
            assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1));
          }
        }
      }
    }
    await page.setViewportSize({width:1440,height:960});
    stage='single pack exact export';
    await click('ev-pack');
    await visible('ev-dialog');
    const picks=page.locator('#ev-picks input[type=checkbox]');
    assert.equal(await picks.count(),rows.length);
    assert.equal(await page.locator('#ev-picks input:checked').count(),1);
    assert.ok((await page.locator('#ev-picks label:has(input:checked)').innerText()).includes(limited.run_id.slice(0,8)));
    const [file]=await Promise.all([page.waitForEvent('download'),click('ev-save')]);
    const raw=fs.readFileSync(await file.path(),'utf8');
    const envelope=JSON.parse(raw);
    assert.equal(file.suggestedFilename(),'spector-evidence-'+envelope.sha256.slice(0,12)+'.json');
    assert.ok(!raw.includes(token)&&!raw.includes(env.SPECTOR_LAB_DATABASE_URL));
    assert.deepEqual(await openEvidence(raw),[limited]);
    await hidden('ev-dialog');

    stage='tamper rejection preserves live selection';
    await select(airport);
    await click('ev-pack');
    await visible('ev-dialog');
    localImport=true;
    const load=text=>el('ev-file').setInputFiles({name:'proof.json',mimeType:'application/json',buffer:Buffer.from(text)});
    envelope.runs[0].report.variants[0].analysis.stats[0].mean_delta_milli++;
    await load(JSON.stringify(envelope));
    await page.waitForFunction(()=>!document.getElementById('ev-import').disabled&&
      document.getElementById('ev-error').textContent.includes('Could not verify'));
    await hidden('ev-banner');
    assert.equal(await el('ev-run').inputValue(),airport.run_id);
    await expectDelta(airport.report.variants[0],cash);
    stage='detached local evidence and source identity';
    await load(raw);
    await visible('ev-banner');
    await hidden('ev-dialog');
    await hidden('ev-technical');
    assert.equal(await el('ev-run').inputValue(),limited.run_id);
    assert.equal(await page.locator('#ev-run option').count(),1);
    assert.ok((await read('ev-source')).includes(envelope.sha256));
    await expectDelta(base,cash);
    localImport=false;
    await click('ev-back');
    await hidden('ev-banner');
    await visible('ev-technical');
    assert.equal(await el('ev-run').inputValue(),airport.run_id);
    assert.equal(await page.locator('#ev-run option').count(),rows.length);
    await expectDelta(airport.report.variants[0],cash);

    stage='print brief preserves base and adverse conditions';
    await conditions.nth(1).click();
    await page.evaluate(()=>window.dispatchEvent(new Event('beforeprint')));
    const sheet=page.locator('#ev-paper .ev-sheet');
    assert.equal(await sheet.count(),1);
    assert.equal(await sheet.locator('.ev-paper-grid>div').count(),3);
    assert.ok((await sheet.locator('.ev-print-focus').textContent()).includes('+2.26'));
    assert.ok((await sheet.locator('footer').textContent()).includes(airport.scenario_sha256));
    await page.evaluate(()=>window.dispatchEvent(new Event('afterprint')));
    assert.equal(await sheet.count(),0);

    stage='lock clears imported records and print content';
    await click('ev-pack');await visible('ev-dialog');
    await load(raw);await visible('ev-banner');
    await click('lock');
    await visible('gate');
    await hidden('workspace');
    assert.equal(await el('token').inputValue(),'');
    assert.equal(await el('ev-file').inputValue(),'');
    for(const id of ['ev-picks','ev-conditions','ev-context','ev-source','ev-delta','ev-ci',
      'ev-bars','ev-pointer','ev-tiles','ev-comparison','ev-cross','ev-paper','ev-error']){
      assert.equal((await el(id).textContent()).trim(),'',id);
    }
    // An empty placeholder may remain after the select is reset.
    assert.ok(await el('ev-run').evaluate(n=>!n.value&&Array.from(n.options).every(o=>o.value==='')));
    assert.ok(await page.locator('#report-view').evaluate((node,keys)=>keys.every(key=>
      !node.textContent.includes(key)),[envelope.sha256,...rows.flatMap(r=>[r.run_id,r.scenario_sha256])]));
    stage='immutable registry and browser traffic';
    assert.deepEqual(await get('/runs'),rows);
    assert.deepEqual(errors,[]);
    console.log('PASS Evidence Center',engine.name(),rows.length,
      'replayed runs, source metrics, 4 logos, 15 layouts, presentation, export, local rejection and import, print lifecycle, lock, GET only');
  }finally{await browser.close();}
}

main().catch(error=>{
  const trace=String(error.stack??'').split('\n').find(line=>line.includes('evidence-live.cjs:'));
  const line=trace?.match(/evidence-live\.cjs:(\d+)/)?.[1];
  console.error('FAIL Evidence Center',engine.name(),stage,line?'line '+line:'');
  process.exitCode=1;
});
