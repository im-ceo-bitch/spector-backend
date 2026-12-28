// Optional Chromium test of the real frontend with an explicitly mocked API.
// This does NOT validate the Rust or PostgreSQL runtime.
// Usage: PLAYWRIGHT_MODULE=/path/to/playwright CHROMIUM_PATH=/path/to/chromium node tests/browser-fixture.cjs
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const {createServer}=require('node:http');
const {readFileSync}=require('node:fs');
const path=require('node:path');
const assert=require('node:assert/strict');
const root=path.resolve(__dirname,'..');
const fixture=name=>JSON.parse(readFileSync(path.join(root,'../examples/simulation',name)));
const preset=fixture('riyadh-airport.json'),report=fixture('reports/riyadh-airport.report.json');
const token='0123456789abcdef'.repeat(4);
const catalog=JSON.parse(readFileSync(path.join(root,'../spector-lab/data/saudi-catalog-v1.json')));
const dummyConfig={version:'browser-fixture-only',catalog_sha256:'a'.repeat(64)};
const runs=new Map();let attempts=[],ambiguous=true;
function response(res,status,data,type='application/json'){
  res.writeHead(status,{'Content-Type':type,'Cache-Control':'private, no-store','Content-Security-Policy':"default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; connect-src 'self'; img-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"});
  res.end(type==='application/json'?JSON.stringify(data):data);
}
const assets={'/':['index.html','text/html'],'/assets/app.js':['src/app.js','text/javascript'],'/assets/contracts.js':['src/contracts.js','text/javascript'],'/assets/styles.css':['src/styles.css','text/css']};
for(const [file,type] of Object.entries({'maps.js':'text/javascript','maps.css':'text/css','locales.js':'text/javascript','inter-cyrillic-regular.woff':'font/woff','inter-cyrillic-bold.woff':'font/woff','evidence.js':'text/javascript','evidence-data.js':'text/javascript','evidence-bundle.js':'text/javascript','evidence.css':'text/css','spector-symbol-dark.png':'image/png','spector-symbol-light.png':'image/png','spector-word-dark.png':'image/png','spector-word-light.png':'image/png','performance.js':'text/javascript','performance-data.js':'text/javascript','performance-series.js':'text/javascript','performance.css':'text/css','experiment.js':'text/javascript','experiment-data.js':'text/javascript','experiment-validation.js':'text/javascript','experiment.css':'text/css','twin.js':'text/javascript','replay.js':'text/javascript','twin.css':'text/css','studio.js':'text/javascript','recipe.js':'text/javascript','overview.js':'text/javascript','CupertinoIcons.ttf':'font/ttf','inter.woff2':'font/woff2','noto-sans-arabic.woff2':'font/woff2','riyadh-light.webp':'image/webp','riyadh-dark.webp':'image/webp'})){
  assets['/assets/'+file]=[(file.endsWith('.js')||file.endsWith('.css')?'src/':'assets/')+file,type];
}
const server=createServer(async(req,res)=>{
  if(assets[req.url]){const [file,type]=assets[req.url];return response(res,200,readFileSync(path.join(root,file)),type);}
  if(req.headers.authorization!=='Bearer '+token)return response(res,401,{code:'unauthorized',message:'Token required'});
  if(req.url==='/v1/lab/config')return response(res,200,{api_version:1,runtime_mode:'sandbox',scenario_kind:'assumed',build:'browser-fixture-not-rust',max_retained:128,generator:dummyConfig});
  if(req.url==='/v1/lab/scenarios/catalog')return response(res,200,{generator_version:dummyConfig.version,catalog_sha256:dummyConfig.catalog_sha256,catalog});
  if(req.url==='/v1/lab/scenarios/generate'&&req.method==='POST'){
    // Explicit frontend-only mock. Do not use as a generator implementation.
    let raw='';for await(const chunk of req)raw+=chunk;const input=JSON.parse(raw);
    const scenario=structuredClone(preset);scenario.seed=input.seed;scenario.name=input.name;
    scenario.zones.forEach((z,i)=>z.initial_vehicles=i===0?input.fleet:0);
    const n=scenario.zones.length;
    scenario.phases=Array.from({length:24},(_,h)=>({name:String(h),duration_seconds:3600,requests:Math.floor(input.requests/24)+(h<input.requests%24?1:0),traffic_bps:10000,flows:Array.from({length:n*n},(_,k)=>({from:Math.floor(k/n),to:k%n,weight:k+1}))}));
    return response(res,200,{scenario,generation:{reference:{generator_version:dummyConfig.version,catalog_sha256:dummyConfig.catalog_sha256,input},scenario_sha256:'b'.repeat(64),dataset_id:'mock-only',data_mode:'synthetic',route_method:'assumed_integer_planar_detour_v1',license:'fixture only',assumptions:['fixture only']}});
  }
  if(req.url.startsWith('/v1/lab/presets/'))return response(res,200,fixture(req.url.split('/').at(-1)+'.json'));
  if(req.url==='/v1/lab/runs'&&req.method==='GET')return response(res,200,[...runs.values()].map(({scenario,report,...r})=>r));
  if(req.url==='/v1/lab/runs'&&req.method==='POST'){
    let data='';for await(const chunk of req)data+=chunk;const {run_id,scenario}=JSON.parse(data);attempts.push(run_id);
    if(!runs.has(run_id)){
      const r={run_id,scenario_name:scenario.name,scenario_sha256:report.scenario_sha256,seed:scenario.seed,fleet_size:scenario.zones.reduce((a,z)=>a+z.initial_vehicles,0),total_requests:scenario.phases.reduce((a,p)=>a+p.requests,0),processed_requests:0,status:'queued',created_at_ms:Date.now(),cancellation_requested:false,submitted_build:'browser-fixture',execution_build:null,scenario,report:null};
      runs.set(run_id,r);
      // First job completes using the historical fixture only; second stays pending for cancellation.
      if(runs.size===1)setTimeout(()=>{if(r.status!=='cancelled'){r.status='completed';r.processed_requests=r.total_requests;r.report=report;r.execution_build='browser-fixture';}},1800);
    }
    if(ambiguous){ambiguous=false;return response(res,503,{code:'test_ambiguous',message:'Fixture: response interrupted'});}
    return response(res,202,runs.get(run_id));
  }
  const match=req.url.match(/^\/v1\/lab\/runs\/([^/]+)(\/cancel)?$/);
  if(match){const r=runs.get(match[1]);if(!r)return response(res,404,{code:'not_found',message:'Not found'});
    if(match[2]){r.status='cancelled';r.cancellation_requested=true;return response(res,200,r);}
    if(req.method==='DELETE'){runs.delete(match[1]);res.writeHead(204);return res.end();}
    return response(res,200,r);
  }
  return response(res,404,{code:'not_found',message:'Not found'});
});
(async()=>{
  await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
  const browser=await chromium.launch({headless:true,executablePath:process.env.CHROMIUM_PATH||undefined,args:['--no-sandbox']});
  try{
    const page=await browser.newPage({viewport:{width:1440,height:900},acceptDownloads:true});
    const errors=[];page.on('pageerror',e=>errors.push(e.message));
    await page.goto('http://127.0.0.1:'+server.address().port);
    await page.locator('#token').fill(token);await page.locator('#connect').click();
    await page.locator('#overview-view').waitFor({state:'visible'});
    await page.waitForFunction(()=>document.querySelector('#cc-message').textContent==='No experiments yet.');
    await page.locator('#cc-new').click();
    await page.locator('#launch').waitFor({state:'visible'});
    await page.waitForFunction(()=>!document.querySelector('#launch').disabled);
    assert.equal(await page.locator('#requests').inputValue(),'19000');
    // A failed preset switch must never bless stale data after an invalid input.
    await page.route('**/presets/jeddah-makkah',route=>route.fulfill({status:503,json:{message:'Preset unavailable'}}));
    await page.fill('#requests','');
    await page.selectOption('#preset','jeddah-makkah');
    await page.waitForFunction(()=>document.getElementById('preset').value==='riyadh-airport');
    assert.ok(await page.locator('#launch').isDisabled());
    assert.ok(await page.locator('#save-setup').isDisabled());
    await page.click('#dismiss');await page.click('#reset');
    await page.click('#pane-scenario details summary');
    const raw=await page.inputValue('#scenario-json');
    await page.fill('#scenario-json',raw.replace('{','{"seed": 23,'));
    await page.click('#apply-json');
    assert.ok(await page.locator('#launch').isDisabled());
    await page.click('#dismiss');await page.click('#restore-json');
    await page.fill('#scenario-json',JSON.stringify({...JSON.parse(raw),name:'Studio regression'}));
    await page.click('#apply-json');await page.click('#dismiss');
    assert.equal(await page.inputValue('#preset'),'custom');
    await page.selectOption('#preset','jeddah-makkah');
    await page.waitForFunction(()=>document.getElementById('preset').value==='custom');
    assert.equal(await page.inputValue('#scenario-name'),'Studio regression');
    await page.click('#dismiss');await page.click('#reset');
    await page.click('#pane-scenario details summary');
    await page.locator('#source-day').click();
    assert.ok(await page.locator('#launch').isDisabled());
    assert.ok(await page.locator('#chart-content').isHidden());
    await page.locator('#generator-panel').waitFor({state:'visible'});
    assert.notEqual(await page.inputValue('#scenario-name'),preset.name);
    await page.locator('#source-preset').click();
    assert.equal(await page.inputValue('#scenario-name'),preset.name);
    await page.locator('#source-day').click();
    await page.locator('#gen-region').selectOption('madinah');
    await page.locator('#gen-profile').selectOption('pilgrimage_stress');
    await page.locator('#generate').click();
    await page.locator('#demand-panel').waitFor({state:'visible'});
    assert.equal(await page.locator('#hour-grid .hour-cell').count(),24);
    assert.equal(await page.locator('#od-body tr').count(),preset.zones.length);
    await page.locator('#demand-panel summary').click();
    await page.locator('#od-hour').selectOption('17');
    await page.locator('#requests').fill('123');
    assert.ok(await page.locator('#launch').isDisabled());
    await page.locator('#generate').click();
    await page.waitForFunction(()=>document.querySelector('#preview-requests').textContent==='123');
    await page.locator('#reset').click();
    assert.equal(await page.locator('#preview-requests').innerText(),'19,000');
    assert.ok(await page.locator('#demand-panel').isHidden());

    await page.locator('#requests').fill('1000');
    assert.equal(await page.locator('#preview-requests').innerText(),'1,000');
    await page.locator('#reset').click();
    assert.equal(await page.locator('#preview-requests').innerText(),'19,000');
    await page.locator('#launch').click();
    await page.locator('#confirm-run').click();
    await page.waitForFunction(()=>document.querySelector('#launch').textContent==='Retry same submission');
    await page.locator('#launch').click();
    await page.waitForFunction(()=>document.querySelector('#current-state').textContent==='Completed',{timeout:12000});
    assert.equal(attempts.length,2);assert.equal(attempts[0],attempts[1]);
    await page.locator('[data-view=overview]').click();
    await page.locator('#cc-ready').waitFor({state:'visible'});
    assert.equal(await page.locator('.cc-tile').count(),4);
    await page.locator('.cc-tile.trips').click();
    assert.ok(await page.locator('#metric-dialog').isVisible());
    await page.keyboard.press('Escape');
    assert.ok(await page.locator('#metric-dialog').isHidden());
    await page.locator('#show-list').click();
    assert.equal(await page.locator('#cc-zones .zone-row').count(),4);
    await page.locator('#show-map').click();
    await page.locator('#cc-proof').click();
    await page.locator('#report-body').waitFor({state:'visible'});
    assert.equal(await page.locator('#comparison tr').count(),8);
    const [download]=await Promise.all([page.waitForEvent('download'),page.locator('#export').click()]);
    assert.match(download.suggestedFilename(),/^spector-lab-.*\.json$/);
    if(process.env.LAB_SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.LAB_SCREENSHOT_DIR,'lab-evidence-fixture.png'),fullPage:true});
    await page.locator('[data-view=studio]').click();
    if(process.env.LAB_SCREENSHOT_DIR)await page.screenshot({path:path.join(process.env.LAB_SCREENSHOT_DIR,'lab-studio-fixture.png'),fullPage:true});
    await page.locator('#launch').click();
    await page.locator('#confirm-run').click();
    await page.waitForFunction(()=>document.querySelector('#current-state').textContent==='Queued');
    page.once('dialog',d=>d.accept());await page.locator('#cancel').click();
    await page.waitForFunction(()=>document.querySelector('#current-state').textContent==='Cancelled');
    await page.locator('[data-view=history]').click();
    assert.equal(await page.locator('#runs tr').count(),2);
    await page.locator('#language').selectOption('ar');assert.equal(await page.locator('html').getAttribute('dir'),'rtl');
    await page.setViewportSize({width:390,height:844});
    await page.locator('[data-view=studio]').click();
    assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth <= innerWidth+1));
    await page.locator('#lock').click();await page.locator('#gate').waitFor({state:'visible'});assert.equal(await page.locator('#token').inputValue(),'');
    assert.equal(await page.locator('#cc-metrics > *').count(),0);
    assert.equal(await page.locator('#workspace tbody tr').count(),0);
    assert.equal(await page.locator('#cc-run option').count(),0);
    assert.deepEqual(errors,[]);console.log('PASS Chromium fixture: configure, idempotent retry, evidence/export, cancellation, history, Arabic RTL, mobile, lock; no page errors');
  }finally{await browser.close();server.close();}
})().catch(e=>{console.error(e);server.close();process.exitCode=1;});
