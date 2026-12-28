import {numberLocale} from './locales.js';
// UI-04. Values, intervals and valuations come from the recorded Rust comparison.
import {readExperiment} from './experiment-data.js';

export const experimentEN={
  xpAcross:'Sensitivity to conditions',xpAcrossHint:'Dots mark the mean difference. Lines show 95% intervals on one scale. The vertical line marks zero.',
  xpLevels:'Policy levels are percentages. Differences use percentage points.',
  xpTitle:'Experiment Lab',xpShort:'Tests',xpSubtitle:'Paired simulations',xpRun:'Recorded comparison',
  xpNew:'Set up comparison',xpOpen:'Explore results',xpMetric:'Select an outcome',xpArms:'Test conditions',
  xpBase:'Base case',xpDemand:'Demand',xpTraffic:'Travel time',xpPairs:'pairs',xpFleet:'vehicles',xpRequests:'requests per run',
  xpCompare:'Policy averages',xpSelected:'Inspect seed',xpBasis:'Per run',xpDelta:'Difference',xpMean:'Mean difference',
  xpBaseline:'Greedy nearest ETA',xpSpector:'Spector',xpService:'Service outcomes',xpExplore:'Select a metric to inspect each pair',
  xpEconomics:'Market economics',xpDesign:'Experiment design',xpIdentifiers:'Run details',xpCosts:'Cost assumptions',
  xpBusy:'Busy time',xpTrips:'Completed rides',xpRate:'Completion rate',xpCancel:'Passenger cancellations',
  xpNoSupply:'No eligible vehicle',xpKm:'Empty distance',xpAssigned:'Assigned',xpOffered:'Offers',
  xpP95:'Pickup P95',xpP95Hybrid:'Pickup P95 covers riders who boarded.',xpP95Coarse:'Pickup P95 covers assigned trips.',
  xpMissing:'A pair contributes only when both sides have a value. A dash means unavailable.',
  xpCombo:'Combined contribution',xpPolicy:'Spector minus greedy nearest ETA',xpCI:'95% interval',
  xpHigher:'Higher',xpLower:'Lower',xpEqual:'Equal',xpFlat:'All pairs tied',xpOverlap:'Includes zero',xpAbove:'Above zero',xpBelow:'Below zero',
  xpInsufficient:'Too few pairs',xpAbsent:'No comparable pairs',xpRange:'Paired differences by seed',
  xpUnit:'rides',xpSec:'sec',xpPp:'pp',xpMoney:'SAR',xpOfferUnit:'requests',xpCancelUnit:'cancellations',xpKmUnit:'km',
  xpChartTip:'Select a bar to inspect a seed. Positive values mean Spector recorded more.',
  xpCaution:'Shorter pickup times, fewer cancellations and less empty travel are preferable. Busy time alone does not measure service quality.',
  xpFinancial:'Contribution is net fare revenue less modeled fleet and platform costs. It excludes VAT and unmodeled expenses.',
  xpCostNote:'Cost cases apply the selected percentage to the same four cost rates. Trips, fares and dispatch decisions stay fixed.',
  xpLow:'Low',xpStandard:'Base',xpHigh:'High',xpScenario:'Cost case',xpOutcome:'Metric',xpAudit:'Cost breakdown',
  xpNet:'Net fare revenue',xpRoad:'Distance cost',xpTime:'Busy time cost',xpFixed:'Fleet capacity cost',xpFees:'Platform cost',
  xpSupplier:'Fleet contribution',xpPlatform:'Platform contribution',xpBaseRates:'Illustrative base rates in SAR',
  xpRates:['per km','per busy hour','per fleet hour','per completed ride'],
  xpMethod:'Each seed supplies the same requests to both policies. Demand and travel time tests change one factor at a time. Intervals use paired differences across seeds and a two-sided Student t distribution. They are exploratory and unadjusted for multiple comparisons.',
  xpLimits:'The reference assigns the nearest eligible vehicle by estimated pickup time. No operator policy or field results are included.',
  xpHistoric:'This earlier record contains service statistics only. Additional paired outcomes require a new experiment.',
  xpNoCosts:'This experiment has no commercial plan. Run a new comparison with economics enabled to measure modeled costs.',
  xpHybrid:'Hybrid fleet',xpCoarse:'Fast comparison',xpAssumed:'Assumed travel times',xpPinned:'Pinned road graph',
  xpBuild:'Worker build',xpHash:'Experiment SHA-256',xpWork:'Workload SHA-256',xpReport:'Pair report SHA-256',xpSource:'Scenario SHA-256',
  xpEmpty:'No paired comparisons yet',xpHelp:'Set up a paired benchmark in Scenario Studio. Review the workload before confirming.',
  xpWaiting:'Comparison in progress',xpWait:'All pairs must finish before results are available.',
  xpInvalid:'Comparison unavailable',xpMismatch:'The report failed the consistency checks. Review the original run before using these results.',
  xpUnsupported:'This service does not support new paired comparisons.',xpStale:'Showing last verified result',
};
export const experimentAR={
  xpAcross:'تأثير ظروف التشغيل',xpAcrossHint:'تعرض النقاط متوسط الفرق والخطوط فواصل الثقة ٩٥٪ على مقياس موحّد. يشير الخط العمودي إلى الصفر.',
  xpLevels:'قيم السياستين بالنسب المئوية والفروق بالنقاط المئوية.',
  xpTitle:'مختبر التجارب',xpShort:'تجارب',xpSubtitle:'محاكاة مقترنة',xpRun:'المقارنة المسجلة',
  xpNew:'إعداد مقارنة',xpOpen:'استكشاف النتائج',xpMetric:'اختر مؤشراً',xpArms:'ظروف الاختبار',
  xpBase:'الأساس',xpDemand:'الطلب',xpTraffic:'زمن التنقل',xpPairs:'أزواج',xpFleet:'مركبة',xpRequests:'طلب لكل تشغيل',
  xpCompare:'متوسطات السياستين',xpSelected:'فحص البذرة',xpBasis:'لكل تشغيل',xpDelta:'الفرق',xpMean:'متوسط الفرق',
  xpBaseline:'الأقرب زمنياً',xpSpector:'سبيكتور',xpService:'مؤشرات الخدمة',xpExplore:'اختر مؤشراً لفحص كل زوج',
  xpEconomics:'اقتصاديات السوق',xpDesign:'تصميم التجربة',xpIdentifiers:'تفاصيل التشغيل',xpCosts:'افتراضات التكلفة',
  xpBusy:'وقت الانشغال',xpTrips:'الرحلات المكتملة',xpRate:'نسبة الإكمال',xpCancel:'إلغاءات الركاب',
  xpNoSupply:'لا توجد مركبة مؤهلة',xpKm:'المسافة الفارغة',xpAssigned:'الطلبات المسندة',xpOffered:'العروض',
  xpP95:'المئين ٩٥ لزمن الوصول',xpP95Hybrid:'يقتصر المئين ٩٥ على من ركبوا السيارة.',xpP95Coarse:'يُحسب المئين ٩٥ للطلبات المسندة.',
  xpMissing:'يُحتسب الزوج عند توافر القيمتين فقط. تشير الشرطة إلى غياب القيمة.',
  xpCombo:'هامش المساهمة المجمّع',xpPolicy:'سبيكتور ناقص سياسة الأقرب زمنياً',xpCI:'فاصل الثقة ٩٥٪',
  xpHigher:'أعلى',xpLower:'أقل',xpEqual:'متساوٍ',xpFlat:'تعادل في كل الأزواج',xpOverlap:'يشمل الصفر',xpAbove:'فوق الصفر',xpBelow:'تحت الصفر',
  xpInsufficient:'أزواج غير كافية',xpAbsent:'لا توجد أزواج قابلة للمقارنة',xpRange:'الفروق المقترنة حسب البذرة',
  xpUnit:'رحلة',xpSec:'ثانية',xpPp:'نقطة مئوية',xpMoney:'ر.س',xpOfferUnit:'طلب',xpCancelUnit:'إلغاء',xpKmUnit:'كم',
  xpChartTip:'اختر عموداً لفحص البذرة. تعني القيمة الموجبة أن قيمة سبيكتور أعلى.',
  xpCaution:'يُفضّل تقليل زمن الوصول والإلغاءات والمسافات الفارغة. لا يكفي وقت الانشغال وحده لقياس جودة الخدمة.',
  xpFinancial:'هامش المساهمة هو صافي إيرادات الرحلات بعد خصم تكاليف الأسطول والمنصة المقدّرة. لا يشمل ضريبة القيمة المضافة أو النفقات غير المدرجة.',
  xpCostNote:'تُطبق النسبة على بنود التكلفة الأربعة مع ثبات الرحلات والأجور وقرارات الإسناد.',
  xpLow:'منخفضة',xpStandard:'أساسية',xpHigh:'مرتفعة',xpScenario:'التكلفة',xpOutcome:'المؤشر',xpAudit:'تفصيل التكاليف',
  xpNet:'صافي إيرادات الرحلات',xpRoad:'تكلفة المسافة',xpTime:'تكلفة وقت الانشغال',xpFixed:'تكلفة سعة الأسطول',xpFees:'تكلفة المنصة',
  xpSupplier:'هامش مساهمة الأسطول',xpPlatform:'هامش مساهمة المنصة',xpBaseRates:'أسعار أساسية افتراضية بالريال',
  xpRates:['لكل كم','لكل ساعة انشغال','لكل ساعة أسطول','لكل رحلة مكتملة'],
  xpMethod:'تستخدم السياستان الطلبات نفسها لكل بذرة. يتغير عامل واحد في كل اختبار للطلب أو زمن التنقل. تُحسب فواصل الثقة من الفروق المقترنة باستخدام توزيع ستودنت ثنائي الطرف. النتائج استكشافية دون تصحيح لتعدد المقارنات.',
  xpLimits:'تختار السياسة المرجعية أقرب مركبة مؤهلة بحسب زمن الوصول المتوقع. لا تشمل هذه النتائج سياسة مشغّل فعلي أو بيانات ميدانية.',
  xpHistoric:'يتضمن هذا السجل السابق إحصاءات الخدمة فقط. تتطلب المؤشرات الإضافية تجربة جديدة.',
  xpNoCosts:'لا تتضمن التجربة خطة اقتصادية. فعّل احتساب التكاليف في مقارنة جديدة.',
  xpHybrid:'أسطول هجين',xpCoarse:'مقارنة سريعة',xpAssumed:'أزمنة تنقل مفترضة',xpPinned:'شبكة طرق مثبّتة',
  xpBuild:'إصدار المحرك',xpHash:'بصمة التجربة SHA-256',xpWork:'بصمة الطلبات SHA-256',xpReport:'بصمة تقرير الزوج SHA-256',xpSource:'بصمة السيناريو SHA-256',
  xpEmpty:'لا توجد مقارنات مقترنة بعد',xpHelp:'أعدّ اختباراً مقترناً في استوديو السيناريوهات وراجع حجم العمل قبل التأكيد.',
  xpWaiting:'المقارنة قيد التنفيذ',xpWait:'تظهر النتائج بعد اكتمال جميع الأزواج.',
  xpInvalid:'المقارنة غير متاحة',xpMismatch:'تعذّر التحقق من اتساق التقرير. راجع التجربة الأصلية قبل استخدام النتائج.',
  xpUnsupported:'هذه الخدمة لا تدعم إعداد مقارنات جديدة.',xpStale:'تُعرض آخر نتيجة تم التحقق منها',
};
const cases=['combined_low_halalas','combined_base_halalas','combined_high_halalas'];
const caseKeys=['xpLow','xpStandard','xpHigh'];
const services=['completed','completed_bps','passenger_cancelled','no_supply','p95_pickup_seconds','empty_meters','offered_or_assigned','busy_bps'];
const labels=['xpTrips','xpRate','xpCancel','xpNoSupply','xpP95','xpKm','xpOffered','xpBusy'];
const units=['xpUnit','xpPp','xpCancelUnit','xpOfferUnit','xpSec','xpKmUnit','xpOfferUnit','xpPp'];
const pressed=(b,v)=>b.setAttribute('aria-pressed',String(v));
const hint=(b,v)=>{b.setAttribute('aria-label',v);b.title=v;};
const divider=id=>id.endsWith('_bps')||cases.includes(id)?100:id==='empty_meters'?1000:1;
const both=(lo,hi)=>lo!==null&&hi!==null;

export function createExperiment({s,$,tr,el,text,fmt,select,showStudio,showReport,retry,failed}){
  let detail=null,data=null,lang=null,arm=0,cost=1,chosen='completed',seed=0;
  const variant=()=>data.arms[arm];
  const metric=()=>variant().metrics[chosen==='combined'?cases[cost]:chosen];
  const charged=()=>!!variant().metrics[cases[1]];
  const unit=id=>tr(cases.includes(id)?'xpMoney':units[services.indexOf(id)]);
  const label=id=>tr(cases.includes(id)?'xpCombo':id==='offered_or_assigned'&&!data.hybrid?'xpAssigned':labels[services.indexOf(id)]);
  const armLabel=key=>key==='base'?tr('xpBase'):tr(key==='demand'?'xpDemand':'xpTraffic')+' +'+fmt((detail.benchmark[key+'_bps']-10000)/100)+'%';
  const pct=i=>[detail.commercial.low_cost_bps,10000,detail.commercial.high_cost_bps][i]/100;
  const formats=new Map();
  function number(v,id,sign=false,short=false){
    if(v===null)return '—';
    const value=v/divider(id),cash=cases.includes(id);
    const min=cash&&!short?2:0;
    const max=short?(v!==0&&Math.abs(value)<.01?6:2):Math.abs(value)>0&&Math.abs(value)<.01?(cash?5:6):cash?2:3;
    const key=[s.lang,min,max,sign].join('-');
    if(!formats.has(key))formats.set(key,new Intl.NumberFormat(numberLocale(s.lang),{
      maximumFractionDigits:max,minimumFractionDigits:min,signDisplay:sign?'exceptZero':'auto'}));
    return formats.get(key).format(value);
  }
  function interval(m){
    if(!both(m.lo,m.hi))return '—';
    return number(m.lo,m.id)+' … '+number(m.hi,m.id);
  }
  function direction(m){
    if(!m.n)return 'xpAbsent';
    if(!both(m.lo,m.hi))return 'xpInsufficient';
    if(m.tied===m.n)return 'xpFlat';
    return m.lo>0?'xpAbove':m.hi<0?'xpBelow':'xpOverlap';
  }
  function tone(id,v){
    if(v===null||v===0||id==='busy_bps'||id==='offered_or_assigned')return '';
    const lower=['passenger_cancelled','p95_pickup_seconds','empty_meters','no_supply'].includes(id);
    return (v<0)===lower?'good':'loss';
  }
  function button(t,action){
    const b=el('button',t);b.type='button';b.addEventListener('click',action);return b;
  }
  function fact(list,title,v,cls){
    const row=el('div',undefined,cls);
    const val=el('dd');val.append(el('bdi',v));row.append(el('dt',title),val);list.append(row);
  }
  const pair=()=>detail.report.variants[arm].pairs[seed];
  function build(){
    const ids=services.filter(id=>variant().metrics[id]);
    if(charged())ids.unshift('combined');
    $('xp-metric').replaceChildren(...ids.map(id=>new Option(label(id==='combined'?cases[cost]:id),id)));
    $('xp-seed').replaceChildren(...variant().metrics.completed.pairs.map(p=>new Option(fmt(p.seed),String(p.seed))));
    $('xp-arms').replaceChildren(...data.arms.map((a,i)=>{
      const b=button(armLabel(a.arm),()=>{arm=i;paint();});
      b.dataset.arm=a.arm;return b;
    }));
    $('xp-arms').setAttribute('aria-label',tr('xpArms'));
    $('xp-bars').setAttribute('aria-label',tr('xpRange'));
    $('xp-costs').setAttribute('aria-label',tr('xpCosts'));
    $('xp-costs').replaceChildren();
    $('xp-market').hidden=!charged();
    if(charged()){
      caseKeys.forEach((key,i)=>{
        const b=button(tr(key)+' '+fmt(pct(i))+'%',()=>{cost=i;chosen='combined';paint();});
        b.dataset.case=String(i);$('xp-costs').append(b);
      });
      text('xp-cost-note',tr('xpCostNote')+' '+tr('xpFinancial'));
    }
    text('xp-method',[tr(data.hybrid?'xpHybrid':'xpCoarse'),tr(detail.scenario.routes.kind==='assumed'?'xpAssumed':'xpPinned'),
      tr('xpMethod'),tr('xpLimits')].join(' · '));
    $('xp-legacy').hidden=charged();
    text('xp-legacy',charged()?'':tr(!data.commercial?'xpNoCosts':'xpHistoric'));
  }
  function levels(n,id){
    return number(n,id)+(n!==null&&id.endsWith('_bps')?'%':'');
  }
  // A shared, zero-centred scale keeps separate one-factor trials comparable.
  // The original confidence bounds are shown alongside the visual marks.
  function effects(id){
    const block=$('xp-intervals'),host=$('xp-effect');
    host.replaceChildren();block.hidden=data.arms.length<2;
    if(block.hidden)return;
    const series=data.arms.map(v=>v.metrics[id]);
    const max=Math.max(...series.flatMap(m=>[m.lo,m.hi,m.delta].map(v=>Math.abs(v??0))))||1;
    const pos=x=>50+46*x/max;
    text('xp-across-label',label(id)+' · '+unit(id)+(cases.includes(id)?' · '+fmt(pct(cost))+'%':''));
    for(const [i,m] of series.entries()){
      const b=button(undefined,()=>{
        arm=i;paint();$('xp-effect').children[i].focus({preventScroll:true});
      });
      const track=el('span',undefined,'xp-track');
      track.setAttribute('aria-hidden','true');
      if(both(m.lo,m.hi)){
        const range=el('span');
        range.style.left=pos(m.lo)+'%';range.style.width=(pos(m.hi)-pos(m.lo))+'%';track.append(range);
      }
      if(m.delta!==null){
        const point=el('i');point.style.left=pos(m.delta)+'%';track.append(point);
      }
      const value=el('bdi',number(m.delta,id,true)),bounds=el('bdi',interval(m),'muted');
      bounds.dir='ltr';
      const name=armLabel(data.arms[i].arm);
      b.append(el('span',name),track,value,bounds);
      b.title=[name,fmt(m.n)+' '+tr('xpPairs'),tr('xpMean'),value.textContent,tr('xpCI'),bounds.textContent].join(' · ');
      b.setAttribute('aria-description',fmt(m.n)+' '+tr('xpPairs')+' · '+tr('xpMean')+' · '+tr('xpCI'));
      pressed(b,arm===i);host.append(b);
    }
  }
  function chart(m){
    const limit=Math.max(0,...m.pairs.map(p=>Math.abs(p.delta??0)));
    const step=10**Math.floor(Math.log10(limit||1));
    const ceiling=([1,1.25,1.5,2,2.5,3,4,5,6,8,10].find(n=>n*step>=limit)??10)*step;
    const axis=$('xp-axis'),bars=$('xp-bars');
    axis.replaceChildren();bars.replaceChildren();
    const ticks=limit?[1,.5,0,-.5,-1]:[0];
    for(const k of ticks){
      const row=el('div',undefined,k===0?'zero':'');
      row.style.top=(50-46*k)+'%';
      row.append(el('span',number(k*ceiling,m.id,false,true)),el('i'));axis.append(row);
    }
    for(const [i,p] of m.pairs.entries()){
      const b=button(undefined,()=>{seed=i;inspect();}),v=p.delta;
      const title=tr('seed')+' '+fmt(p.seed)+' · '+number(v,m.id,true)+' '+unit(m.id);
      b.dataset.sign=v===null?'missing':v===0?'tie':v>0?'pos':'neg';
      hint(b,title);
      const bar=el('i',v===null?'—':undefined,tone(m.id,v));
      if(v!==null&&v!==0)bar.style.height=Math.abs(v)/ceiling*46+'%';
      b.append(bar,el('span',fmt(p.seed).length<=4?fmt(p.seed):'·'));
      bars.append(b);
    }
    bars.onkeydown=e=>{
      if(!['ArrowLeft','ArrowRight','Home','End'].includes(e.key))return;
      e.preventDefault();
      const index=Array.from(bars.children).indexOf(e.target),last=m.pairs.length-1;
      const move=e.key==='ArrowRight'?1:-1;
      seed=e.key==='Home'?0:e.key==='End'?last:Math.min(last,Math.max(0,index+move));
      inspect();bars.children[seed].focus();
    };
    const count=v=>m.pairs.filter(p=>p.delta!==null&&Math.sign(p.delta)===v).length;
    $('xp-breakdown').replaceChildren(...[1,0,-1].map((v,i)=>{
      const d=el('div');d.append(el('strong',fmt(count(v))),el('span',tr(['xpHigher','xpEqual','xpLower'][i])));return d;
    }));
  }
  function table(host,rows,financial){
    const node=el('table'),h=el('thead'),line=el('tr'),body=el('tbody');
    const fields=[financial?'xpScenario':'xpOutcome','xpBaseline','xpSpector','xpMean','xpCI'];
    for(const k of fields){const cell=el('th',tr(k));cell.scope='col';line.append(cell);}
    h.append(line);
    for(const [i,m] of rows.entries()){
      const r=el('tr'),c=el('th'),title=financial?tr(caseKeys[i])+' · '+fmt(pct(i))+'%':label(m.id);
      c.scope='row';
      const b=button(undefined,()=>{
        if(financial)cost=i;
        chosen=financial?'combined':m.id;
        paint();
        $('xp-metric').focus({preventScroll:true});
        $('xp-plot').closest('section').scrollIntoView({block:'center'});
      });
      b.dataset.metric=m.id;
      pressed(b,m.id===metric().id);
      b.append(el('span',title));
      if(financial||['empty_meters','p95_pickup_seconds'].includes(m.id))b.append(el('small',unit(m.id)));
      c.append(b);r.append(c);
      for(const [j,val] of [number(m.baseline,m.id),number(m.spector,m.id),number(m.delta,m.id,true),interval(m)].entries()){
        const cell=el('td'),v=el('bdi',val);if(j===3)v.dir='ltr';
        if(m.id.endsWith('_bps')&&val!=='—')v.textContent+=j<2?'%':' '+unit(m.id);
        if(j===2)v.className=tone(m.id,m.delta);
        cell.dataset.title=tr(fields[j+1]);cell.append(v);r.append(cell);
      }
      body.append(r);
    }
    node.append(h,body);node.setAttribute('aria-label',tr(financial?'xpEconomics':'xpService'));host.replaceChildren(node);
  }
  function audit(){
    const p=pair(),rows=el('table'),head=el('thead'),body=el('tbody'),h=el('tr');
    const fields=['xpMoney','xpBaseline','xpSpector','xpDelta'];
    fields.forEach(k=>{const th=el('th',tr(k));th.scope='col';h.append(th);});
    head.append(h);
    const a=p.commercial.baseline,b=p.commercial.spector;
    const items=[['xpNet',a.ledger.revenue.net_halalas,b.ledger.revenue.net_halalas]];
    for(const [title,id] of [['xpRoad','distance'],['xpTime','busy'],['xpFixed','fleet'],['xpFees','platform_cost'],
        ['xpSupplier','supplier_contribution'],['xpPlatform','platform_contribution'],['xpCombo','combined_contribution']]){
      items.push([title,a.cases[cost][id+'_halalas'],b.cases[cost][id+'_halalas']]);
    }
    for(const [title,v,w] of items){
      const row=el('tr'),th=el('th',tr(title));th.scope='row';row.append(th);
      [v,w,w-v].forEach((n,k)=>{
        const cell=el('td');cell.dataset.title=tr(fields[k+1]);
        cell.append(el('bdi',number(n,cases[cost],k===2)));row.append(cell);
      });body.append(row);
    }
    rows.append(head,body);$('xp-ledger').replaceChildren(rows);
    text('xp-audit-title',[tr('xpAudit'),tr('seed')+' '+fmt(p.seed),fmt(pct(cost))+'%'].join(' · '));
    const rates=['distance_per_km','busy_per_hour','fleet_per_hour','platform_per_completed'].map((id,i)=>
      fmt(detail.commercial[id+'_halalas']/100)+' '+tr('xpRates')[i]);
    text('xp-assumptions',[tr('xpBaseRates'),...rates].join(' · '));
  }
  function inspect(){
    const m=metric(),p=m.pairs[seed],current=pair();
    $('xp-seed').value=String(p.seed);
    Array.from($('xp-bars').children).forEach((b,i)=>{pressed(b,i===seed);b.tabIndex=i===seed?0:-1;});
    const list=$('xp-seed-facts');
    list.replaceChildren();
    fact(list,tr('xpBaseline'),levels(p.baseline,m.id));
    fact(list,tr('xpSpector'),levels(p.spector,m.id));
    fact(list,tr('xpDelta'),number(p.delta,m.id,true)+' '+unit(m.id),tone(m.id,p.delta));
    if(charged())audit();
    const hs=$('xp-hashes');hs.replaceChildren();
    for(const [k,v] of [['xpBuild',detail.execution_build],['xpHash',detail.report.experiment_sha256],
        ['xpSource',current.scenario_sha256],['xpWork',current.workload_sha256],['xpReport',current.report_sha256]]){
      fact(hs,tr(k),v);
    }
    text('xp-live',[armLabel(variant().arm),label(m.id),tr('xpMean'),number(m.delta,m.id,true),
      tr('seed'),fmt(p.seed),number(p.delta,m.id,true),unit(m.id)].join(' · '));
  }
  function paint(){
    const v=variant(),m=metric(),financial=cases.includes(m.id);
    $('xp-metric').value=chosen;
    Array.from($('xp-arms').children).forEach((b,i)=>pressed(b,arm===i));
    Array.from($('xp-costs').children).forEach((b,i)=>pressed(b,cost===i));
    text('xp-scope',fmt(detail.fleet_size)+' '+tr('xpFleet')+' · '+fmt(v.requests)+' '+tr('xpRequests'));
    text('xp-n',fmt(m.n)+(m.n===m.pairs.length?'':' / '+fmt(m.pairs.length))+' '+tr('xpPairs'));
    text('xp-value',number(m.delta,m.id,true));
    text('xp-unit',unit(m.id));
    text('xp-reference',tr('xpMean')+' · '+tr('xpPolicy')+(financial?' · '+tr(caseKeys[cost])+' '+fmt(pct(cost))+'%':''));
    $('xp-ci').replaceChildren(el('span',tr('xpCI')+'  '),el('bdi',interval(m)),el('span',' '+unit(m.id)));
    $('xp-ci').querySelector('bdi').dir='ltr';
    text('xp-signal',tr(direction(m)));
    const list=$('xp-means');list.replaceChildren();
    fact(list,tr('xpBaseline'),levels(m.baseline,m.id),'baseline');
    fact(list,tr('xpSpector'),levels(m.spector,m.id),'spector');
    text('xp-note',tr('xpChartTip')+' '+tr(financial?'xpFinancial':'xpCaution')+
      (m.id.endsWith('_bps')?' '+tr('xpLevels'):'')+(m.id==='p95_pickup_seconds'?' '+tr(data.hybrid?'xpP95Hybrid':'xpP95Coarse')+' '+tr('xpMissing'):''));
    chart(m);effects(m.id);
    table($('xp-outcomes'),services.map(id=>v.metrics[id]).filter(Boolean),false);
    if(charged())table($('xp-sensitivity'),cases.map(id=>v.metrics[id]),true);
    inspect();
  }
  function clear(){
    detail=null;data=null;lang=null;arm=seed=0;cost=1;chosen='completed';
    $('xp-audit').open=$('xp-provenance').open=false;
    $('xp-bars').onkeydown=null;
    for(const key of ['metric','seed','arms','axis','bars','effect','across-label','means','breakdown','seed-facts','costs','ledger','outcomes','sensitivity','hashes',
      'scope','n','value','unit','reference','ci','signal','note','cost-note','audit-title','assumptions','method','legacy','live']){
      $('xp-'+key).replaceChildren();
    }
    $('xp-ready').hidden=true;
  }
  function state(key,help,setup=false,again=false){
    if(detail||data)clear();
    $('xp-state').hidden=false;
    text('xp-message',tr(key));text('xp-hint',help?tr(help):'');
    $('xp-setup').hidden=!setup;$('xp-retry').hidden=!again;
  }
  function reset(){
    clear();$('xp-run').replaceChildren();$('xp-picker').hidden=$('xp-state').hidden=true;
    for(const key of ['message','hint','stale'])text('xp-'+key,'');
  }
  function render(){
    if(!s.config||s.view!=='experiment')return;
    const supported=s.config.benchmark?.available===true&&s.config.benchmark.version===1;
    const runs=s.runs.filter(r=>r.benchmark&&r.status==='completed');
    const selectRun=$('xp-run');
    $('xp-picker').hidden=!runs.length;
    $('xp-new').hidden=!supported||!runs.length;hint($('xp-new'),tr('xpNew'));
    $('xp-stale').hidden=$('connection').dataset.key!=='degraded';text('xp-stale',tr('xpStale'));
    const options=runs.map(r=>[r.scenario_name+' · '+r.run_id.slice(0,8),r.run_id]);
    if(options.length!==selectRun.length||options.some(([name,id],i)=>selectRun.options[i].text!==name||selectRun.options[i].value!==id)){
      selectRun.replaceChildren(...options.map(([name,id])=>new Option(name,id)));
    }
    if(!runs.length){
      const waiting=s.runs.some(r=>r.benchmark&&['queued','running'].includes(r.status));
      if(waiting)return state('xpWaiting','xpWait');
      return state('xpEmpty',supported?'xpHelp':'xpUnsupported',supported);
    }
    if(!runs.some(r=>r.run_id===s.selected)){
      state('loadingRun');select(runs[0].run_id);return;
    }
    if(selectRun.value!==s.selected)selectRun.value=s.selected;
    if(s.detail?.run_id!==s.selected){
      const fail=failed()===s.selected;
      return state(fail?'detailFailed':'loadingRun',null,false,fail);
    }
    const fresh=detail!==s.detail;
    if(fresh){
      clear();
      const decoded=readExperiment(s.detail);
      if(!decoded)return state('xpInvalid','xpMismatch',false,true);
      detail=s.detail;data=decoded;chosen=charged()?'combined':'completed';
    }
    $('xp-state').hidden=true;$('xp-ready').hidden=false;
    if(fresh||lang!==s.lang){lang=s.lang;build();paint();}
  }
  $('xp-run').addEventListener('change',e=>select(e.target.value));
  $('xp-seed').addEventListener('change',e=>{seed=e.target.selectedIndex;inspect();});
  $('xp-metric').addEventListener('change',e=>{chosen=e.target.value;paint();});
  for(const id of ['xp-new','xp-setup'])$(id).addEventListener('click',showStudio);
  $('xp-proof').addEventListener('click',showReport);
  $('xp-retry').addEventListener('click',retry);
  return {render,reset};
}
