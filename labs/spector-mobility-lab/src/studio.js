import {displayLabel} from './locales.js';
// Scenario Studio handles inputs only. No simulation or dispatch runs in the browser.
import {integer, benchmarkVariants, commercialRates, twinRates} from './contracts.js';
import {validateScenario, sameScenario} from './recipe.js';

export const labelsEN={
  reuseSetup:'Reuse setup',reuseConfirm:'Replace the Studio draft with the inputs from this report? The saved run will stay unchanged.',
  studioDesc:'Build a synthetic workload and compare dispatch policies.',
  openSetup:'Open setup', saveSetup:'Save setup',reviewRun:'Review & run', scenarioTab:'Scenario',
  distributionTab:'Distribution',settingsTab:'Run settings', scenarioBase:'Starting point',reset:'Reset',
  fromPreset:'Preset',fromDay:'24-hour model',manualOrigin:'Custom scenario. Choosing a preset will replace your edits.',
  customOption:'Custom scenario',workloadTitle:'Workload',seedHint:'Keep the same seed to repeat the random inputs.',
  scaleDesc:'Totals are split proportionally across periods and zones. Adjust individual counts in Distribution.',
  distributionTitle:'Demand & fleet',distributionHint:'Set exact counts for each zone and period. The totals update together when you apply changes.',
  detachWarning:'Editing this day creates a custom scenario and removes its generator reference.',
  phasesTitle:'Requests by period',period:'Period',demandAxis:'Requests',trafficPercent:'Time (%)',
  trafficHint:'100% keeps the original travel time. 150% adds half as much time. Allowed range 50–300%.',
  applyDist:'Apply changes',discard:'Discard',noOptions:'Only the standard comparison is available on this engine.',
  byPeriod:'By period',trafficAxis:'Travel time', elapsed:'Elapsed time',odTitle:'Origin & destination weights',
  reviewTitle:'Review experiment',reviewHint:'Synthetic workload. Counts describe simulated requests per policy. They do not measure simultaneous connections. Results are saved in the Lab database.',
  backEditor:'Back to editor',checkForm:'Enter a name up to 120 UTF-8 bytes, a whole seed, 1–1,000,000 requests and 1–100,000 vehicles.',
  genDraft:'Generate the day to preview these inputs and enable review.',genReady:'Day generated',
  genManual:'Custom',badDist:'Check the counts and travel times. Totals must be 1–100,000 vehicles and 1–1,000,000 requests.',
  distDraft:'Apply or discard the distribution changes before continuing.',badImport:'Could not open this setup. Check its format, size, scenario and engine compatibility.',
  badGeneration:'This day differs from the current generator output. The original setup was kept.',
  importOK:'Setup opened. Review the assumptions before running.',reviewMode:'Simulation',reviewRoute:'Routing',reviewVisits:'Request visits per policy',
  reviewPairs:'Paired comparisons',reviewBase:'Base',reviewTime:'Time',reviewCosts:'Cost model',noneStudio:'Off',
  noChart:'Preview will update after the inputs are valid.',studioWaiting:'Loading setup…',reviewRange:'Seed range',
  reviewScenarios:'Workload variants',checkJson:'Check the JSON schema, values and route source. Restore the editor to undo.',
  reviewSource:'Source',reviewSolo:'Single comparison',reviewCostHint:'Illustrative SAR',reviewPolicy:'Policies',
  reviewCustom:'Custom input',reviewChange:'The setup changed. Review it again.',studioPeriod:'Period',visitsHint:'Includes all seeds and stress variants.',
  chartFactor:'of base travel time',studioApply:'Distribution applied.',manualNotice:'Custom scenario applied.',
  reviewFiles:'Choose a Studio setup file (.json, up to 512 KiB).',reviewCreate:'Download inputs as JSON, without credentials or results.',
  reviewHybrid:'Street hail · rejection · cancellation',reviewCostsList:'SAR per km · busy h · fleet h · trip',
  reviewStress:'Demand · travel time',reviewTraffic:'Travel time factor',reviewCorridor:'Corridor',
  dayScale:'Use whole percentages from 75 to 150.',reviewNoModel:'Preset',checkRun:'Check Run settings.',
};
export const labelsAR={
  reuseSetup:'استخدام الإعدادات',reuseConfirm:'هل تريد استبدال مسودة الاستوديو بمدخلات هذا التقرير؟ ستبقى التجربة المحفوظة كما هي.',
  studioDesc:'أنشئ طلبات محاكاة وقارن بين سياسات توزيع الرحلات.',
  openSetup:'فتح الإعدادات',saveSetup:'حفظ الإعدادات',reviewRun:'مراجعة وتشغيل',scenarioTab:'السيناريو',
  distributionTab:'التوزيع',settingsTab:'التشغيل',scenarioBase:'نقطة البداية',reset:'إعادة ضبط',
  fromPreset:'سيناريو جاهز',fromDay:'نموذج ٢٤ ساعة',manualOrigin:'سيناريو مخصص. اختيار سيناريو جاهز سيستبدل تعديلاتك.',
  customOption:'سيناريو مخصص',workloadTitle:'حجم المحاكاة',seedHint:'استخدم البذرة نفسها لتكرار المدخلات العشوائية.',
  scaleDesc:'تُوزع الإجماليات بالتناسب بين الفترات والمناطق. يمكنك تعديل كل قيمة في قسم التوزيع.',
  distributionTitle:'الطلب والأسطول',distributionHint:'حدّد الأعداد لكل منطقة وفترة. تتحدث الإجماليات معًا عند تطبيق التعديلات.',
  detachWarning:'تعديل هذا اليوم ينشئ سيناريو مخصصًا ويلغي ارتباطه بالمولّد.',
  phasesTitle:'الطلبات حسب الفترة',period:'الفترة',demandAxis:'الطلبات',trafficPercent:'الوقت (٪)',
  trafficHint:'١٠٠٪ يُبقي وقت الرحلة كما هو و١٥٠٪ يزيده بمقدار النصف. النطاق المسموح ٥٠–٣٠٠٪.',
  applyDist:'تطبيق التغييرات',discard:'تجاهل',noOptions:'المقارنة القياسية فقط متاحة في هذا المحرك.',
  byPeriod:'حسب الفترة',trafficAxis:'وقت الرحلة',elapsed:'الوقت المنقضي',odTitle:'أوزان مناطق الانطلاق والوصول',
  reviewTitle:'مراجعة التجربة',reviewHint:'محاكاة ببيانات اصطناعية. الأعداد تمثل الطلبات لكل سياسة ولا تقيس الاتصالات المتزامنة. تُحفظ النتائج في قاعدة بيانات المختبر.',
  backEditor:'العودة للتحرير',checkForm:'أدخل اسمًا حتى ١٢٠ بايت بترميز UTF-8 وبذرة صحيحة ومن ١ إلى مليون طلب ومن ١ إلى ١٠٠ ألف مركبة.',
  genDraft:'ولّد اليوم لمعاينة المدخلات وتفعيل المراجعة.',genReady:'تم توليد اليوم',genManual:'مخصص',
  badDist:'تحقق من الأعداد والأوقات. يجب أن يكون الإجمالي من ١ إلى ١٠٠ ألف مركبة ومن ١ إلى مليون طلب.',
  distDraft:'طبّق تغييرات التوزيع أو تجاهلها قبل المتابعة.',badImport:'تعذّر فتح الإعدادات. تحقق من التنسيق والحجم والسيناريو وتوافق المحرك.',
  badGeneration:'يختلف اليوم عن ناتج المولّد الحالي. تم الاحتفاظ بالإعدادات السابقة.',
  importOK:'تم فتح الإعدادات. راجع الافتراضات قبل التشغيل.',reviewMode:'المحاكاة',reviewRoute:'المسارات',reviewVisits:'عدد الطلبات لكل سياسة',
  reviewPairs:'المقارنات المزدوجة',reviewBase:'الأساس',reviewTime:'الوقت',reviewCosts:'نموذج التكلفة',noneStudio:'معطّل',
  noChart:'تُحدّث المعاينة بعد تصحيح المدخلات.',studioWaiting:'جارٍ تحميل الإعدادات…',reviewRange:'نطاق البذور',
  reviewScenarios:'حالات المحاكاة',checkJson:'تحقق من صيغة JSON والقيم ومصدر المسارات أو استعد النسخة السابقة.',
  reviewSource:'المصدر',reviewSolo:'مقارنة واحدة',reviewCostHint:'تقديرات بالريال',reviewPolicy:'السياسات',
  reviewCustom:'مدخلات مخصصة',reviewChange:'تغيّرت الإعدادات. راجعها من جديد.',studioPeriod:'الفترة',visitsHint:'يشمل كل البذور وحالات الضغط.',
  chartFactor:'من وقت الرحلة الأساسي',studioApply:'تم تطبيق التوزيع.',manualNotice:'تم تطبيق السيناريو المخصص.',
  reviewFiles:'اختر ملف إعدادات الاستوديو بصيغة JSON بحجم أقصاه ٥١٢ كيبيبايت.',reviewCreate:'تنزيل المدخلات بصيغة JSON دون بيانات الدخول أو النتائج.',
  reviewHybrid:'الشارع · الرفض · الإلغاء',reviewCostsList:'ريال لكل كم · ساعة عمل · ساعة أسطول · رحلة',
  reviewStress:'الطلب · وقت الرحلة',reviewTraffic:'معامل وقت الرحلة',reviewCorridor:'الممر',
  dayScale:'استخدم نسبة مئوية صحيحة بين ٧٥ و١٥٠.',reviewNoModel:'سيناريو جاهز',checkRun:'تحقق من إعدادات التشغيل.',
};

export function duration(seconds) {
  const two=n=>String(n).padStart(2,'0');
  return two(Math.floor(seconds/3600))+':'+two(Math.floor(seconds/60)%60)+(seconds%60?':'+two(seconds%60):'');
}

export function phaseSeries(phases) {
  let t=0;
  return phases.map(p=>{
    const start=t;
    t+=p.duration_seconds;
    return {name:p.name,start:duration(start),end:duration(t),requests:p.requests,time:p.traffic_bps/100};
  });
}

export function redistribute(scenario,vehicles,requests,times,network) {
  const copy=structuredClone(scenario);
  if(vehicles.length!==copy.zones.length||requests.length!==copy.phases.length||times.length!==requests.length)throw new Error('Invalid dimensions');
  copy.zones.forEach((z,i)=>z.initial_vehicles=integer(vehicles[i],0,100000,'Invalid fleet'));
  copy.phases.forEach((phase,i)=>{
    phase.requests=integer(requests[i],0,1000000,'Invalid demand');
    const v=String(times[i]);
    if(!/^\d{1,3}(\.\d{1,2})?$/.test(v))throw new Error('Invalid travel time');
    const [whole,fraction='']=v.split('.');
    phase.traffic_bps=integer(100*Number(whole)+Number(fraction.padEnd(2,'0')),5000,30000,'Invalid travel time');
  });
  const totals=validateScenario(copy,network);
  return {scenario:copy,totals,changed:!sameScenario(copy,scenario)};
}

export function reviewCounts({scenario,benchmark}) {
  const base=scenario.phases.reduce((total,p)=>total+p.requests,0);
  if(!benchmark)return {visits:base,pairs:1,variants:[base],lastSeed:scenario.seed};
  const {total,variants}=benchmarkVariants(scenario,benchmark);
  return {visits:total,pairs:variants.length*benchmark.repetitions,variants:variants.map(v=>v.requests),lastSeed:scenario.seed+(benchmark.repetitions-1)};
}

export function createStudio({s,$,tr,el,text,fmt,zoneName,mapPoint,mapImage,drawZoneMap,refresh,commit,resetPreset,genChanged}) {
  let tab='scenario',series=[],phase=-1,chart='requests',map=true;
  let editorSource=null,editorLang='',previewKey='',pendingEdit=null,edited=false;
  const ids=['scenario','allocation','settings'];
  const pressed=(id,state)=>$(id).setAttribute('aria-pressed',String(state));
  const value=(v,kind)=>fmt(v)+(kind==='time'?'%':'');
  const range=p=>p.start+'–'+p.end;
  const repeatsTime=p=>p.name.startsWith(range(p));
  const customOption=el('option');customOption.disabled=true;customOption.value='custom';
  $('preset').append(customOption);
  function selectTab(next) {
    tab=next;
    for(const id of ids){
      pressed('tab-'+id,id===tab);
      $('pane-'+id).hidden=id!==tab;
    }
    if(next==='allocation')editor();
  }

  function chartFocus(index) {
    phase=index;
    const p=series[index];
    if(!p)return;
    for(const [i,b] of [...$('hour-grid').children].entries()){
      b.setAttribute('aria-pressed',String(i===phase));b.tabIndex=i===phase?0:-1;
    }
    const name=el('strong',displayLabel(p.name,s.lang));name.dir='auto';
    const period=el('bdi',range(p),'muted');period.dir='ltr';
    const info=el('div');info.append(name);if(!repeatsTime(p))info.append(period);
    const amounts=el('div');
    amounts.append(el('strong',fmt(p.requests)+' '+tr('demandAxis')),el('span',fmt(p.time)+'% · '+tr('trafficAxis'),'muted'));
    $('phase-focus').replaceChildren(info,amounts);
    if(!$('demand-panel').hidden&&Number($('od-hour').value)!==index){
      $('od-hour').value=String(index);
      $('od-hour').dispatchEvent(new Event('change'));
    }
  }

  function drawChart() {
    pressed('chart-demand',chart==='requests');pressed('chart-traffic',chart==='time');
    const grid=$('hour-grid');grid.replaceChildren();
    const high=Math.max(1,...series.map(p=>p[chart]));
    // One selectable column per period. Width is categorical, never a time scale.
    for(const [i,p] of series.entries()){
      const b=el('button',undefined,'hour-cell');b.type='button';
      const label=value(p[chart],chart)+' '+range(p)+' · '+displayLabel(p.name,s.lang)+' · '+tr(chart==='requests'?'demandAxis':'chartFactor');
      b.setAttribute('aria-label',label);b.title=label;
      const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
      svg.setAttribute('aria-hidden','true');svg.setAttribute('width','100%');svg.setAttribute('height','100%');
      const rect=document.createElementNS(svg.namespaceURI,'rect');
      const height=p[chart]*100/high;
      for(const [attr,v] of Object.entries({width:'100%',height:height+'%',y:(100-height)+'%',rx:series.length>10?'4':'8'}))rect.setAttribute(attr,v);
      svg.append(rect);
      if(series.length<=4)b.append(el('span',value(p[chart],chart)+' '));
      b.append(svg);
      if(series.length<=4)b.append(el('small',p.start));
      b.addEventListener('click',()=>chartFocus(i));
      b.addEventListener('keydown',e=>{
        const next={ArrowLeft:i-1,ArrowRight:i+1,Home:0,End:series.length-1}[e.key];
        if(next===undefined)return;
        e.preventDefault();chartFocus(Math.min(series.length-1,Math.max(0,next)));grid.children[phase].focus();
      });
      grid.append(b);
    }
    text('chart-start',series[0]?.start);text('chart-end',series.at(-1)?.end);
    if(phase<0||phase>=series.length)phase=series.findIndex(p=>p[chart]===high);
    chartFocus(phase);
  }
  function listOnly(){
    $('studio-map-tabs').hidden=true;$('studio-map').hidden=true;$('zone-list').classList.remove('sr');
  }
  function mapMode() {
    const zones=(edited?pendingEdit?.scenario:s.scenario)?.zones;
    if(!zones||!zones.every(z=>mapPoint(z.center))||(mapImage.complete&&!mapImage.naturalWidth))return listOnly();
    $('studio-map-tabs').hidden=false;
    pressed('studio-show-map',map);pressed('studio-show-list',!map);
    $('zone-list').classList.toggle('sr',map);$('studio-map').hidden=!map;
    if(map&&mapImage.naturalWidth&&s.view==='studio'&&!$('studio-fleet').hidden){
      drawZoneMap($('studio-canvas'),zones,listOnly);
    }
  }
  function preview(v,scenario){
    const key=JSON.stringify([s.lang,scenario?.zones,scenario?.phases.map(p=>[p.name,p.requests,p.traffic_bps,p.duration_seconds]),!!s.generation,edited]);
    text('preview-empty',tr(s.genDraft?'genDraft':edited?'badDist':'noChart'));
    $('chart-content').hidden=!v;$('preview-empty').hidden=!!v;$('studio-fleet').hidden=!v;
    for(const id of ['chart-demand','chart-traffic'])$(id).disabled=!v;
    if(previewKey===key)return;
    previewKey=key;
    $('zone-list').replaceChildren();$('phase-focus').replaceChildren();$('hour-grid').replaceChildren();
    if(!v){
      series=[];$('studio-canvas').width=0;return;
    }
    for(const z of scenario.zones){
      const row=el('div',undefined,'zone-row'),bar=el('progress');
      bar.max=v.fleet;bar.value=z.initial_vehicles;bar.setAttribute('aria-label',zoneName(z));
      row.append(el('bdi',zoneName(z)),el('span',fmt(z.initial_vehicles)),bar);$('zone-list').append(row);
    }
    series=phaseSeries(scenario.phases);
    drawChart();mapMode();
  }

  function numeric(id,value,max,label,time=false){
    const input=el('input');input.type='number';input.id=id;input.value=value;
    input.min=time?50:0;input.max=max;input.step=time?'0.01':'1';input.required=true;
    input.inputMode=time?'decimal':'numeric';input.setAttribute('aria-label',label);
    input.addEventListener('input',edit);return input;
  }
  function editor(){
    const source=s.scenario;
    if(!source||tab!=='allocation'||(source===editorSource&&editorLang===s.lang))return;
    const old=edited?distributionValues():null;
    editorSource=source;editorLang=s.lang;
    $('detach-warning').hidden=!s.generation;
    $('zone-editor').replaceChildren(...source.zones.map((z,i)=>{
      const row=el('div',undefined,'zone-edit'),name=zoneName(z),label=el('label',name);
      label.htmlFor='zone-'+i;
      row.append(label,numeric(label.htmlFor,old?old.vehicles[i]:z.initial_vehicles,100000,name));return row;
    }));
    $('phase-editor').replaceChildren(...phaseSeries(source.phases).map((p,i)=>{
      const row=el('div',undefined,'phase-edit'),caption=el('div'),title=el('bdi',displayLabel(p.name,s.lang));
      const interval=el('small',range(p),'muted');interval.dir='ltr';caption.append(title);if(!repeatsTime(p))caption.append(interval);
      row.append(caption,numeric('phase-'+i,old?old.requests[i]:p.requests,1000000,displayLabel(p.name,s.lang)+' · '+tr('demandAxis')),
        numeric('time-'+i,old?old.times[i]:p.time,300,displayLabel(p.name,s.lang)+' · '+tr('trafficPercent'),true));
      return row;
    }));
  }
  function distributionValues(){
    const fields=prefix=>[...$('pane-allocation').querySelectorAll('input[id^="'+prefix+'-"]')].map(e=>e.value);
    return {vehicles:fields('zone'),requests:fields('phase'),times:fields('time')};
  }
  function edit(){
    const {vehicles,requests,times}=distributionValues();
    try{pendingEdit=redistribute(s.scenario,vehicles,requests,times,s.config?.spatial?.network);}
    catch{pendingEdit=null;}
    edited=!pendingEdit||pendingEdit.changed;
    refresh();
  }
  function clearDraft(){
    edited=false;pendingEdit=null;editorSource=null;
  }
  function reset(){
    clearDraft();phase=-1;previewKey='';chart='requests';map=true;
    selectTab('scenario');
    for(const id of ['zone-editor','phase-editor','review-facts','review-name','setup-file','draft-fleet','draft-requests','od-head','od-body']){
      if(id==='setup-file')$(id).value='';else $(id).replaceChildren();
    }
    $('demand-panel').open=false;document.querySelector('#pane-scenario details').open=false;
    $('studio-review').close();
  }

  function controls(locked,error) {
    const draft=edited||s.dirty,day=s.day;
    const title=tr('customOption');
    if(customOption.textContent!==title)customOption.textContent=title;
    $('manual-origin').hidden=$('preset').value!=='custom';
    $('source-tabs').hidden=!s.catalog||s.scenario?.routes?.kind==='pinned_graph';
    pressed('source-preset',!day);pressed('source-day',day);
    $('preset-panel').hidden=day;$('generator-panel').hidden=!day;$('generator-actions').hidden=!day;
    $('scale-desc').hidden=day;
    for(const id of ['source-preset','source-day','preset','reset','open-setup','setup-file'])$(id).disabled=locked||draft;
    for(const id of ['tab-scenario','tab-settings','tab-allocation'])$(id).disabled=locked||draft||(id==='tab-allocation'&&(!s.formValid||s.genDraft));
    $('scenario-json').disabled=locked||s.genDraft||(!s.formValid&&!s.dirty);
    $('apply-json').disabled=locked||!s.dirty;
    $('restore-json').disabled=locked||!s.dirty;
    $('save-setup').disabled=locked||!!error;
    $('open-setup').title=tr('reviewFiles');$('save-setup').title=tr('reviewCreate');
    $('close-review').setAttribute('aria-label',tr('dismissMessage'));
    $('no-options').hidden=['spatial','twin','benchmark','commercial'].some(k=>!$(k+'-settings').hidden);
    $('studio-warning').hidden=!error;
    text('studio-warning',error);
    if(tab==='allocation'){
      editor();
      const v=edited?pendingEdit?.totals:validateScenario(s.scenario,s.config?.spatial?.network);
      text('draft-requests',v?fmt(v.requests):'—');text('draft-fleet',v?fmt(v.fleet):'—');
      $('apply-distribution').disabled=locked||!edited||!pendingEdit;
      $('discard-distribution').disabled=locked||!edited;
      for(const input of $('pane-allocation').querySelectorAll('input'))input.disabled=locked;
    }
  }

  function review(plan){
    const {scenario:q,twin,commercial,benchmark,spatial,generation}=plan;
    const totals=validateScenario(q,s.config.spatial?.network);
    const counts=reviewCounts(plan),facts=$('review-facts');
    facts.replaceChildren();text('review-name',q.name);
    const row=(key,val)=>{
      const item=el('div'),dd=el('dd');dd.append(el('bdi',val));item.append(el('dt',tr(key)),dd);facts.append(item);
    };
    const input=generation?.input;
    const source=input?['gen-region','gen-profile'].map(id=>$(id).selectedOptions[0].textContent).join(' · '):
      $('preset').value==='custom'?tr('reviewCustom'):$('preset').selectedOptions[0].textContent;
    row('reviewSource',source);
    row('reviewRoute',tr(spatial?'pinnedMode':'assumed'));
    row('reviewMode',tr(twin?'twinMode':'coarse'));
    row('reviewPolicy',tr('baseline')+' · Spector');
    row('requests',fmt(totals.requests));row('fleet',fmt(totals.fleet));row('horizon',fmt(totals.horizon/3600));
    if(input)row('reviewTraffic',fmt(input.traffic_scale_bps/100)+'%');
    if(spatial?.corridor){
      const c=spatial.corridor;
      row('reviewCorridor',zoneName(q.zones[c.from])+' → '+zoneName(q.zones[c.to])+' · '+fmt(c.start_phase+1)+'–'+fmt(c.end_phase)+' · '+fmt(c.extra_bps/100)+'%');
    }
    if(twin)row('reviewHybrid',twinRates.slice(0,3).map(k=>fmt(twin[k]/100)+'%').join(' · '));
    row(benchmark?'reviewRange':'seed',fmt(q.seed)+(benchmark?' – '+fmt(counts.lastSeed):''));
    if(benchmark){
      row('reviewStress',[benchmark.demand_bps,benchmark.traffic_bps].map(v=>v===null?tr('noneStudio'):fmt(v/100)+'%').join(' · '));
      row('reviewScenarios',counts.variants.map(fmt).join(' · '));
    }
    row('reviewPairs',fmt(counts.pairs));row('reviewVisits',fmt(counts.visits));
    row('reviewCosts',tr(commercial?'reviewCostHint':'noneStudio'));
    if(commercial)row('reviewCostsList',commercialRates.map(k=>fmt(commercial[k]/100)).join(' · '));
    $('studio-review').showModal();$('studio-review').scrollTop=0;
  }
  for(const id of ids)$('tab-'+id).addEventListener('click',()=>{selectTab(id);refresh();});
  $('source-day').addEventListener('click',()=>{
    if(s.day)return;
    s.day=true;s.genDraft=true;s.formValid=false;
    genChanged();
  });
  $('source-preset').addEventListener('click',()=>{
    if(!s.day)return;
    if(s.generation||!s.scenario){s.day=false;s.genDraft=false;resetPreset();}
    else {s.day=false;s.genDraft=false;commit(s.scenario,false);}
  });
  $('apply-distribution').addEventListener('click',()=>{
    if(!edited||!pendingEdit)return;
    const scenario=pendingEdit.scenario;
    clearDraft();commit(scenario,true);
  });
  $('discard-distribution').addEventListener('click',()=>{clearDraft();refresh();});
  for(const [id,kind] of [['chart-demand','requests'],['chart-traffic','time']]){
    $(id).addEventListener('click',()=>{chart=kind;drawChart();});
  }
  $('od-hour').addEventListener('change',()=>chartFocus(Number($('od-hour').value)));
  for(const id of ['back-review','close-review'])$(id).addEventListener('click',()=>$('studio-review').close());
  $('studio-show-map').addEventListener('click',()=>{map=true;mapMode();});
  $('studio-show-list').addEventListener('click',()=>{map=false;mapMode();});
  mapImage.addEventListener('load',mapMode);mapImage.addEventListener('error',listOnly);
  document.fonts.addEventListener('loadingdone',mapMode);
  let width=0;
  new ResizeObserver(([entry])=>{
    if(entry.contentRect.width!==width){width=entry.contentRect.width;if(width)mapMode();}
  }).observe($('studio-fleet'));
  return {preview,mapMode,controls,reset,review,clearPhase:()=>{phase=-1;previewKey='';},
    get edited(){return edited;},get pending(){return pendingEdit;}};
}
