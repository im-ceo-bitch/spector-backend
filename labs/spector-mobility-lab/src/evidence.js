import {numberLocale} from './locales.js';
// UI-06. Recorded data and a detached local archive never share the active run,
// server controls or a display cache. Switching modes cannot enqueue a job.
import {sameRun} from './overview.js';
import {runTiming} from './performance-data.js';
import {describeEvidence,intervalLabel,money,tradeoff} from './evidence-data.js';
import {MAX_BYTES,MAX_RUNS,sealEvidence,openEvidence} from './evidence-bundle.js';

export const evidenceEN={
  evTitle:'Evidence Center',evSubtitle:'Synthetic study · Dispatch comparison',evSelect:'Select an experiment',
  evFiles:'Evidence pack',evPresent:'Present',evExit:'Exit presentation',evClose:'Close',evPrint:'Print brief',
  evImport:'Open pack',evSave:'Save pack',evBack:'Return to registry',evArchive:'Local file · Read only',
  evTechnical:'Technical report',evRead:'What to check',evBreakdown:'Service and economics',evChoose:'Select a row to inspect its effect',
  evRobust:'Across test conditions',evMethod:'Methods and sources',evCoverage:'Measurement coverage',
  evPilot:'Before an operator pilot',evSeed:'Seed',evOneSeed:'seed',evSeeds:'seeds',evHours:'h',evNoPairs:'Single simulation · No confidence interval',
  evNoRuns:'Complete a simulation or open an evidence pack to review its results.',
  evSingle:'Single run',evSeedChart:'Difference by seed',evOneChart:'Policy comparison',
  evMean:'Mean difference',evCI:'95% interval',evNoCI:'Interval unavailable',evTime:'Run time',evPerRun:'Per simulated period',
  evScope:'The comparison uses synthetic demand and a greedy nearest-ETA reference. It cannot establish operator savings or real-world capacity.',
  evNoForecast:'Fleet and platform contribution after modeled costs. Actual profit and driver earnings remain unmeasured.',
  evService:'Pickup time and the chance of getting a vehicle must be read together.',
  evTrade:'Fewer cancellations coincided with more requests without an eligible vehicle. Check completed rides before attributing a service gain.',
  evDistance:'Completed rides and empty distance both rose. Test whether the extra trips cover the additional mileage.',
  evTied:'The displayed averages are tied. This scenario gives no reason to prefer either policy on these measures.',
  evPromising:'The modeled contribution interval is above zero. Recheck costs and service levels with operator data.',
  evNegative:'The modeled contribution interval is below zero. Examine which costs or missed trips drove the loss.',
  evVerify:'Use operator costs and a held-out demand period to check the result before estimating a return.',
  evNoMoney:'Costs are unavailable for this run. Service differences alone cannot establish a financial gain.',
  evAvoid:'Conditions reuse seeds. Keep their estimates separate. Intervals describe variation inside this model only.',
  evField:'Field validation',evMissing:'ETA error, driver earnings, incentives and price stability need additional data.',
  evServiceGroup:'Service and dispatch',evMeasured:'Modeled',evUnmeasured:'Unavailable',evFinancial:'Operating contribution',
  evPilot1:'Replay de-identified requests, GPS traces and actual pickup times against the operator’s current policy.',
  evPilot2:'Confirm fleet costs and street-hail share. Separate airport, event and ordinary days.',
  evPilot3:'Agree on service and margin thresholds. Compare in shadow mode before changing dispatch.',
  evLocal:'The file includes raw scenarios and results. Keep it private. Checksums detect changes but cannot verify authorship. Opening a pack is local and starts no jobs.',
  evSelectHelp:'Choose up to 12 completed experiments. Each includes all conditions and seeds, including adverse outcomes.',
  evArchiveHelp:'Select records to save a new pack, or open another local file. The registry stays unchanged.',
  evOpening:'Checking evidence…',evFileError:'Could not verify every record. Check the file format, integrity and source build. The current selection is unchanged.',
  evLoadError:'Export stopped. A run is missing, inconsistent or unversioned. Refresh and verify the source.',
  evChecklist:'Selected',evMissingData:'Unavailable',evDetails:'Details',evGuard:'Verify with operator data',
  evReport:'Operator brief',evBundleHash:'File payload SHA-256',evAssumptions:'Scenario assumptions',
  evSingleNote:'One workload per policy. No inference across seeds is possible.',
  evSamples:'Comparable pairs',evExcluded:'Unpaired values are excluded.',evWaiting:'Waiting for a completed report.',
  evActive:'Selected outcome',evPackPrint:'Print all',evNoExport:'Source unavailable. Reconnect before saving new evidence.',
};
export const evidenceAR={
  evTitle:'مركز الأدلة',evSubtitle:'دراسة محاكاة · مقارنة توزيع الرحلات',evSelect:'اختر تجربة',
  evFiles:'حزمة الأدلة',evPresent:'عرض تقديمي',evExit:'إنهاء العرض',evClose:'إغلاق',evPrint:'طباعة الملخص',
  evImport:'فتح حزمة',evSave:'حفظ الحزمة',evBack:'العودة إلى السجل',evArchive:'ملف محلي · للقراءة فقط',
  evTechnical:'التقرير التقني',evRead:'نقطة تستحق الفحص',evBreakdown:'الخدمة والاقتصاديات',evChoose:'اختر صفاً لدراسة الأثر',
  evRobust:'نتائج ظروف الاختبار',evMethod:'المنهجية والمصادر',evCoverage:'نطاق القياس',evPilot:'قبل التجربة مع المشغّل',
  evSeed:'البذرة',evOneSeed:'بذرة',evSeeds:'بذور',evHours:'ساعة',evNoPairs:'محاكاة واحدة · لا يوجد فاصل ثقة',evNoRuns:'أكمل محاكاة أو افتح حزمة أدلة لمراجعة النتائج.',
  evSingle:'تجربة واحدة',evSeedChart:'الفرق لكل بذرة',evOneChart:'مقارنة السياستين',
  evMean:'متوسط الفرق',evCI:'فاصل الثقة ٩٥٪',evNoCI:'فاصل الثقة غير متاح',evTime:'مدة التنفيذ',evPerRun:'لكل فترة محاكاة',
  evScope:'تستند المقارنة إلى طلب افتراضي وسياسة مرجعية تختار أقرب سيارة زمنياً. لا تثبت وفورات المشغّل أو قدرة النظام في التشغيل الفعلي.',
  evNoForecast:'هامش مساهمة الأسطول والمنصة بعد التكاليف المفترضة. لم يُقَس الربح الفعلي أو دخل السائق.',
  evService:'اقرأ زمن الوصول مع فرصة الحصول على مركبة.',
  evTrade:'انخفضت الإلغاءات مع زيادة الطلبات التي لم تتوافر لها مركبة مؤهلة. تحقّق من الرحلات المكتملة قبل استنتاج تحسّن الخدمة.',
  evDistance:'ارتفعت الرحلات المكتملة والمسافة الفارغة معاً. تحقّق من أن الرحلات الإضافية تغطي تكاليف المسافة الزائدة.',
  evTied:'المتوسطات المعروضة متساوية. لا ترجّح هذه النتائج سياسة على الأخرى.',
  evPromising:'فاصل الثقة لهامش المساهمة المقدّر أعلى من الصفر. تحقّق من تكاليف المشغّل ومستويات الخدمة.',
  evNegative:'فاصل الثقة لهامش المساهمة المقدّر أدنى من الصفر. افحص التكاليف والرحلات المفقودة.',
  evVerify:'تحقّق من النتائج بتكاليف المشغّل وفترة طلب مستقلة قبل تقدير العائد.',
  evNoMoney:'لا تتوفر تكاليف لهذه التجربة. اختلاف مستوى الخدمة وحده لا يثبت مكسباً مالياً.',
  evAvoid:'تتكرر البذور عبر الظروف. افصل التقديرات عند المقارنة. تعبّر الفواصل عن التباين داخل النموذج فقط.',
  evField:'التحقق الميداني',evMissing:'يتطلب خطأ توقّع الوصول ودخل السائق والحوافز واستقرار الأسعار بيانات إضافية.',
  evServiceGroup:'الخدمة والتوزيع',evMeasured:'محاكاة',evUnmeasured:'غير متاح',evFinancial:'هامش المساهمة التشغيلي',
  evPilot1:'أعِد تشغيل الطلبات ومسارات الموقع وأوقات الوصول الفعلية بعد إخفاء الهويات وقارن بسياسة المشغّل.',
  evPilot2:'تحقّق من تكاليف الأسطول وحصّة ركاب الشارع. افصل أيام الفعاليات والمطارات عن الأيام العادية.',
  evPilot3:'اتفق على حدود الخدمة والهامش المالي. قارن بالتوازي قبل تغيير التوزيع.',
  evLocal:'يحتوي الملف على السيناريوهات والنتائج الأصلية. حافظ على خصوصيته. تكشف البصمة التغييرات ولا تثبت هوية المؤلف. يُفتح الملف محلياً دون بدء تجارب.',
  evSelectHelp:'اختر حتى ١٢ تجربة مكتملة. تشمل كل تجربة جميع الظروف والبذور والنتائج غير المواتية.',
  evArchiveHelp:'اختر تجارب لحفظ حزمة جديدة أو افتح ملفاً محلياً آخر. يبقى السجل كما هو.',
  evOpening:'جارٍ التحقق من الأدلة…',evFileError:'تعذّر التحقق من كل التجارب. راجع تنسيق الملف وسلامة البيانات والإصدار. بقي الاختيار السابق.',
  evLoadError:'توقف التصدير. تأكد من توافر التجارب واتساقها وإصدارها ثم حدّث البيانات.',
  evChecklist:'المحدّد',evMissingData:'غير متاح',evDetails:'تفاصيل',evGuard:'تحقّق ببيانات المشغّل',
  evReport:'ملخص للمشغّل',evBundleHash:'بصمة محتوى الملف SHA-256',evAssumptions:'افتراضات السيناريو',
  evSingleNote:'مجموعة طلبات واحدة لكل سياسة. لا يمكن الاستدلال عبر البذور.',
  evSamples:'الأزواج القابلة للمقارنة',evExcluded:'تُستبعد القيم غير المقترنة.',evWaiting:'بانتظار تقرير مكتمل.',
  evActive:'المؤشر المحدّد',evPackPrint:'طباعة الكل',evNoExport:'المصدر غير متاح. أعِد الاتصال قبل حفظ أدلة جديدة.',
};

export function createEvidence({s,$,tr,el,text,fmt,request,select,failed=()=>null,offline=false,onSelection=()=>{}}){
  let archive=null,archiveId=null,digest=null,source=null,model=null,index=0,key=money;
  let signature='',ticket=0,reading=false,printingAll=false,choices=[],present=false;
  const n=k=>$('ev-'+k),write=(k,v)=>text('ev-'+k,v),button=(label,cls='')=>{
    const b=el('button',label,cls);b.type='button';return b;
  };
  const stale=()=>!archive&&$('connection')?.dataset.key==='degraded';
  const list=()=>archive??s.runs.filter(r=>r.status==='completed');
  const current=()=>archive?archiveId:s.selected;
  const armName=(d,a)=>a.arm==='base'?tr('xpBase'):tr(a.arm==='demand'?'xpDemand':'xpTraffic')+' +'+fmt((d.benchmark[a.arm+'_bps']-10000)/100)+'%';
  const context=(m,a)=>[fmt(m.vehicles)+' '+tr('xpFleet'),fmt(a.requests)+' '+tr('xpRequests'),fmt(m.hours)+' '+tr('evHours'),
    fmt(m.seeds)+' '+tr(m.seeds===1?'evOneSeed':'evSeeds'),tr(m.hybrid?'xpHybrid':'xpCoarse'),tr(m.spatial?'xpPinned':'xpAssumed')].join('  ·  ');
  const f=(value,m,sign=false)=>{
    if(!Number.isFinite(value))return '—';
    const cash=m.id===money;
    return new Intl.NumberFormat(numberLocale(s.lang),{signDisplay:sign?'exceptZero':'auto',
      minimumFractionDigits:cash?2:0,maximumFractionDigits:value!==0&&Math.abs(value)<.01?6:cash?2:3}).format(value);
  };
  const interval=m=>m?.lo==null||m.hi==null?'—':f(m.lo,m,true)+' … '+f(m.hi,m,true);
  const unit=(m,level=false)=>m.id.endsWith('_bps')&&level?'%':tr(m.unit);
  const tone=(value,m)=>value*m.better>0?'up':value*m.better<0?'down':'flat';
  const pickMetric=id=>{key=id;render();};
  function bars(m){
    const wrap=n('bars'),pointer=n('pointer');wrap.replaceChildren();pointer.replaceChildren();
    wrap.classList.toggle('ev-levels',!model.paired);
    write('graph-title',tr(model.paired?'evSeedChart':'evOneChart'));
    write('pairs',model.paired?fmt(m.n)+' / '+fmt(m.pairs.length)+' '+tr('xpPairs'):tr('evSingle'));
    if(!model.paired){
      const max=Math.max(Math.abs(m.baseline),Math.abs(m.spector),1);
      for(const [label,v] of [['xpBaseline',m.baseline],['xpSpector',m.spector]]){
        const container=el('div');container.append(el('span',tr(label)),el('bdi',f(v,m)+' '+unit(m,true)));
        const bar=el('i');
        bar.style.width=(Math.abs(v??0)/max*100)+'%';container.append(bar);wrap.append(container);
      }
      write('pointer',tr('evNoPairs'));return;
    }
    const max=Math.max(...m.pairs.map(p=>Math.abs(p.delta)))||1;
    const show=i=>{
      for(const [j,b] of [...wrap.children].entries())b.setAttribute('aria-pressed',String(i===j));
      const point=m.pairs[i];
      pointer.replaceChildren(el('span',tr('evSeed')+' '+fmt(point.seed)),el('bdi',f(point.delta,m,true)+' '+unit(m)));
    };
    for(const [i,p] of m.pairs.entries()){
      const b=button();b.dataset.tone=tone(p.delta,m);
      b.setAttribute('aria-label',tr('evSeed')+' '+fmt(p.seed)+' · '+f(p.delta,m,true)+' '+unit(m));
      const bar=el('i');
      const h=Math.abs(p.delta??0)/max*46;
      bar.style.height=h+'%';bar.style.top=(p.delta>0?50-h:50)+'%';
      if(p.delta===null)bar.className='ev-null';
      else if(p.delta===0)bar.className='ev-tie';
      // Long seeds remain in the accessible name and selected readout.
      b.append(bar,el('span',fmt(p.seed).length>3?'#'+fmt(i+1):fmt(p.seed)));
      b.addEventListener('pointerenter',()=>show(i));b.addEventListener('focus',()=>show(i));b.addEventListener('click',()=>show(i));
      b.addEventListener('keydown',e=>{
        if(!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;
        e.preventDefault();
        wrap.children[Math.max(0,Math.min(m.pairs.length-1,e.key==='Home'?0:e.key==='End'?m.pairs.length-1:i+(e.key==='ArrowLeft'?-1:1)))].focus();
      });
      wrap.append(b);
    }
    if(m.pairs.length)show(0);
  }
  function selectArm(i){
    index=i;
    if(!model.arms[i].metrics[key])key=model.defaultMetric;
    render();
  }
  function table(metrics,paired,interactive){
    const t=el('table',undefined,'ev-table'),head=el('tr'),body=el('tbody');
    for(const label of ['xpOutcome','xpBaseline','xpSpector','xpDelta',...(paired?['evCI','evSamples']:[])]){
      const h=el('th',tr(label));h.scope='col';head.append(h);
    }
    const thead=el('thead');thead.append(head);t.append(thead,body);
    for(const m of Object.values(metrics)){
      const row=el('tr'),h=el('th');h.scope='row';
      if(interactive){
        const action=button(tr(m.label));action.dataset.metric=m.id;action.setAttribute('aria-pressed',String(key===m.id));
        action.addEventListener('click',()=>{pickMetric(m.id);n('label').focus({preventScroll:true});n('brief').scrollIntoView({block:'start'});});
        h.append(action);
      }else h.textContent=tr(m.label);
      h.append(el('span',' · '+unit(m,true),'muted small'));row.append(h);
      const delta=el('td',f(m.delta,m,true)+(m.id.endsWith('_bps')?' '+unit(m):''));
      delta.dataset.tone=tone(m.delta,m);
      row.append(el('td',f(m.baseline,m)),el('td',f(m.spector,m)),delta);
      if(paired)row.append(el('td',interval(m)),el('td',fmt(m.n)));
      body.append(row);
    }
    return t;
  }
  function summary(){
    const a=model.arms[index],metrics=a.metrics,m=metrics[key];
    write('context',context(model,a));
    const condition=n('conditions');condition.hidden=model.arms.length<2;
    condition.setAttribute('aria-label',tr('xpArms'));
    condition.replaceChildren(...model.arms.map((v,i)=>{
      const b=button(armName(source,v));b.setAttribute('aria-pressed',String(index===i));
      b.addEventListener('click',()=>{selectArm(i);condition.children[i]?.focus({preventScroll:true});});return b;
    }));
    write('label',tr(m.label));n('label').tabIndex=-1;
    write('delta',f(m.delta,m,true));write('unit',unit(m));
    write('verdict',tr(intervalLabel(m,model.paired)));
    n('verdict').dataset.tone=m.lo>0||m.hi<0?tone(m.delta,m):'flat';
    n('ci').replaceChildren(el('span',tr(!model.paired?'evNoPairs':m.lo===null?'evNoCI':'evCI')));
    if(model.paired&&m.lo!==null)n('ci').append(el('bdi',interval(m)));
    write('explainer',[tr(model.paired?'evMean':'xpDelta'),tr('xpPolicy'),tr('evPerRun')].join(' · ')+'. '+tr(key===money?'evNoForecast':'evService'));
    bars(m);
    const tiles=n('tiles');tiles.replaceChildren();
    for(const q of [money,'completed','passenger_cancelled','no_supply','empty_meters','p95_pickup_seconds'].filter(k=>metrics[k]&&k!==key).slice(0,3)){
      const item=metrics[q],b=button(undefined,'panel');
      b.dataset.tile=q;
      const value=el('bdi',f(item.delta,item,true));value.dataset.tone=tone(item.delta,item);
      b.append(el('span',tr(item.label)),value,el('small',tr('xpSpector')+' '+f(item.spector,item)+' · '+tr('xpBaseline')+' '+f(item.baseline,item),'muted'));
      b.addEventListener('click',()=>{pickMetric(q);n('label').focus({preventScroll:true});});tiles.append(b);
    }
    write('tradeoff',tr(tradeoff(metrics)));
    n('comparison').replaceChildren(table(metrics,model.paired,true));
    write('definitions',[tr('xpPolicy'),tr(model.hybrid?'xpP95Hybrid':'xpP95Coarse'),tr('xpLevels'),tr('evExcluded')].join(' · '));
    n('variants').hidden=model.arms.length<2;
    n('cross').replaceChildren(...model.arms.map((arm,i)=>{
      const metric=arm.metrics[key],b=button(undefined,'ev-row');
      b.append(el('span',armName(source,arm)),el('bdi',f(metric?.delta,metric,true)+' '+unit(m)),el('bdi',interval(metric),'muted'));
      b.addEventListener('click',()=>{selectArm(i);condition.children[i]?.focus();});
      b.setAttribute('aria-pressed',String(index===i));return b;
    }));
    const coverage=n('coverage');coverage.replaceChildren();
    for(const [title,valid] of [['evServiceGroup',true],['evFinancial',!!metrics[money]],['evField',false]]){
      const row=el('div',undefined,'ev-row');row.append(el('span',tr(title)),el('span',tr(valid?'evMeasured':'evUnmeasured'),'badge'));coverage.append(row);
    }
    coverage.append(el('p',tr('evMissing'),'muted small'));
    n('next').replaceChildren(...[1,2,3].map(i=>el('li',tr('evPilot'+i))));
    write('method',[tr('evScope'),tr(model.paired?'xpMethod':'evSingleNote')].join(' '));
    const timing=runTiming(source);
    n('source').replaceChildren();
    for(const [label,val] of [['runId',source.run_id],['xpBuild',source.execution_build],
      ['evTime',timing.runMs===null?'—':fmt(timing.runMs)+' '+tr('pfMs')],['xpSource',source.scenario_sha256],
      ...(digest?[['evBundleHash',digest]]:[])]){
      n('source').append(el('dt',tr(label)),el('dd',val));
    }
    write('fingerprint',tr('evLocal'));
  }
  // A printable brief always leads with the base case. Include the other
  // conditions even if the presenter selected a more favourable result.
  function page(d,i,total){
    const x=describeEvidence(d),a=x.arms[0],metric=a.metrics[x.defaultMetric];
    const sheet=el('article',undefined,'ev-sheet');
    const head=el('header',undefined,'ev-row');
    head.append(document.querySelector('.topbar .brand').cloneNode(true),el('span',tr('evReport')+'  /  '+fmt(i+1)+' · '+fmt(total)));
    sheet.append(head,el('p',tr('evSubtitle'),'ev-print-kicker'),el('h1',d.scenario_name),el('p',context(x,a),'muted'));
    const headline=el('section',undefined,'ev-print-focus');
    headline.append(el('div',tr(metric.label)+' · '+tr('xpBase')),el('strong',f(metric.delta,metric,true)+' '+unit(metric)),
      el('p',x.paired?tr('evCI')+'   '+interval(metric)+'  ·  '+tr(intervalLabel(metric,true)):tr('evNoPairs')),
      el('p',tr(tradeoff(a.metrics))));
    sheet.append(headline,el('h2',tr('evBreakdown')+' · '+tr('xpBase')),table(a.metrics,x.paired,false),
      el('p',tr('xpPolicy')+' · '+tr(x.hybrid?'xpP95Hybrid':'xpP95Coarse')+' '+tr('xpLevels'),'muted'));
    if(x.arms.length>1){
      const grid=el('div',undefined,'ev-paper-grid');
      for(const condition of x.arms){
        const q=condition.metrics[x.defaultMetric],box=el('div');
        box.append(el('div',armName(d,condition)),el('strong',f(q.delta,q,true)+' '+unit(q)),el('div',interval(q)));
        grid.append(box);
      }
      sheet.append(el('h2',tr('evRobust')+' · '+tr(metric.label)+' · '+tr('evCI')),grid,el('p',tr('evAvoid'),'muted'));
    }
    sheet.append(el('h2',tr('evMethod')),
      el('p',[tr('evScope'),tr(metric.id===money?'evNoForecast':'evNoMoney'),tr('evMissing')].join(' ')),
      el('p',tr(x.paired?'xpMethod':'evSingleNote'),'muted'));
    const foot=el('footer');
    foot.append(el('div',tr('xpBuild')+' · '+d.execution_build+'    /    '+d.run_id),el('div',tr('xpSource')+' · '+d.scenario_sha256));
    if(digest)foot.append(el('div',tr('evBundleHash')+' · '+digest));
    sheet.append(foot);return sheet;
  }
  function preparePrint(){
    const paper=n('paper');
    if(s.view!=='report'||!model||!source||stale()){paper.replaceChildren();return;}
    const items=printingAll&&archive?archive:[source];
    const printKey=JSON.stringify([s.lang,digest,items.map(item=>item.run_id)]);
    // beforeprint may fire again after assets are ready; reuse the same sheets.
    if(paper.dataset.printKey===printKey&&paper.children.length===items.length)return;
    paper.replaceChildren(...items.map((item,i)=>page(item,i,items.length)));
    paper.dataset.printKey=printKey;
  }
  async function print(all){
    if(!source||stale())return;
    printingAll=all;preparePrint();
    const paper=n('paper'),first=paper.firstElementChild;
    await Promise.allSettled(Array.from(paper.querySelectorAll('.sl-light'),img=>img.decode()));
    if(first&&first===paper.firstElementChild&&s.view==='report'&&!stale())window.print();
  }
  window.addEventListener('beforeprint',preparePrint);
  window.addEventListener('afterprint',()=>{printingAll=false;n('paper').replaceChildren();});
  function presentation(value){
    present=value;document.body.classList.toggle('ev-presenting',value);
    n('present').setAttribute('aria-pressed',String(value));
    n('present').querySelector('span').textContent=tr(value?'evExit':'evPresent');
    n('technical').hidden=present||!!archive;
  }
  function change(id){
    if(!list().some(r=>r.run_id===id))return;
    if(archive){archiveId=id;render();}else select(id);
  }
  function render(){
    if(s.view!=='report')return;
    const rows=list(),id=current(),row=rows.find(r=>r.run_id===id);
    const d=archive?row:(sameRun(row,s.detail)?s.detail:null);
    const next=()=>JSON.stringify([s.lang,!!archive,digest,id,stale(),failed(),index,key,rows.map(r=>r.run_id)]);
    presentation(present);
    if(source===d&&next()===signature)return;
    if(d!==source){
      source=d;model=d?describeEvidence(d):null;index=0;key=model?.defaultMetric??money;
      n('paper').replaceChildren();printingAll=false;
    }
    signature=next();
    n('banner').hidden=!archive||offline;
    write('mode',tr('evArchive')+' · '+fmt(rows.length));
    n('controls').hidden=!rows.length;
    const picker=n('run');
    picker.replaceChildren(...rows.map(r=>new Option(r.scenario_name+' · '+r.run_id.slice(0,8),r.run_id)));
    if(!row)picker.prepend(new Option(tr('evSelect'),''));
    picker.value=row?id:'';
    n('conditions').hidden=true;
    n('present').disabled=!model&&!present;
    n('print').disabled=stale();
    n('print-all').hidden=!archive||rows.length<2;
    n('brief').hidden=!model;
    let hint='';
    if(stale())hint='evNoExport';
    else if(!model)hint=d?'xpInvalid':id&&id===failed()?'evLoadError':!rows.length?'evNoRuns':!row?'evSelect':'evWaiting';
    n('message').hidden=!hint;write('message',hint?tr(hint):'');
    if(model)summary();
    if(archive)onSelection(rows,id);
  }
  function refreshChecks(){
    const count=choices.filter(c=>c.input.checked).length;
    write('counter',tr('evChecklist')+'  '+fmt(count)+' / '+fmt(MAX_RUNS));
    n('save').disabled=reading||!count||count>MAX_RUNS||stale();
    n('import').disabled=reading;
    for(const {input} of choices)input.disabled=reading||(!input.checked&&count>=MAX_RUNS);
  }
  function showDialog(){
    n('close').setAttribute('aria-label',tr('evClose'));
    write('file-help',tr(archive?'evArchiveHelp':'evSelectHelp'));write('error','');
    choices=[];const picks=n('picks');picks.replaceChildren();
    for(const row of list()){
      const label=el('label'),input=el('input');
      input.type='checkbox';input.checked=row.run_id===current();
      const name=el('span',row.scenario_name);name.dir='auto';
      label.append(input,name,el('bdi',row.run_id.slice(0,8),'muted small'));
      input.addEventListener('change',refreshChecks);picks.append(label);
      choices.push({row,input});
    }
    refreshChecks();n('dialog').showModal();
  }
  function closeDialog(){
    ticket++;reading=false;choices=[];n('file').value='';
    n('picks').replaceChildren();write('error','');write('counter','');
    if(n('dialog').open)n('dialog').close();
  }
  function startRead(){
    const op=++ticket;
    reading=true;refreshChecks();write('error',tr('evOpening'));return op;
  }
  function fail(op,why){
    if(op!==ticket)return;
    reading=false;write('error',tr(why));refreshChecks();
  }
  async function save(){
    const selected=choices.filter(c=>c.input.checked).map(c=>c.row);
    if(!selected.length||selected.length>MAX_RUNS||reading||stale())return;
    const op=startRead();
    try{
      const details=[];
      for(const row of selected){
        const d=archive?row:await request('/runs/'+encodeURIComponent(row.run_id));
        if(op!==ticket)return;
        if(!sameRun(row,d)||row.execution_build!==d.execution_build||row.finished_at_ms!==d.finished_at_ms)throw Error();
        details.push(d);
      }
      const data=await sealEvidence(details);
      if(op!==ticket)return;
      const url=URL.createObjectURL(new Blob([data],{type:'application/json'}));
      const link=el('a');link.href=url;link.download='spector-evidence-'+JSON.parse(data).sha256.slice(0,12)+'.json';
      document.body.append(link);link.click();link.remove();setTimeout(()=>URL.revokeObjectURL(url),30000);
      closeDialog();
    }catch{fail(op,'evLoadError');}
  }
  function attach(records,hash){
    archive=records;archiveId=records[0].run_id;digest=hash;
    closeDialog();signature='';render();
  }
  async function open(text){
    const op=startRead();
    try{
      const records=await openEvidence(text);
      if(op===ticket)attach(records,JSON.parse(text).sha256);
    }catch(e){fail(op,'evFileError');throw e;}
  }
  n('file').addEventListener('change',async e=>{
    const file=e.target.files[0];e.target.value='';
    if(!file||reading)return;
    const op=startRead();
    try{
      if(file.size>MAX_BYTES)throw Error();
      const data=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer());
      if(op===ticket)await open(data);
    }catch{fail(op,'evFileError');}
  });
  function discard(){
    archive=null;archiveId=null;digest=null;signature='';source=null;model=null;index=0;key=money;
    for(const id of ['run','conditions','mode','message','context','label','verdict','unit','delta','ci','explainer',
      'graph-title','pairs','bars','pointer','tiles','tradeoff','comparison','definitions','cross','coverage','next',
      'method','source','fingerprint','paper'])n(id).replaceChildren();
    n('brief').hidden=n('banner').hidden=true;
  }
  function leave(){
    closeDialog();discard();presentation(false);printingAll=false;
  }
  n('dialog').addEventListener('cancel',e=>{e.preventDefault();closeDialog();});
  n('back').addEventListener('click',()=>{if(!offline){discard();render();}});
  n('present').addEventListener('click',()=>{presentation(!present);window.scrollTo(0,0);});
  document.addEventListener('keydown',e=>{
    if(e.key==='Escape'&&present&&!n('dialog').open){presentation(false);n('present').focus();}
  });
  n('print').addEventListener('click',()=>print(false));
  n('print-all').addEventListener('click',()=>print(true));
  n('pack').addEventListener('click',showDialog);n('close').addEventListener('click',closeDialog);
  n('save').addEventListener('click',save);
  n('import').addEventListener('click',()=>n('file').click());
  n('run').addEventListener('change',e=>change(e.target.value));
  return {render,open,change,leave,reset:leave};
}
