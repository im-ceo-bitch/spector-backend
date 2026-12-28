// Opt-in, same disposable, loopback-only setup as studio-live.cjs.
// Verify all supported generator pairs through the actual UI without queueing any jobs.
const {chromium} = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const env = process.env;
assert.match(env.LAB_QA_ORIGIN ?? '', /^http:\/\/127\.0\.0\.1:\d+$/);
assert.equal(env.SPECTOR_LAB_MODE, 'sandbox');
assert.equal(env.LAB_QA_DISPOSABLE, 'yes');
assert.equal(new URL(env.SPECTOR_LAB_DATABASE_URL).pathname, '/spector_lab_test');
assert.match(env.SPECTOR_LAB_TOKEN ?? '', /^[a-f0-9]{64}$/);

(async()=>{
  const browser = await chromium.launch({executablePath:env.CHROMIUM_PATH || undefined});
  const errors = [];
  const page = await browser.newPage({viewport:{width:1440,height:1000}});
  const control = id=>page.locator('#'+id);
  const click = id=>control(id).click();
  page.on('pageerror',e=>errors.push(e.message));
  page.on('request',r=>{
    if(!r.url().startsWith(env.LAB_QA_ORIGIN+'/'))errors.push('Foreign connection');
    if(r.method()==='POST'&&!r.url().endsWith('/scenarios/generate'))errors.push('Unexpected submission');
  });
  try {
    await page.goto(env.LAB_QA_ORIGIN);
    await control('token').fill(env.SPECTOR_LAB_TOKEN);
    await click('connect');
    await page.click('[data-view=studio]');
    await click('source-day');
    if(env.AXE_PATH)await page.evaluate(readFileSync(env.AXE_PATH,'utf8'));
    const generate = async()=>{
      assert.ok(await control('launch').isDisabled());
      const [response]=await Promise.all([
        page.waitForResponse(r=>r.url()===env.LAB_QA_ORIGIN+'/v1/lab/scenarios/generate'),click('generate')
      ]);
      assert.equal(response.status(),200);
      const {scenario}=await response.json();
      await page.waitForFunction(()=>!document.getElementById('launch').disabled);
      assert.equal(await control('scenario-name').inputValue(),scenario.name);
      assert.deepEqual(JSON.parse(await control('scenario-json').inputValue()),scenario);
      assert.equal(await page.locator('#hour-grid .hour-cell').count(),24);
    };
    let pairs=0;
    for(const region of ['riyadh','jeddah_makkah','madinah','eastern']){
      await control('gen-region').selectOption(region);
      const profiles=await page.locator('#gen-profile option').evaluateAll(rows=>rows.map(x=>x.value));
      const expected=['weekday','weekend','airport_peak','ramadan_night'];
      if(region==='jeddah_makkah'||region==='madinah')expected.push('pilgrimage_stress');
      assert.deepEqual(profiles.sort(),expected.sort());
      for(const profile of profiles){
        await control('gen-profile').selectOption(profile);
        await generate();pairs++;
      }
    }
    assert.equal(pairs,18);
    await control('gen-region').selectOption('riyadh');
    await control('gen-profile').selectOption('ramadan_night');
    await control('requests').fill('1200');
    await generate();
    await page.locator('#hour-grid button').nth(8).focus();
    await page.keyboard.press('ArrowRight');
    assert.equal(await control('od-hour').inputValue(),'9');
    await click('tab-settings');
    await control('simulation-mode').selectOption('twin');
    await control('bench-enabled').check();
    let axeScans=0;
    for(const [lang,width,dark] of [['en',1440,false],['ar',390,true],['ar',320,true],['en',390,true],
      ['en',768,false],['ar',1024,false],['ar',1440,true]]){
      const html=page.locator('html');
      if(await html.getAttribute('lang')!==lang)await click('language');
      if((await html.getAttribute('data-theme')==='dark')!==dark)await click('theme');
      await page.setViewportSize({width,height:900});
      await page.evaluate(()=>document.fonts.ready);
      for(const state of ['scenario','allocation','settings','review']){
        await click(state==='review'?'launch':'tab-'+state);
        await page.evaluate(()=>Promise.all(document.getAnimations().filter(a=>a.effect.getTiming().iterations===1).map(a=>a.finished.catch(()=>{}))));
        assert.ok(await page.evaluate(()=>{
          const d=document.getElementById('studio-review');
          return document.documentElement.scrollWidth<=innerWidth+1 && d.scrollWidth<=d.clientWidth+1;
        }),[width,lang,state].join(' '));
        if(env.AXE_PATH && [390,1440].includes(width)){
          const violations=await page.evaluate(async()=>{
            const results=await axe.run(document,{runOnly:{type:'tag',values:['wcag2a','wcag2aa','wcag21a','wcag21aa']}});
            return results.violations.map(v=>[v.id,v.nodes.map(n=>n.target.join('>'))]);
          });
          assert.deepEqual(violations,[],[width,lang,state].join(' '));
          axeScans++;
        }
        if(state==='review')await click('back-review');
      }
    }
    assert.deepEqual(errors,[]);
    console.log('PASS',pairs,'region/profile pairs, 28 layout checks,',axeScans,'optional axe scans, no submissions');
  } finally { await browser.close(); }
})().catch(e=>{console.error(e);process.exitCode=1;});
