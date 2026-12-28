'use strict';
// Read-only UI localization regression on a populated disposable Lab.
const assert=require('node:assert/strict');
const path=require('node:path');
const {chromium,webkit}=require(process.env.PLAYWRIGHT_MODULE||'playwright');
const env=process.env,origin=env.LAB_QA_ORIGIN,token=env.SPECTOR_LAB_TOKEN;
const engine=env.LAB_WEBKIT==='1'?webkit:chromium;
let stage='preflight';
async function main(){
  assert.equal(env.SPECTOR_LAB_MODE,'sandbox');assert.equal(env.LAB_QA_DISPOSABLE,'yes');
  assert.ok(/^http:\/\/127\.0\.0\.1:[1-9][0-9]{0,4}$/.test(origin??''));
  assert.equal(new URL(origin).host,env.SPECTOR_LAB_BIND);
  assert.ok(/^[a-f0-9]{64}$/i.test(token??''));
  const db=new URL(env.SPECTOR_LAB_DATABASE_URL);
  assert.ok(['postgres:','postgresql:'].includes(db.protocol)&&db.hostname==='127.0.0.1'&&db.pathname==='/spector_lab_test');
  const get=async p=>{
    const r=await fetch(origin+'/v1/lab'+p,{headers:{Authorization:'Bearer '+token},redirect:'error'});
    assert.equal(r.status,200);return r.json();
  };
  const before=await get('/runs');
  const paired=before.find(r=>r.benchmark&&r.status==='completed'),single=before.find(r=>r.twin&&!r.benchmark&&r.status==='completed');
  assert.ok(paired&&single,'Expected replayed fixtures');
  const browser=await engine.launch({headless:true,executablePath:(engine===webkit?env.WEBKIT_PATH:env.CHROMIUM_PATH)||undefined});
  try{
    const page=await browser.newPage({viewport:{width:1440,height:960},locale:'en-US',serviceWorkers:'block'});
    const errors=[];
    page.on('pageerror',e=>errors.push(String(e)));
    page.on('console',m=>{if(m.type()==='error')errors.push(m.text().replaceAll(token,'[redacted]'))});
    await page.route('**/*',route=>{
      const req=route.request(),u=new URL(req.url());
      if(u.origin!==origin||req.method()!=='GET'){errors.push('unexpected request');return route.abort();}
      return route.continue();
    });
    const el=id=>page.locator('#'+id);
    const language=lang=>el('language').selectOption(lang);
    const lang=()=>page.locator('html').getAttribute('lang');
    const nav=async name=>{await page.locator('[data-view="'+name+'"]').click();};
    const selectReport=async id=>{if(await el('ev-run').inputValue()!==id)await el('ev-run').selectOption(id);await page.waitForFunction(id=>!document.getElementById('ev-brief').hidden&&document.getElementById('ev-source').textContent.includes(id),id);};
    const match=async(selector,re)=>assert.match(await page.locator(selector).first().innerText(),re,selector);
    const settle=()=>page.evaluate(async()=>{await document.fonts.ready;await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));});
    const layout=async label=>{
      await settle();assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),label+' horizontal overflow');
      const selector=await el('language').boundingBox();
      assert.ok(selector&&selector.x>=0&&selector.x+selector.width<=await page.evaluate(()=>innerWidth)+1,label+' selector overflow');
    };
    stage='locked screen and locale persistence';
    await page.goto(origin);assert.equal(await lang(),'en');
    await language('ru');assert.equal(await lang(),'ru');assert.equal(await page.locator('html').getAttribute('dir'),'ltr');
    await match('#gate [data-i=gateIntro]',/Сравнивай стратегии/);
    await el('token').fill('invalid');await el('connect').click();
    // Native or application input validation must not reveal a secret.
    assert.ok(!(await page.evaluate(()=>JSON.stringify(localStorage))).includes(token));
    await page.reload();assert.equal(await lang(),'ru');
    await el('token').fill(token);await el('connect').click();await el('workspace').waitFor({state:'visible'});
    await page.waitForFunction(()=>document.querySelector('#connection').dataset.key==='connected');
    await el('cc-ready').waitFor({state:'visible'});
    stage='all seven screens';
    const screens=[
      ['overview','cc','Центр управления'],['studio','studio','Студия сценариев'],
      ['twin','dtTitle','Цифровой двойник'],['experiment','xpTitle','Лаборатория экспериментов'],
      ['performance','pfTitle','Центр производительности'],['history','history','Реестр запусков'],
      ['report','evTitle','Центр доказательной базы']
    ];
    for(const width of [1440,768,390,320]){
      await page.setViewportSize({width,height:900});
      for(const [view,key,heading] of screens){
        stage=view+' '+width;await nav(view);
        const n=page.locator('[data-view="'+view+'"] [data-i="'+key+'"]').first();
        assert.equal(await n.textContent(),heading);
        if(view==='twin'){if(await el('dt-run').inputValue()!==single.run_id)await el('dt-run').selectOption(single.run_id);await el('dt-ready').waitFor({state:'visible'});}
        if(view==='experiment'){if(await el('xp-run').inputValue()!==paired.run_id)await el('xp-run').selectOption(paired.run_id);await el('xp-ready').waitFor({state:'visible'});}
        if(view==='report'){await selectReport(paired.run_id);}
        await layout(stage);
        // Playwright's WebKit screenshot helper injects a stylesheet even with caret:initial.
        // Keep CSP strict and do not inject test-only styles into the WebKit run.
        if(engine===chromium&&width===390&&env.LAB_SCREENSHOT_DIR)await page.screenshot({path:path.join(env.LAB_SCREENSHOT_DIR,'ru-'+engine.name()+'-'+view+'.png'),fullPage:true});
      }
    }
    stage='print and exact evidence identity';
    await page.setViewportSize({width:1440,height:900});
    await nav('report');await selectReport(paired.run_id);
    await page.evaluate(()=>window.dispatchEvent(new Event('beforeprint')));
    const sheet=page.locator('#ev-paper .ev-sheet');
    assert.equal(await sheet.count(),1);
    assert.match(await sheet.textContent(),/Отчёт для оператора/);
    assert.match(await sheet.textContent(),/Синтетическое исследование/);
    assert.ok((await sheet.textContent()).includes(paired.scenario_sha256));
    assert.ok(await page.evaluate(()=>document.fonts.check('400 14px Inter','Русский')&&document.fonts.check('700 14px Inter','Русский')));
    if(engine===chromium&&env.LAB_SCREENSHOT_DIR){
      await sheet.locator('img.sl-light').evaluateAll(imgs=>Promise.all(imgs.map(img=>img.decode())));
      await page.pdf({path:path.join(env.LAB_SCREENSHOT_DIR,'ru-brief.pdf'),preferCSSPageSize:true,printBackground:true});
    }
    await page.evaluate(()=>window.dispatchEvent(new Event('afterprint')));
    stage='switch languages and themes without resetting selection';
    await el('theme').click();assert.equal(await page.locator('html').getAttribute('data-theme'),'dark');
    await language('ar');assert.equal(await page.locator('html').getAttribute('dir'),'rtl');
    assert.equal(await el('ev-run').inputValue(),paired.run_id);
    await language('en');assert.equal(await lang(),'en');assert.equal(await page.locator('html').getAttribute('dir'),'ltr');
    await language('ru');assert.equal(await el('ev-run').inputValue(),paired.run_id);
    await el('lock').click();await el('gate').waitFor({state:'visible'});
    assert.equal(await el('token').inputValue(),'');
    await page.reload();assert.equal(await lang(),'ru');assert.equal(await el('token').inputValue(),'');
    assert.equal(await page.evaluate(()=>localStorage.getItem('spector-lab-language')),'ru');
    assert.ok(!(await page.evaluate(()=>JSON.stringify(localStorage))).includes(token));
    assert.deepEqual(await get('/runs'),before);assert.deepEqual(errors,[]);
    console.log('PASS Russian locale',engine.name(),'7 screens × 4 widths, live data, print, language persistence, theme, unchanged registry');
  }finally{await browser.close();}
}
main().catch(e=>{console.error('FAIL Russian locale',engine.name(),stage,e.message);process.exitCode=1;});
