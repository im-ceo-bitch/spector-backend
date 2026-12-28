'use strict';
// Live UI-05 acceptance. Each browser needs its own EMPTY disposable Lab,
// with process RSS support and a new private SPECTOR_LAB_PERF_DIR.
// Creates three 10,000-request jobs. LAB_WEBKIT=1 selects WebKit.
// Optional LAB_QA_INTERRUPTION=yes exercises series stop and cancellation
// on a slower debug build using one additional, deliberately interrupted job.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const {setTimeout:sleep}=require('node:timers/promises');
const {chromium,webkit}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const env=process.env,origin=env.LAB_QA_ORIGIN,token=env.SPECTOR_LAB_TOKEN;
const dir=env.SPECTOR_LAB_PERF_DIR;
const useWebKit=env.LAB_WEBKIT==='1',engine=useWebKit?webkit:chromium;
const uuid=/^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/;

function preflight(){
  assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
  assert.equal(env.LAB_QA_DISPOSABLE,'yes');
  assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
  assert.equal(env.SPECTOR_LAB_BIND,new URL(origin).host);
  const db=new URL(env.SPECTOR_LAB_DATABASE_URL);
  assert.ok(['postgres:','postgresql:'].includes(db.protocol));
  assert.equal(db.hostname,'127.0.0.1');
  assert.equal(db.pathname,'/spector_lab_test');
  assert.ok(/^[a-f0-9]{64}$/.test(token??''));
  assert.ok(dir&&path.isAbsolute(dir));
  const stat=fs.lstatSync(dir);
  assert.ok(stat.isDirectory()&&stat.uid===process.getuid()&&(stat.mode&0o077)===0);
  assert.deepEqual(fs.readdirSync(dir),[]);
}

async function get(endpoint){
  const response=await fetch(origin+'/v1/lab'+endpoint,{headers:{Authorization:'Bearer '+token},
    redirect:'error',signal:AbortSignal.timeout(12000)});
  assert.equal(response.status,200);
  return response.json();
}

function values(text){
  return (text.replace(/[٠-٩]/gu,c=>String(c.codePointAt(0)-0x660))
    .replace(/[,٬]/gu,'').replace(/٫/gu,'.').match(/\d+(?:\.\d+)?/g)??[]).map(Number);
}
function millis(text){
  const n=values(text).at(-1);
  assert.ok(Number.isFinite(n),'Duration missing: '+text);
  return Math.round(n*(/\bms\b/i.test(text)?1:1000));
}

async function main(){
  preflight();
  const {makeLoad}=await import('../src/performance-series.js');
  const cfg=await get('/config');
  assert.equal(cfg.runtime_mode,'sandbox');
  assert.equal(cfg.max_workers,1);
  assert.ok(cfg.build&&cfg.build!=='unversioned-local-build');
  const preset=await get('/presets/million-requests');
  const expected=makeLoad(preset,cfg,10000),large=makeLoad(preset,cfg,1000000);
  assert.deepEqual(await get('/runs'),[],'A fresh registry is required');
  const browser=await engine.launch({headless:true,executablePath:(useWebKit?env.WEBKIT_PATH:env.CHROMIUM_PATH)||undefined});
  try{
    const page=await browser.newPage({viewport:{width:1440,height:960},locale:'en-US',
      serviceWorkers:'block',acceptDownloads:true});
    const el=id=>page.locator('#'+id);
    const click=id=>el(id).click();
    const visible=id=>el(id).waitFor({state:'visible'});
    const read=id=>el(id).innerText();
    const settle=()=>page.evaluate(async()=>{
      await document.fonts.ready;
      await new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve())));
    });
    async function screenshot(name){
      if(env.LAB_SCREENSHOT_DIR&&!useWebKit){
        await settle();
        await page.screenshot({path:path.join(env.LAB_SCREENSHOT_DIR,'performance-'+name+'.png'),fullPage:true});
      }
    }
    const errors=[],ids=[];
    let reviewed=false,importing=false,interrupt=false,cancelExpected=false,cancels=0;
    page.on('pageerror',e=>errors.push(e.message));
    page.on('console',m=>{if(m.type()==='error')errors.push(m.text());});
    // Block unexpected traffic. Profile files stay local. Only the registry
    // refresh may overlap a file import, including a rejected file.
    await page.route('**/*',route=>{
      const req=route.request(),url=new URL(req.url()),p=url.pathname;
      try{
        assert.ok(url.origin===origin&&!url.search&&!url.hash&&!url.username&&!url.password);
        if(importing)assert.ok(p==='/v1/lab/runs'&&req.method()==='GET');
        if(req.method()==='POST'&&cancelExpected&&p==='/v1/lab/runs/'+ids[3]+'/cancel'){
          assert.equal(++cancels,1);
        }else if(req.method()==='POST'){
          assert.ok(reviewed&&ids.length<(interrupt?4:3)&&p==='/v1/lab/runs');
          const {run_id,...plan}=req.postDataJSON();
          assert.ok(uuid.test(run_id)&&!ids.includes(run_id));
          assert.deepEqual(plan,interrupt?large:expected);
          ids.push(run_id);
        }else{
          assert.ok(req.method()==='GET'&&!req.postData());
          assert.ok(p==='/'||p.startsWith('/assets/')||p==='/favicon.ico'||
            /^\/v1\/lab\/(config|runs|scenarios\/catalog|presets\/(riyadh-airport|million-requests))$/.test(p)||
            ids.some(id=>p==='/v1/lab/runs/'+id));
        }
      }catch{
        errors.push('Unexpected '+req.method()+' during '+(importing?'profile import':reviewed?'series':'review'));
        return route.abort();
      }
      return route.continue();
    });

    await page.goto(origin);
    await el('token').fill(token);
    await click('connect');
    await visible('workspace');
    await page.locator('[data-view=performance]').click();
    await visible('pf-empty');
    await click('pf-new');
    await visible('pf-dialog');
    await el('pf-size').selectOption('10000');
    await el('pf-rounds').selectOption('3');
    await el('pf-confirm').click({trial:true});
    assert.ok(values(await read('pf-plan')).includes(425));
    assert.deepEqual(ids,[]);
    assert.deepEqual(await get('/runs'),[]);
    await screenshot('review');
    reviewed=true;
    await click('pf-confirm');
    await page.waitForFunction(()=>document.querySelector('#pf-run').options.length===3&&
      document.querySelector('#pf-series').hidden&&!document.querySelector('#pf-ready').hidden,null,{timeout:90000});
    reviewed=false;
    assert.deepEqual(errors,[]);
    assert.equal(ids.length,3);
    const rows=await get('/runs');
    assert.equal(rows.length,3);
    const ascending=ids.map(id=>rows.find(r=>r.run_id===id));
    for(const [i,r] of ascending.entries()){
      assert.ok(r&&r.status==='completed'&&r.total_requests===10000&&r.processed_requests===10000);
      assert.ok(r.fleet_size===425&&r.seed===42&&r.scenario_sha256===rows[0].scenario_sha256);
      assert.ok(r.started_at_ms>=r.created_at_ms&&r.finished_at_ms>r.started_at_ms);
      if(i)assert.ok(r.created_at_ms>=ascending[i-1].finished_at_ms,'Runs overlapped');
    }
    const row=ascending.at(-1);
    assert.equal(await el('pf-run').inputValue(),row.run_id);
    const ordered=rows.map(r=>r.finished_at_ms-r.started_at_ms).sort((a,b)=>a-b);
    const speed=Math.round(1000*row.total_requests/(row.finished_at_ms-row.started_at_ms));
    const stats=await page.locator('#pf-stats dd').allInnerTexts();
    assert.deepEqual(stats.map(millis),[ordered[1],ordered[2],ordered[0],ordered[2]]);
    assert.deepEqual(values(await read('pf-speed')),[speed]);
    assert.ok(await el('pf-export').isDisabled());

    const paths=ids.map(id=>path.join(dir,id+'.json'));
    for(let i=0;i<100&&!paths.every(f=>fs.existsSync(f));i++)await sleep(50);
    const profiles=paths.map(f=>{
      const st=fs.lstatSync(f);
      assert.ok(st.isFile()&&st.size>0&&st.size<=65536);
      return JSON.parse(fs.readFileSync(f,'utf8'));
    });
    for(const [i,p] of profiles.entries()){
      assert.equal(p.run_id,ids[i]);
      assert.equal(p.scenario_sha256,ascending[i].scenario_sha256);
    }
    const profile=profiles.at(-1);
    importing=true;
    // A stale digest must reject the whole selection, including a valid file.
    const bad={...profiles[0],scenario_sha256:'0'.repeat(64)};
    const file=(name,p)=>({name,mimeType:'application/json',buffer:Buffer.from(JSON.stringify(p))});
    const prior=await read('pf-feedback');
    await el('pf-files').setInputFiles([file('valid.json',profile),file('stale.json',bad)]);
    await page.waitForFunction(text=>document.querySelector('#pf-feedback').innerText!==text,prior);
    assert.ok(await el('pf-export').isDisabled());
    await el('pf-files').setInputFiles(paths);
    await page.waitForFunction(()=>!document.querySelector('#pf-export').disabled);
    await settle();
    importing=false;
    assert.deepEqual(errors,[]);
    const [download]=await Promise.all([page.waitForEvent('download'),click('pf-export')]);
    assert.deepEqual(JSON.parse(fs.readFileSync(await download.path(),'utf8')),profile);
    await click('pf-memory');
    await visible('pf-cursor');
    const cursor=el('pf-cursor');
    const first=profile.samples[0],last=profile.samples.at(-1);
    assert.equal(await cursor.getAttribute('max'),String(profile.samples.length-1));
    for(const [key,point] of [['Home',first],['End',last]]){
      await cursor.press(key);
      assert.ok(point[2]>0,'RSS support is required');
      const [seconds,mib]=values(await read('pf-point'));
      assert.ok(Math.abs(seconds-point[0]/1000000)<=0.000501);
      assert.ok(Math.abs(mib-point[2]/1024)<=0.005001);
    }
    await screenshot('memory');
    await click('pf-repeat');
    await cursor.press('Home');
    for(let i=0;i<3;i++){
      if(i)await cursor.press('ArrowRight');
      assert.deepEqual(values(await read('pf-point')),[i+1,ascending[i].finished_at_ms-ascending[i].started_at_ms]);
    }
    await screenshot('repeats');
    await click('pf-throughput');
    await click('pf-duration');
    await click('pf-progress');
    for(const [key,point] of [['Home',first],['End',last]]){
      await cursor.press(key);
      const [seconds,requests]=values(await read('pf-point'));
      assert.ok(Math.abs(seconds-point[0]/1000000)<=0.000501);
      assert.equal(requests,point[1]);
    }
    for(const width of [1440,1024,768,390,320]){
      await page.setViewportSize({width,height:900});
      for(const lang of ['ar','en']){
        if(await page.locator('html').getAttribute('lang')!==lang)await click('language');
        await settle();
        assert.equal(await page.locator('html').getAttribute('dir'),lang==='ar'?'rtl':'ltr');
        assert.equal(await el('pf-run').inputValue(),row.run_id);
        assert.deepEqual(values(await read('pf-speed')),[speed]);
        assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),'Overflow '+width+' '+lang);
        if(width===1440||width===390)await screenshot(width+'-'+lang);
      }
    }
    let finalRows=rows;
    if(env.LAB_QA_INTERRUPTION==='yes'){
      assert.equal(profiles[0].debug_assertions,true,'Use a debug build for interruption QA');
      await page.setViewportSize({width:1024,height:800});
      await click('pf-new');
      await el('pf-size').selectOption('1000000');
      await el('pf-rounds').selectOption('5');
      interrupt=reviewed=true;
      await click('pf-confirm');
      await visible('pf-cancel');
      reviewed=false;
      assert.equal(ids.length,4);
      await click('pf-stop');
      await el('pf-series').waitFor({state:'hidden'});
      assert.equal(cancels,0);
      await page.waitForFunction(()=>document.querySelector('#pf-status').dataset.status==='running');
      assert.equal(await el('pf-run').inputValue(),ids[3]);
      cancelExpected=true;
      page.once('dialog',dialog=>dialog.accept());
      await click('pf-cancel');
      await page.waitForFunction(()=>document.querySelector('#pf-status').dataset.status==='cancelled');
      cancelExpected=false;
      assert.equal(cancels,1);
      assert.ok(await el('pf-proof').isHidden());
      assert.ok(await el('pf-export').isDisabled());
      assert.equal(await read('pf-speed'),'—');
      finalRows=await get('/runs');
      assert.equal(finalRows.length,4);
      assert.equal(finalRows[0].run_id,ids[3]);
      assert.equal(finalRows[0].status,'cancelled');
      assert.deepEqual(finalRows.slice(1),rows);
      assert.equal((await get('/runs/'+ids[3])).report,null);
      assert.equal(fs.existsSync(path.join(dir,ids[3]+'.json')),false);
      console.log('PASS series stop preserves current job and explicit cancel excludes it from measurements');
    }
    await click('lock');
    await visible('gate');
    assert.equal(await el('token').inputValue(),'');
    assert.equal(await page.locator('#pf-run option').count(),0);
    for(const id of ['pf-info','pf-peers','pf-stats','pf-jobs','pf-speed','pf-point','pf-feedback']){
      assert.equal((await el(id).textContent()).trim(),'',id+' retained data after lock');
    }
    assert.equal(await el('pf-files').inputValue(),'');
    assert.deepEqual(await get('/runs'),finalRows);
    assert.deepEqual(errors,[]);
    console.log('PASS Performance Center',engine.name(),'3 × 10,000 serial jobs, validation, round trip, raw values, 10 layouts, lock');
  }finally{await browser.close();}
}

main().catch(e=>{
  const message=String(e.stack).replaceAll(token||'invalid-token','[redacted]');
  console.error(message.slice(0,1400));
  process.exitCode=1;
});
