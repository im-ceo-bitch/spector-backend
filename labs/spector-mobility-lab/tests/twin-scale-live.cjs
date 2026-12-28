// Explicit opt-in, disposable loopback service only. One synthetic job, not a concurrent client test.
const assert=require('node:assert/strict');
const {join}=require('node:path');
const {writeFileSync}=require('node:fs');
const {chromium}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const env=process.env,origin=env.LAB_QA_ORIGIN;
assert.match(origin??'',/^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.SPECTOR_LAB_MODE,'sandbox');
assert.equal(env.LAB_QA_DISPOSABLE,'yes');
assert.equal(new URL(env.SPECTOR_LAB_DATABASE_URL).pathname,'/spector_lab_test');
assert.match(env.SPECTOR_LAB_TOKEN??'',/^[a-f0-9]{64}$/);

(async()=>{
  const browser=await chromium.launch({executablePath:env.CHROMIUM_PATH||undefined});
  const page=await browser.newPage({viewport:{width:1440,height:1000}});
  const issues=[];
  const click=id=>page.locator('#'+id).click();
  page.on('pageerror',e=>issues.push(e.message));
  page.on('console',msg=>{if(msg.type()==='error')issues.push(msg.text());});
  page.on('request',r=>{if(!r.url().startsWith(origin+'/'))issues.push('unexpected connection');});
  try{
    await page.goto(origin);
    await page.fill('#token',env.SPECTOR_LAB_TOKEN);
    await click('connect');
    await page.click('[data-view=studio]');
    await page.selectOption('#preset','million-requests');
    await page.waitForFunction(()=>document.querySelector('#requests').value==='1000000');
    await click('tab-settings');
    await page.selectOption('#simulation-mode','twin');
    await click('launch');
    assert.match(await page.innerText('#review-facts'),/1,000,000/);
    const [response]=await Promise.all([page.waitForResponse(r=>r.url()===origin+'/v1/lab/runs'&&r.request().method()==='POST'),click('confirm-run')]);
    assert.equal(response.status(),202);
    const {run_id:id}=await response.json();
    await page.waitForFunction(run=>document.querySelector('#current-id').textContent===run&&
      ['completed','failed','cancelled'].includes(document.querySelector('#current-state').dataset.status),id,{timeout:940000});
    assert.equal(await page.getAttribute('#current-state','data-status'),'completed');
    const receipt=await page.request.get(origin+'/v1/lab/runs/'+id,{headers:{Authorization:'Bearer '+env.SPECTOR_LAB_TOKEN},maxRedirects:0});
    assert.equal(receipt.status(),200);
    const d=await receipt.json();
    assert.equal(d.status,'completed');
    assert.equal(d.processed_requests,1000000);
    assert.equal(d.report.synthetic,true);
    assert.equal(d.report.total_requests,1000000);
    assert.equal(d.report.fleet_size,42500);
    await page.click('[data-view=twin]');
    await page.locator('#dt-ready').waitFor({state:'visible'});
    assert.equal(await page.inputValue('#dt-run'),id);
    await page.focus('#dt-slider');await page.keyboard.press('End');
    for(const key of ['spector','baseline']){
      await click('dt-'+key);
      const p=d.report[key],last=p.replay.frames.at(-1);
      assert.ok(p.replay.frames.length<=265&&p.replay.legs.length<=512);
      assert.equal(last[0],d.report.horizon_seconds);
      assert.equal(last[6],1000000);
      assert.equal(last[7],p.app.completed+p.street.completed);
      const values=await page.locator('#dt-states dd,#dt-counts strong').allTextContents();
      assert.deepEqual(values,last.slice(1,10).map(n=>new Intl.NumberFormat('en-US').format(n)));
      console.log(key,p.replay.frames.length,'frames',p.replay.legs.length,'legs',p.event_count,'transitions',last[7],'completed');
    }
    assert.deepEqual(issues,[]);
    if(env.LAB_SCREENSHOT_DIR)writeFileSync(join(env.LAB_SCREENSHOT_DIR,'million.json'),JSON.stringify(d));
    console.log('PASS one million synthetic requests, 42,500 vehicles, both policies, PostgreSQL and replay');
  }finally{await browser.close();}
})().catch(e=>{console.error(e);process.exitCode=1;});
