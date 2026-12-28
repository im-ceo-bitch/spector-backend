import {numberLocale} from './locales.js';
import {active} from './contracts.js';
import {groupPeers,runTiming,summarize,validateProfile,parseProfiles,MAX_PROFILE_COUNT,MAX_PROFILE_TOTAL_BYTES} from './performance-data.js';
import {scales,makeLoad,createSeries} from './performance-series.js';

export const perfEN={
  pfTitle:'Performance Center',pfShort:'Load',pfProof:'Proof',pfSubtitle:'Synthetic demand · Single worker',
  pfChoose:'Select run',pfNew:'Load test',pfRetry:'Retry same ID',pfStop:'Stop series',pfEmpty:'Measure your first run',
  pfEmptyText:'Review a load from 1,000 to 1 million synthetic requests, then start the worker.',
  pfRate:'Throughput',pfRps:'requests / sec',pfProgress:'Progress',pfMemory:'Memory',pfRepeat:'Repeats',
  pfTime:'Run time',pfRun:'Run summary',pfConditions:'Workloads',pfPeers:'Matching runs',pfQueue:'Worker queue',
  pfComparable:'Each bar shows the median of one scenario, plan, seed and build. Check that the same machine was used. Select a workload to inspect its runs.',
  pfSampleNote:'Run time excludes the queue. P95 uses the nearest rank and equals the slowest run in samples below 20.',
  pfResources:'Worker profiles',pfImport:'Import JSON',pfExport:'Export profile',pfSize:'Requests per run',pfRounds:'Sequential runs',
  pfWorkload:'Riyadh · Hybrid fleet, assumed routes and default cost model. Both dispatch policies share the same demand.',
  pfReview:'Keep this view open. Leaving stops future submissions. A submitted run stays in the queue until you cancel it separately.',
  pfStart:'Start test',pfTotal:'Total requests',pfCars:'Vehicles',pfSpace:'Registry slots left',pfWait:'Queue wait',
  pfPeak:'Peak RSS',pfCpu:'CPU time',pfElapsed:'Worker time',pfTimer:'Time limit',pfCap:'RSS limit',pfDevice:'Platform',
  pfBuild:'Build',pfUnset:'Off',pfImported:'Profiles loaded locally',pfFailed:'No changes. Check the size, format and matching completed run for every file.',
  pfInvalid:'This load is unavailable. Check the server preset, limits and build.',pfBusy:'Wait for the queue to clear and check registry space.',
  pfLoad:'Loading preset…',pfPending:'Pending slots',pfStored:'Registry',pfWorkers:'Workers',pfIdle:'Idle',
  pfMissing:'Import a matching worker profile to view these samples.',pfUnmatched:'No completed runs with matching build and usable timing.',
  pfHelp:'Load the JSON files from SPECTOR_LAB_PERF_DIR. Validation checks run IDs, workload and build. Files stay in this tab until you lock it.',
  pfOffline:'Recorded profiles · Local playback only. Select a run to inspect its resource limits or export its JSON.',
  pfScope:'Synthetic requests per second of run time, excluding queue wait. This does not measure concurrent users.',
  pfMeasured:'Worker clock · requests',pfObserved:'Browser observations · requests',pfRSS:'Process RSS · MiB',pfSeries:'Oldest first · ms',
  pfLegend:'RSS and CPU cover the Lab process only. Memory is sampled and short peaks can be missed. The database is excluded.',
  pfDb:'Run registry only. Worker measurements are optional.',pfPerf:'Worker profile linked',pfSeek:'Inspect sample',
  pfMedian:'Median',pfMin:'Fastest',pfMax:'Slowest',pfRuns:'runs',pfVisits:'requests',pfSec:'s',pfMs:'ms',
  pfActive:'In progress',pfLost:'Receipt missing. Retry with the same ID.',pfHalt:'Series interrupted. Check the run registry.',
  pfStopHint:'completed · Stop affects future runs only',pfTimeError:'Time limit reached',pfRssError:'Memory limit reached',pfClose:'Close',
  pfUnversioned:'Set a versioned Lab build to compare repeated runs.',pfQueueHint:'A new test requires an idle queue, a free registry slot and a connection.',
  pfPaired:'This benchmark counts visits across seeds and variants. Each policy sees the same demand.',pfPoll:'Waiting for the next worker update…',pfNoRate:'Throughput appears after completion.',pfPartial:'This run did not finish. Excluded from comparisons.',
};
export const perfAR={
  pfTitle:'مركز الأداء',pfShort:'الأداء',pfProof:'الأدلة',pfSubtitle:'طلب افتراضي · عامل واحد',
  pfChoose:'اختر تجربة',pfNew:'اختبار الحمل',pfRetry:'إعادة المحاولة بالمعرّف نفسه',pfStop:'إيقاف السلسلة',pfEmpty:'قِس أداء تجربتك الأولى',
  pfEmptyText:'راجع حجم الحمل من ألف إلى مليون طلب افتراضي ثم ابدأ الاختبار.',
  pfRate:'معدل المعالجة',pfRps:'طلب / ثانية',pfProgress:'التقدّم',pfMemory:'الذاكرة',pfRepeat:'التكرارات',
  pfTime:'مدة التنفيذ',pfRun:'ملخص التجربة',pfConditions:'أحمال العمل',pfPeers:'التجارب المتطابقة',pfQueue:'قائمة الانتظار',
  pfComparable:'يعرض كل شريط وسيط التجارب المتطابقة في السيناريو والخطة والبذرة والإصدار. تحقّق من استخدام الجهاز نفسه. اختر حملاً لعرض تجاربه.',
  pfSampleNote:'مدة التنفيذ تستثني الانتظار. المئين ٩٥ حسب الرتبة الأقرب يساوي أبطأ تجربة عندما يكون العدد أقل من ٢٠.',
  pfResources:'ملفات قياس الأداء',pfImport:'استيراد JSON',pfExport:'تصدير القياسات',pfSize:'الطلبات لكل تجربة',pfRounds:'التجارب المتتالية',
  pfWorkload:'الرياض · أسطول هجين ومسارات مفترضة ونموذج التكاليف الافتراضي. تُقارن السياستان بالطلب نفسه.',
  pfReview:'أبقِ الصفحة مفتوحة. عند المغادرة يتوقف إرسال التجارب اللاحقة. ألغِ التجربة المرسلة بشكل منفصل لإيقافها.',
  pfStart:'بدء الاختبار',pfTotal:'مجموع الطلبات',pfCars:'المركبات',pfSpace:'المتاح في السجل',pfWait:'وقت الانتظار',
  pfPeak:'ذروة الذاكرة المقيمة',pfCpu:'وقت المعالج',pfElapsed:'مدة عمل المحرك',pfTimer:'الحد الزمني',pfCap:'حد الذاكرة',pfDevice:'المنصة',
  pfBuild:'الإصدار',pfUnset:'معطّل',pfImported:'ملفات محمّلة محلياً',pfFailed:'لم يتغير شيء. تحقق من حجم الملفات وصيغتها ومطابقة كل ملف لتجربة مكتملة.',
  pfInvalid:'الحمل غير متاح. تحقّق من إعدادات الخادم وحدوده وإصداره.',pfBusy:'انتظر فراغ القائمة وتحقق من توفر مساحة في السجل.',
  pfLoad:'جارٍ تحميل الإعدادات…',pfPending:'الأماكن المشغولة',pfStored:'السجل',pfWorkers:'العاملون',pfIdle:'خامل',
  pfMissing:'استورد ملف قياسات مطابقاً لعرض العينات.',pfUnmatched:'لا توجد تجارب مكتملة بإصدار مطابق وتوقيت صالح.',
  pfHelp:'اختر ملفات JSON من SPECTOR_LAB_PERF_DIR. نتحقق من المعرّف والحمل والإصدار. تبقى الملفات في علامة التبويب حتى تقفلها.',
  pfOffline:'قياسات مسجلة للعرض المحلي فقط. اختر تجربة لمراجعة حدودها أو تصدير ملفها.',
  pfScope:'طلبات افتراضية في ثانية من التنفيذ دون انتظار. لا يقيس ذلك عدد المستخدمين المتزامنين.',
  pfMeasured:'ساعة المحرك · طلبات',pfObserved:'رصد المتصفح · طلبات',pfRSS:'الذاكرة المقيمة للعملية · MiB',pfSeries:'الأقدم أولاً · مللي ثانية',
  pfLegend:'قياسات المعالج والذاكرة تخص عملية المختبر فقط وتستثني قاعدة البيانات. قد تفوت العيّنات ذُرى الذاكرة القصيرة.',
  pfDb:'من سجل التجارب فقط. قياسات المحرك اختيارية.',pfPerf:'تم ربط ملف القياسات',pfSeek:'تفحّص عيّنة',
  pfMedian:'الوسيط',pfMin:'الأسرع',pfMax:'الأبطأ',pfRuns:'تجارب',pfVisits:'طلب',pfSec:'ث',pfMs:'مللي ثانية',
  pfActive:'قيد التنفيذ',pfLost:'لم يصل التأكيد. أعد المحاولة بالمعرّف نفسه.',pfHalt:'توقّفت السلسلة. راجع السجل.',
  pfStopHint:'مكتملة · الإيقاف للتجارب التالية فقط',pfTimeError:'انتهى الوقت المحدد',pfRssError:'تجاوز حد الذاكرة',pfClose:'إغلاق',
  pfUnversioned:'حدّد إصداراً معروفاً للمختبر لمقارنة التكرارات.',pfQueueHint:'يتطلب الاختبار الجديد قائمة فارغة ومكاناً في السجل واتصالاً بالخادم.',
  pfPaired:'تُحسب زيارات الطلبات عبر البذور والسيناريوهات. تستخدم كل سياسة الطلب نفسه.',pfPoll:'في انتظار تحديث المحرك…',pfNoRate:'يظهر معدل المعالجة بعد الاكتمال.',pfPartial:'لم تكتمل التجربة. استُبعدت من المقارنات.',
};

const dash='—';
function graphic(tag,props){
  const node=document.createElementNS('http://www.w3.org/2000/svg',tag);
  for(const [name,value] of Object.entries(props))node.setAttribute(name,String(value));
  return node;
}

export function createPerformance({s,$,tr,el,text,fmt,select,request,accepted,cancelRun,showReport,profiles=new Map(),offline=false}){
  let tab='progress',measure='duration',focused=null,chart=[],cache='',profileRevision=0;
  let base=null,loadSeq=0,importSeq=0,problem='',notice='',loading=false;
  const observed=new Map(),node=k=>$('pf-'+k),write=(k,v)=>text('pf-'+k,v);
  const local=n=>new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:3}).format(n);
  const ms=n=>!Number.isFinite(n)?dash:n>=1000?local(n/1000)+' '+tr('pfSec'):fmt(n)+' '+tr('pfMs');
  const rate=n=>Number.isFinite(n)?fmt(Math.round(n)):dash;
  const mib=k=>Number.isFinite(k)?fmt(k/1024)+' MiB':dash;
  const stale=()=>!offline&&$('connection')?.dataset.key==='degraded';
  const current=()=>s.runs.find(r=>r.run_id===s.selected);
  const validProfile=r=>r&&validateProfile(profiles.get(r.run_id),r)?profiles.get(r.run_id):null;
  const label=r=>tr(active(r)&&r.cancellation_requested?'cancelling':r.status);
  const tag=r=>r.run_id.slice(0,8);

  let sending=false;
  const available=()=>!offline&&!sending&&s.view==='performance'&&s.token&&!s.pending&&!s.busy&&!stale()&&
    s.runs.length<s.config.max_retained&&!s.runs.some(active);
  const series=createSeries({
    async submit(payload){
      // Stopping a series cannot recall a POST that has already left the tab.
      const epoch=s.epoch;
      sending=true;
      try{return await request('/runs',{method:'POST',body:JSON.stringify(payload)});}
      finally{if(epoch===s.epoch){sending=false;render();}}
    },
    uuid:()=>crypto.randomUUID(),available,
    notify(row){if(row)accepted(row);else render();}
  });
  function fields(id,values){
    const items=values.map(([key,value])=>{
      const item=el('div');item.append(el('dt',tr(key)),el('dd',value));return item;
    });
    node(id).replaceChildren(...items);
  }
  function choose(id,body,row,selected){
    const button=el('button',undefined,'pf-item');button.type='button';
    button.append(...body);button.setAttribute('aria-pressed',String(selected));
    button.dataset.pick=row.run_id;button.addEventListener('click',()=>select(row.run_id));
    node(id).append(button);
  }
  function segment(ids,key){
    for(const id of ids)node(id).setAttribute('aria-pressed',String(id===key));
  }
  function showSample(index){
    if(!chart.length)return;
    const i=Math.min(chart.length-1,Math.max(0,index)),p=chart[i];
    node('cursor').value=String(i);
    const desc=(tab==='repeat'?'#'+fmt(i+1):local(p.x)+' '+tr('pfSec'))+' · '+
      fmt(p.y)+' '+(tab==='memory'?'MiB':tr(tab==='progress'?'pfVisits':'pfMs'));
    write('point',desc);node('cursor').setAttribute('aria-valuetext',desc);
    node('markers').style.setProperty('--x',p.left+'%');
    node('markers').style.setProperty('--y',p.top+'%');
  }
  function plot(row,profile,peers){
    const repeated=tab==='repeat',memory=tab==='memory';
    const samples=profile?.samples??observed.get(row.run_id)??[];
    const points=repeated?peers.slice().reverse().map((r,i)=>[i+1,runTiming(r).runMs]):
      samples.filter(p=>!memory||p[2]!=null).map(([us,done,kib])=>[us/1e6,memory?kib/1024:done]);
    segment(['progress','memory','repeat'],tab);
    const missing=!points.length;
    for(const key of ['plot','gridlines','reading'])node(key).hidden=missing;
    node('missing').hidden=!missing;
    write('missing',tr(repeated?'pfUnmatched':!memory&&active(row)?'pfPoll':'pfMissing'));
    chart=[];for(const key of ['svg','gridlines','ticks'])node(key).replaceChildren();
    if(missing)return;
    const color=memory?'var(--purple)':repeated?'var(--green)':'var(--pin)';
    node('chart').style.setProperty('--ink',color);
    const yMax=tab==='progress'?row.total_requests:Math.max(...points.map(p=>p[1]));
    const first=points[0][0],span=points.at(-1)[0]-first;
    chart=points.map(([x,y])=>({x,y,left:span?100*(x-first)/span:50,top:100*(1-y/yMax)}));
    const compact=new Intl.NumberFormat(numberLocale(s.lang),{notation:'compact',maximumFractionDigits:1});
    for(let i=0;i<=4;i++){
      const tick=el('div');tick.append(el('bdi',compact.format(yMax*(4-i)/4)));node('gridlines').append(tick);
    }
    const labels=repeated?Math.min(points.length,5):span?5:1;
    const precise=new Intl.NumberFormat(numberLocale(s.lang),{maximumFractionDigits:span<.01?5:3});
    for(let i=0;i<labels;i++){
      const tick=labels===1?first:first+span*i/(labels-1);
      const x=repeated?Math.round(tick):tick;
      const caption=el('bdi',repeated?'#'+fmt(x):precise.format(x));
      caption.style.left=(labels===1?50:100*(x-first)/span)+'%';
      node('ticks').append(caption);
    }
    // Straight segments connect real samples only. No inferred trajectory or persisted history.
    const svg=node('svg'),defs=graphic('defs',{}),gradient=graphic('linearGradient',{id:'pf-fill',x1:0,x2:0,y1:0,y2:1});
    for(const [offset,opacity] of [[0,.23],[1,.02]])gradient.append(graphic('stop',{offset,'stop-color':color,'stop-opacity':opacity}));
    defs.append(gradient);svg.append(defs);
    const path=chart.map(({left,top},i)=>(i?'L':'M')+left*9+' '+top*2.4).join(' ');
    if(chart.length>1)svg.append(graphic('path',{d:path+' L900 240 L0 240 Z',fill:'url(#pf-fill)'}),
      graphic('path',{d:path,stroke:color,fill:'none','stroke-width':2.7,'stroke-linejoin':'round','vector-effect':'non-scaling-stroke'}));
    const marks=node('markers');marks.replaceChildren();
    if(chart.length<42)for(const p of chart){
      const dot=el('i');dot.style.left=p.left+'%';dot.style.top=p.top+'%';marks.append(dot);
    }
    const cursor=node('cursor');cursor.max=String(chart.length-1);cursor.disabled=chart.length===1;
    cursor.setAttribute('aria-label',tr('pfSeek'));
    write('axis',tr(repeated?'pfSeries':memory?'pfRSS':profile?'pfMeasured':'pfObserved'));
    showSample(chart.length-1);
  }
  node('cursor').addEventListener('input',e=>showSample(+e.target.value));
  function scrub(e){
    if(!chart.length||e.pointerType==='touch'&&e.type==='pointermove'&&!e.buttons)return;
    const rect=node('plot').getBoundingClientRect(),x=100*(e.clientX-rect.left)/rect.width;
    let nearest=0;
    for(let i=1;i<chart.length;i++)if(Math.abs(x-chart[i].left)<Math.abs(x-chart[nearest].left))nearest=i;
    showSample(nearest);
  }
  for(const name of ['pointermove','pointerup'])node('cursor').addEventListener(name,scrub);
  function compare(row,peers){
    const isRate=measure==='throughput';
    segment(['duration','throughput'],measure);
    const sets=[],seen=new Set();
    for(const r of s.runs){
      if(seen.has(r.run_id)||r.status!=='completed')continue;
      const rows=groupPeers(r,s.runs);
      if(!rows.length)continue;
      rows.forEach(x=>seen.add(x.run_id));
      const stats=summarize(rows);
      sets.push({r,rows,value:isRate?stats.medianRate:stats.medianMs});
    }
    sets.sort((a,b)=>a.r.total_requests-b.r.total_requests);
    const max=Math.max(...sets.map(g=>g.value));
    write('groups',sets.length?'':tr('pfUnmatched'));
    for(const {r,rows,value} of sets){
      const description=el('span',undefined,'pf-description');
      const count=fmt(r.total_requests)+' '+tr('pfVisits');
      const duplicate=sets.some(g=>g.r!==r&&g.r.total_requests===r.total_requests);
      description.append(el('strong',count),el('span',fmt(rows.length)+' '+tr('pfRuns')+(duplicate?' · '+tag(r):''),'muted'));
      const strip=el('span',undefined,'pf-track'),bar=el('i');
      bar.style.width=(100*value/max)+'%';strip.append(bar);
      const amount=el('bdi',isRate?rate(value)+' '+tr('pfRps'):ms(value));
      choose('groups',[description,strip,amount],r,rows.some(x=>x.run_id===row.run_id));
      node('groups').lastChild.title=r.scenario_name+' · '+r.execution_build;
    }
    const stats=summarize(peers);
    write('peer-label',fmt(peers.length)+' '+tr('pfRuns'));
    fields('stats',[['pfMedian',ms(stats.medianMs)],['P95',ms(stats.p95Ms)],['pfMin',ms(stats.minMs)],['pfMax',ms(stats.maxMs)]]);
    write('peers',peers.length?'':tr('pfUnmatched'));
    for(const p of peers){
      const t=runTiming(p);
      choose('peers',[el('bdi',tag(p)),el('span',tr('pfWait')+' · '+ms(t.queueMs),'muted'),el('bdi',ms(t.runMs)),
        el('bdi',rate(t.visitsPerSecond)+' '+tr('pfRps'))],p,p.run_id===row.run_id);
    }
  }
  function queue(row){
    node('queue').hidden=offline;
    if(offline)return;
    const pending=s.runs.filter(active);
    write('concurrency',pending.length?tr('pfActive'):tr('pfIdle'));
    fields('load',[['pfWorkers',fmt(pending.filter(r=>r.status==='running').length)+' / '+fmt(s.config.max_workers)],
      ['pfPending',fmt(pending.length)+' / '+fmt(s.config.max_pending)],['pfStored',fmt(s.runs.length)+' / '+fmt(s.config.max_retained)]]);
    node('jobs').replaceChildren();
    for(const p of pending.slice().reverse()){
      choose('jobs',[el('bdi',tag(p)),el('span',label(p)),el('bdi',fmt(p.processed_requests)+' / '+fmt(p.total_requests))],
        p,p.run_id===row?.run_id);
    }
  }
  function summary(row,profile,peers){
    const times=runTiming(row);
    write('speed',rate(times.visitsPerSecond));
    write('status',label(row));node('status').dataset.status=row.status;
    write('count',fmt(row.processed_requests)+' / '+fmt(row.total_requests));
    const meter=node('meter');meter.max=row.total_requests;meter.value=row.processed_requests;
    meter.setAttribute('aria-label',tr('pfProgress'));
    fields('metrics',[['pfWait',ms(times.queueMs)],['pfTime',ms(times.runMs)],['pfCars',fmt(row.fleet_size)],
      ['pfPeak',mib(profile?.peak_rss_kib)],['pfCpu',ms(profile?.cpu_ms)]]);
    const error=row.error_code==='memory_budget_exceeded'?'pfRssError':row.error_code==='time_budget_exceeded'?'pfTimeError':null;
    write('source',error?tr(error):row.error_code||tr(profile?'pfPerf':'pfDb'));
    write('scope',tr(active(row)?'pfNoRate':row.status!=='completed'?'pfPartial':row.benchmark?'pfPaired':'pfScope'));
    write('note',tr('pfLegend'));
    node('cancel').hidden=offline||!active(row);node('proof').hidden=offline||row.status!=='completed';
    node('cancel').disabled=s.busy||row.cancellation_requested||stale();
    plot(row,profile,peers);compare(row,peers);
  }
  function setupInfo(row,profile){
    node('export').disabled=!profile;
    write('help',tr(offline?'pfOffline':'pfHelp'));
    node('info').hidden=!row;
    const build=row?.execution_build??row?.submitted_build??s.config.build;
    const env=profile?[profile.platform,profile.arch,profile.debug_assertions?'debug':'release'].join(' · '):dash;
    fields('info',row?[
      ['pfBuild',build],['pfDevice',env],['pfElapsed',profile?ms(profile.elapsed_us/1000):dash],
      ['pfTimer',profile?fmt(profile.time_limit_s)+' '+tr('pfSec'):dash],
      ['pfCap',!profile?dash:profile.rss_limit_mib==null?tr('pfUnset'):fmt(profile.rss_limit_mib)+' MiB'],
      ['seed',fmt(row.seed)]]:[]);
  }
  function render(){
    if(s.view!=='performance'||!s.config)return;
    const row=current(),profile=validProfile(row),state=series.state();
    node('new').hidden=node('import').hidden=offline;
    node('new').disabled=!!state||!available();
    node('queue-hint').hidden=offline||!!state||!!available();
    node('tabs').setAttribute('aria-label',tr('pfSeek'));
    node('measure').setAttribute('aria-label',tr('pfConditions'));
    node('stale').hidden=!stale();write('stale',tr('stale'));
    node('empty').hidden=!!row;
    node('picker').hidden=node('ready').hidden=!row;
    node('series').hidden=!state;
    if(state){
      const failed=state.phase==='failed',uncertain=state.phase==='uncertain';
      write('step',fmt(state.done)+' / '+fmt(state.count)+' · '+tr(failed?'pfHalt':uncertain?'pfLost':'pfStopHint'));
      write('stop',tr(failed?'pfClose':'pfStop'));node('retry').hidden=!uncertain;node('retry').disabled=!available();
    }
    write('feedback',notice?tr(notice)+(notice==='pfImported'?' · '+fmt(profiles.size):''):'');
    node('feedback').classList.toggle('pf-error',notice==='pfFailed');
    if(node('dialog').open)review();
    const signature=()=>JSON.stringify([s.lang,s.selected,measure,tab,profileRevision,stale(),s.busy,s.runs]);
    if(cache===signature())return;
    const prior=document.activeElement?.dataset.pick,container=document.activeElement?.parentElement?.id;
    const run=node('run');
    run.replaceChildren(...s.runs.map(r=>new Option(fmt(r.total_requests)+' · '+label(r)+' · '+tag(r),r.run_id)));
    queue(row);setupInfo(row,profile);
    if(row){
      run.value=row.run_id;
      const peers=groupPeers(row,s.runs);
      if(focused!==row.run_id){
        focused=row.run_id;
        tab=profile||observed.has(focused)||!peers.length?'progress':'repeat';
      }
      summary(row,profile,peers);
    }
    if(prior&&container)Array.from($(container)?.children??[]).find(b=>b.dataset.pick===prior)?.focus({preventScroll:true});
    cache=signature();
  }
  function observe(rows){
    const time=performance.now();
    const retained=new Set(rows.map(r=>r.run_id));
    for(const map of [profiles,observed])for(const id of map.keys())if(!retained.has(id))map.delete(id);
    for(const r of rows){
      let samples=observed.get(r.run_id);
      if(!samples&&r.status!=='running')continue;
      if(!samples){samples=[];samples.origin=time;observed.set(r.run_id,samples);}
      const last=samples.at(-1);
      if(last&&((!active(r)&&last[1]===r.processed_requests)||last[1]>r.processed_requests))continue;
      const us=Math.round((time-samples.origin)*1000);
      if((last&&last[0]>=us)||samples.finished)continue;
      samples.push([us,r.processed_requests,null]);samples.finished=!active(r);
      if(samples.length>256)samples.splice(1,1);
      profileRevision++;
    }
    series.observe(rows);
  }
  function review(){
    const size=+node('size').value,count=+node('rounds').value,space=s.config.max_retained-s.runs.length;
    let plan=null;
    if(base){
      problem='';
      try{plan=makeLoad(base,s.config,size);}catch{problem='pfInvalid';}
    }
    if(count>1&&(!s.config.build||/^(?:unknown|unversioned(?:-local-build)?)$/i.test(s.config.build.trim())))problem='pfUnversioned';
    fields('plan',[['pfCars',fmt(scales.get(size))],['seed',fmt(42)],['pfTotal',fmt(size*count)],['pfSpace',fmt(space)]]);
    write('problem',tr(loading?'pfLoad':problem||(!available()||space<count?'pfBusy':'')));
    node('confirm').disabled=!plan||!available()||space<count||loading||!!problem;
    return node('confirm').disabled?null:{plan,size,count};
  }
  async function open(){
    if(!available()||series.state())return;
    const seq=++loadSeq;
    base=null;loading=true;problem='';
    const size=node('size');
    size.replaceChildren(...[...scales].map(([n])=>new Option(fmt(n),String(n))));
    size.value='10000';node('rounds').value='1';
    node('close').setAttribute('aria-label',tr('pfClose'));
    node('dialog').showModal();review();
    try{
      const preset=await request('/presets/million-requests');
      if(seq!==loadSeq)return;
      base=preset;
    }catch{if(seq===loadSeq)problem='pfInvalid';}
    if(seq===loadSeq){loading=false;review();}
  }
  function leave(){
    ++loadSeq;++importSeq;series.stop();base=null;problem='';loading=false;
    if(node('dialog').open)node('dialog').close();
    node('files').value='';
  }
  function reset(){
    leave();sending=false;focused=null;cache='';notice='';measure='duration';tab='progress';chart=[];
    observed.clear();profiles.clear();
    for(const id of ['info','step','run','load','status','speed','scope','axis','point','svg','gridlines','markers','ticks',
      'count','metrics','source','groups','peers','stats','peer-label','jobs','feedback','plan','problem','size'])node(id).replaceChildren();
    node('meter').value=0;node('meter').max=1;node('cursor').removeAttribute('aria-valuetext');
    node('cursor').max='1';node('cursor').value='0';node('export').disabled=true;
    node('markers').removeAttribute('style');
    for(const id of ['ready','picker','series'])node(id).hidden=true;
  }
  node('run').addEventListener('change',e=>select(e.target.value));
  for(const id of ['progress','memory','repeat'])node(id).addEventListener('click',()=>{tab=id;render();});
  for(const id of ['duration','throughput'])node(id).addEventListener('click',()=>{measure=id;render();});
  node('new').addEventListener('click',open);
  node('dialog').addEventListener('close',()=>{if(!node('dialog').open){loadSeq++;base=null;}});
  node('close').addEventListener('click',()=>node('dialog').close());
  for(const id of ['size','rounds'])node(id).addEventListener('change',review);
  node('confirm').addEventListener('click',()=>{
    const reviewResult=review();if(!reviewResult||series.state()||!node('dialog').open)return;
    node('dialog').close();
    const {plan,size,count}=reviewResult;
    series.start(plan,size,count,s.config.build);
  });
  node('stop').addEventListener('click',series.stop);node('retry').addEventListener('click',series.retry);
  node('cancel').addEventListener('click',()=>{if(!offline&&active(current()))void cancelRun();});
  node('proof').addEventListener('click',()=>{if(!offline&&current()?.status==='completed')showReport();});
  node('import').addEventListener('click',()=>{if(!offline)node('files').click();});
  node('files').addEventListener('change',async e=>{
    if(offline)return;
    const seq=++importSeq,files=[...e.target.files];e.target.value='';
    if(!files.length)return;
    try{
      if(files.length>MAX_PROFILE_COUNT||files.reduce((n,f)=>n+f.size,0)>MAX_PROFILE_TOTAL_BYTES)throw Error();
      const texts=await Promise.all(files.map(async f=>new TextDecoder('utf-8',{fatal:true}).decode(await f.arrayBuffer())));
      if(seq!==importSeq)return;
      const imports=parseProfiles(texts,s.runs);
      for(const [id,p] of imports)profiles.set(id,p);
      notice='pfImported';profileRevision++;
      if(imports.has(s.selected))tab='progress';
    }catch{if(seq!==importSeq)return;notice='pfFailed';}
    render();
  });
  node('export').addEventListener('click',()=>{
    const receipt=validProfile(current());if(!receipt)return;
    const url=URL.createObjectURL(new Blob([JSON.stringify(receipt)],{type:'application/json'}));
    const a=el('a');a.href=url;a.download='lab-profile-'+receipt.run_id+'.json';
    document.body.append(a);a.click();a.remove();setTimeout(()=>URL.revokeObjectURL(url),30000);
  });
  return {render,observe,leave,reset};
}
