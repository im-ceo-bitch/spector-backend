import {displayLabel} from './locales.js';
// UI-03. The only interpolated positions are schematic movements between zone centres.
// Fleet and service numbers always refer to an actual, labelled Rust observation.
import {decodeReplay,locateFrame} from './replay.js';
import {mapPoint} from './overview.js';
import {twinStates} from './contracts.js';

export function clock(second){
  const unit=n=>String(n).padStart(2,'0');
  return [Math.floor(second/3600), Math.floor(second/60)%60, Math.floor(second)%60].map(unit).join(':');
}

export function phaseAt(phases,time){
  let end=0;
  for(const [i,phase] of phases.entries()){
    end+=phase.duration_seconds;
    if(time<end)return i;
  }
  return phases.length-1;
}

export function visibleLegs(legs,t,zone,kind){
  return legs.filter(l=>l.start<=t&&t<l.end&&(kind===null||l.kind===kind)
    &&(zone===null||l.from===zone||l.to===zone));
}

export const twinEN={
  dtTitle:'Digital Twin',dtShort:'Twin',dtIntro:'Synthetic fleet replay',dtRun:'Recorded experiment',dtOpen:'View replay',
  dtEmpty:'No hybrid replay yet',dtPrepare:'Choose the detailed hybrid mode in Scenario Studio and run one comparison with the benchmark switched off.',
  dtWaiting:'A hybrid run is in progress',dtWaitHint:'Replay becomes available when the report is complete.',
  dtCreate:'Set up a hybrid run',dtPhase:'Jump to period',dtSpeed:'Playback speed',dtSeek:'Elapsed time',
  dtPlay:'Play',dtPause:'Pause',dtPrev:'Previous observation',dtNext:'Next observation',dtLayer:'Show sampled movements',
  dtPickup:'To pickup',dtOccupied:'With rider',dtFleet:'Fleet status',dtZones:'Available by zone',dtAll:'All zones',
  dtMap:'Riyadh · Available vehicles',dtDiagram:'Zone diagram · Available vehicles',dtSupply:'Available vehicles',
  dtAt:'Recorded at',dtOther:'Compared with',dtService:'Service so far',dtSample:'Vehicle sample',
  dtAllTypes:'All',dtTrip:'Recorded leg',dtInspect:'Replay leg',dtExit:'Exit focus',dtRequests:'Requests',dtDone:'Completed',
  dtMiss:'No eligible vehicle',dtCancel:'Passenger cancellations',dtLegs:'Recorded legs',dtShown:'Between zones now',dtCar:'Vehicle',
  dtRequest:'Request',dtWithin:'Within zone',dtEnds:'Continues past the horizon',dtNoLegs:'No recorded movement matches these filters.',
  dtFilter:'Select a zone to filter the movement sample. Fleet totals cover the entire scenario.',
  dtDelta:'Difference',dtNoData:'The replay is inconsistent. Check the source report before using it.',
  dtNote:'Sampled trips between zone centres. Paths are schematic. Select a moving car to inspect it.',
  dtHidden:'Movements hidden. The values show available vehicles at the last observation.',
  dtHistoric:'This report contains period snapshots only. Movement and intermediate counts are unavailable.',
  dtFoot:'Fleet and service counts cover all simulated vehicles and requests up to the indicated observation. Only a sample of individual legs is saved. Same-zone legs have no mapped path.',
  dtOldFoot:'Older report. Use the arrows or timeline to inspect recorded period boundaries.',
  dtAtEnd:'Final observation',
  dtSteps:'Snapshots',
  dtGap:'Largest completion gap',dtTie:'Same completion count at every observation',
};
export const twinAR={
  dtTitle:'التوأم الرقمي',dtShort:'التوأم',dtIntro:'إعادة عرض محاكاة الأسطول',dtRun:'التجربة المسجلة',dtOpen:'عرض المحاكاة',
  dtEmpty:'لا توجد محاكاة هجينة مسجلة',dtPrepare:'اختر الوضع الهجين التفصيلي في استوديو السيناريوهات وشغّل مقارنة واحدة مع إيقاف الاختبار متعدد البذور.',
  dtWaiting:'المحاكاة الهجينة قيد التشغيل',dtWaitHint:'يمكنك إعادة العرض بعد اكتمال التقرير.',
  dtCreate:'إعداد محاكاة هجينة',dtPhase:'انتقل إلى فترة',dtSpeed:'سرعة العرض',dtSeek:'الوقت المنقضي',
  dtPlay:'تشغيل',dtPause:'إيقاف مؤقت',dtPrev:'اللقطة السابقة',dtNext:'اللقطة التالية',dtLayer:'إظهار عينة الحركة',
  dtPickup:'إلى الراكب',dtOccupied:'مع الراكب',dtFleet:'حالة الأسطول',dtZones:'المتاح حسب المنطقة',dtAll:'كل المناطق',
  dtMap:'الرياض · المركبات المتاحة',dtDiagram:'مخطط المناطق · المركبات المتاحة',dtSupply:'المركبات المتاحة',
  dtAt:'وقت التسجيل',dtOther:'مقارنة مع',dtService:'الخدمة حتى الآن',dtSample:'عينة من المركبات',
  dtAllTypes:'الكل',dtTrip:'مسار مسجل',dtInspect:'إعادة عرض المسار',dtExit:'إنهاء التركيز',dtRequests:'الطلبات',dtDone:'الرحلات المكتملة',
  dtMiss:'لا توجد مركبة مؤهلة',dtCancel:'إلغاءات الركاب',dtLegs:'المسارات المسجلة',dtShown:'بين المناطق الآن',dtCar:'المركبة',
  dtRequest:'الطلب',dtWithin:'داخل المنطقة',dtEnds:'يستمر بعد نهاية المحاكاة',dtNoLegs:'لا توجد حركة مسجلة بهذه الخيارات.',
  dtFilter:'اختر منطقة لتصفية عينة الحركة. تشمل أعداد الأسطول جميع المناطق.',
  dtDelta:'الفرق',dtNoData:'بيانات العرض غير متسقة. راجع التقرير الأصلي قبل استخدامها.',
  dtNote:'عينة من الحركة بين مراكز المناطق. المسارات توضيحية. اختر مركبة متحركة لعرض تفاصيلها.',
  dtHidden:'الحركة مخفية. الأعداد تعرض المركبات المتاحة في آخر لقطة.',
  dtHistoric:'يتضمن هذا التقرير لقطات للفترات فقط. لا تتوفر الحركة ولا الأعداد بين اللقطات.',
  dtFoot:'تغطي أعداد الأسطول والخدمة جميع المركبات والطلبات في المحاكاة حتى وقت اللقطة. تُحفظ عينة فقط من المسارات الفردية. لا يُرسم مسار للتنقل داخل المنطقة نفسها.',
  dtOldFoot:'تقرير سابق. استخدم الأسهم أو الخط الزمني لمراجعة اللقطات المسجلة عند حدود الفترات.',
  dtAtEnd:'اللقطة الأخيرة',
  dtSteps:'لقطات',
  dtGap:'أكبر فرق في الرحلات المكتملة',dtTie:'عدد الرحلات المكتملة متساوٍ في كل اللقطات',
};

const clamp=(n,low,high)=>Math.max(low,Math.min(high,n));
const other=p=>p==='spector'?'baseline':'spector';
const metrics=['requests','completed','no_supply','passenger_cancelled'];
const metricKeys=['dtRequests','dtDone','dtMiss','dtCancel'];
const setPressed=(node,yes)=>node.setAttribute('aria-pressed',String(yes));
const wideTime=t=>t%60?clock(t):clock(t).slice(0,-3);
function fitCanvas(canvas){
  const w=canvas.clientWidth,h=canvas.clientHeight;
  const ratio=Math.min(2,window.devicePixelRatio||1);
  canvas.width=Math.round(w*ratio);canvas.height=Math.round(h*ratio);
  const ctx=canvas.getContext('2d');
  if(!ctx||!w||!h)return null;
  ctx.setTransform(ratio,0,0,ratio,0,0);
  return {ctx,w,h};
}

// Use the same geographic transform as the local map. If coverage is missing,
// present a labelled projected diagram with no tiles, scale or invented street geometry.
export function viewport(zones,w,h,imageWidth,imageHeight){
  const covered=zones.map(z=>mapPoint(z.center));
  const geographic=!!imageWidth&&!!imageHeight&&covered.every(Boolean);
  const coords=geographic?covered.map(p=>[p.x*imageWidth,p.y*imageHeight]):
    zones.map(z=>[z.center.lon,-Math.asinh(Math.tan(z.center.lat*Math.PI/180))*180/Math.PI]);
  const xs=coords.map(p=>p[0]),ys=coords.map(p=>p[1]);
  const left=Math.min(...xs),right=Math.max(...xs),top=Math.min(...ys),bottom=Math.max(...ys);
  const gutterX=w<450?48:75,gutterY=h<410?79:88;
  const scale=Math.min((w-gutterX*2)/(right-left||1),(h-gutterY*2)/(bottom-top||1));
  const dx=(w-scale*(left+right))/2,dy=(h-scale*(top+bottom))/2;
  const pins=coords.map(([x,y])=>({x:dx+x*scale,y:dy+y*scale}));
  return {geographic,dx,dy,scale,pins};
}

// Quadratic arcs distinguish directions between centres. Only time endpoints
// and OD membership come from the engine. No within-zone paths are fabricated.
export function arcPoint(a,b,fraction){
  const dx=b.x-a.x,dy=b.y-a.y,length=Math.hypot(dx,dy);
  if(length<1)return null;
  const bend=Math.min(length*.21,52)/length;
  const u=clamp(fraction,0,1),curve=2*u*(1-u)*bend;
  return {x:a.x+dx*u-dy*curve,y:a.y+dy*u+dx*curve,
    cx:(a.x+b.x)/2-dy*bend,cy:(a.y+b.y)/2+dx*bend,
    angle:Math.atan2(dy+dx*2*(1-2*u)*bend,dx-dy*2*(1-2*u)*bend)};
}

function vehicle(ctx,p,color,focus,dense){
  ctx.save();ctx.translate(p.x,p.y);ctx.rotate(p.angle);
  if(focus)ctx.scale(1.28,1.28);
  else if(dense)ctx.scale(.64,.64);
  ctx.fillStyle='white';ctx.shadowColor='#07122455';ctx.shadowBlur=5;ctx.shadowOffsetY=2;
  ctx.beginPath();ctx.roundRect(-10,-6,20,12,4);ctx.fill();
  ctx.shadowColor='transparent';ctx.fillStyle=color;
  ctx.beginPath();ctx.roundRect(-8.5,-4.5,17,9,3);ctx.fill();
  ctx.fillStyle='#102231';ctx.beginPath();ctx.roundRect(2,-3.3,3,6.6,1);ctx.fill();
  ctx.fillRect(-6,-3,1.8,6);ctx.fillStyle='#fff';ctx.fillRect(7,-3,1,2);ctx.fillRect(7,1,1,2);
  ctx.restore();
}

function placeLabels(pins,labels,w,h) {
  const boxes=[];
  return pins.map(({x,y},i)=>{
    const label=labels[i],fw=label.offsetWidth,fh=label.offsetHeight;
    const clear=(u,v,ww)=>u>=5&&u+ww<=w-5&&v>=54&&v+fh<=h-57&&
      !boxes.some(b=>u<b.right+4&&u+ww>b.left-4&&v<b.bottom+4&&v+fh>b.top-4)&&
      !pins.some(p=>p.x>u-8&&p.x<u+ww+8&&p.y>v-8&&p.y<v+fh+8);
    const fit=(ww)=>{
      const side=x<=w/2?-1:1;
      const a=clamp(x-ww/2,6,w-ww-6);
      const pos=[side,-side].map(k=>[x+(k>0?14:-ww-14),y-fh/2]);
      pos.push([a,y-fh-13],[a,y+13],[a,y-fh-24],[a,y+24]);
      return pos.find(([u,v])=>clear(u,v,ww));
    };
    let ww=fw,where=fit(ww);
    if(!where){
      label.classList.add('dt-compact');ww=label.offsetWidth;where=fit(ww);
    }
    label.hidden=!where;
    if(!where)return null;
    const [u,v]=where;
    boxes.push({left:u,right:u+ww,top:v,bottom:v+fh});
    label.style.left=(u+ww/2)+'px';label.style.top=(v+fh/2)+'px';
    return {x:u+ww/2,y:v+fh/2};
  });
}

function renderTrails(layer,pins,legs,t,palette,focus){
  if(!layer)return [];
  const {ctx,w,h}=layer;ctx.clearRect(0,0,w,h);
  const paths=new Set(),markers=[];
  for(const leg of legs){
    if(leg.from===leg.to)continue;
    const a=pins[leg.from],b=pins[leg.to];
    const p=arcPoint(a,b,(t-leg.start)/(leg.end-leg.start));
    if(!p)continue;
    const key=leg.from+'-'+leg.to+'-'+leg.kind;
    const color=leg.kind?palette.ride:palette.pickup;
    if(!paths.has(key)){
      ctx.beginPath();ctx.moveTo(a.x,a.y);ctx.quadraticCurveTo(p.cx,p.cy,b.x,b.y);
      ctx.lineWidth=4;ctx.strokeStyle=palette.edge;ctx.globalAlpha=.8;ctx.stroke();
      ctx.lineWidth=focus?3:1.8;ctx.strokeStyle=color;ctx.globalAlpha=.92;
      if(!leg.kind)ctx.setLineDash([5,4]);
      ctx.stroke();ctx.setLineDash([]);ctx.globalAlpha=1;paths.add(key);
    }
    markers.push({p,color,leg});
  }
  for(const {p,color} of markers)vehicle(ctx,p,color,!!focus,markers.length>20);
  return markers;
}

function graph(layer,frames,horizon,t,palette) {
  if(!layer)return;
  const {w,h,ctx}=layer;
  ctx.clearRect(0,0,w,h);
  const high=Math.max(1,...frames.map(f=>f.idle));
  const x=second=>9+(w-18)*second/horizon,y=idle=>h-5-(h-12)*idle/high;
  const here=x(t);
  ctx.beginPath();ctx.moveTo(x(0),y(frames[0].idle));
  for(let i=1;i<frames.length;i++){
    ctx.lineTo(x(frames[i].second),y(frames[i-1].idle));
    ctx.lineTo(x(frames[i].second),y(frames[i].idle));
  }
  ctx.strokeStyle=palette.pin;ctx.lineWidth=1.6;ctx.stroke();
  ctx.lineTo(w-9,h-2);ctx.lineTo(9,h-2);ctx.closePath();
  ctx.fillStyle=palette.pin;ctx.globalAlpha=.09;ctx.fill();
  ctx.save();ctx.beginPath();ctx.rect(0,0,here,h);ctx.clip();ctx.fillStyle=palette.pin;
  ctx.globalAlpha=.1;
  ctx.fillRect(0,0,w,h);ctx.restore();ctx.globalAlpha=1;
  ctx.fillStyle=palette.pin;ctx.fillRect(here-1,0,2,h);
}

export function createTwin({s,$,tr,el,text,fmt,zoneName,mapImage,select,showStudio,showReport,retry,failed}){
  const map=$('dt-map'),slider=$('dt-slider'),speeds=$('dt-speed');
  const reduced=matchMedia('(prefers-reduced-motion: reduce)');
  let data=null,detail=null,lang=null,policy='spector',t=0,zone=null,kind=null,showLegs=true;
  let focus=null,hits=[],filtered=[],frameIndex=-1,pins=[],overlay=null,chart=null,base=null,palette=null;
  let running=false,requestId=null,timestamp=null,initialRate=1,lastTick=-1,layoutId=null;
  let markers=[],states=[],zoneRows=[],counterRows=[],phaseStarts=[];
  const current=()=>data[policy];
  const label=key=>key==='spector'?'Spector':tr('baseline');
  const name=i=>zoneName(detail.scenario.zones[i]);
  const isFull=()=>data?.mode==='full';
  const timeText=v=>clock(Math.floor(v));
  function title(id,word){
    $(id).setAttribute('aria-label',word);$(id).title=word;
  }
  function playIcon(){
    const key=running?'dtPause':'dtPlay';
    title('dt-play',tr(key));$('dt-play').firstElementChild.textContent=running?'\uf478':'\uf488';
  }
  function pause(){
    running=false;timestamp=null;
    if(requestId!==null)cancelAnimationFrame(requestId);
    requestId=null;playIcon();
  }
  function leave(){
    pause();
    if(layoutId!==null)cancelAnimationFrame(layoutId);
    layoutId=null;
  }
  function clearData(){
    leave();detail=null;data=null;lang=null;focus=null;prepared=null;hits=[];
    $('dt-focus').hidden=true;delete $('dt-gap').dataset.time;
    frameIndex=-1;zone=null;kind=null;t=0;policy='spector';showLegs=true;
    markers=[];states=[];zoneRows=[];counterRows=[];filtered=[];pins=[];phaseStarts=[];
    chart=null;overlay=null;base=null;palette=null;
    for(const id of ['dt-layer','dt-back','dt-next','dt-play'])$(id).disabled=true;
    for(const id of ['dt-legend','dt-ready'])$(id).hidden=true;
    for(const id of ['dt-states','dt-zones','dt-counts','dt-split','dt-fleet','dt-nodes','dt-phase','dt-speed','dt-leg',
      'dt-sample-note','dt-leg-info','dt-zone-note','dt-map-note','dt-time','dt-end','dt-limit','dt-asof','dt-compare','dt-map-title','dt-footnote','dt-gap','dt-focus-title','dt-focus-route'])$(id).replaceChildren();
    for(const id of ['dt-base','dt-overlay','dt-wave'])$(id).width=0;
    slider.value=0;slider.max=1;slider.removeAttribute('aria-valuetext');
  }
  function reset(){
    clearData();$('dt-run').replaceChildren();$('dt-picker').hidden=true;
    text('dt-message','');text('dt-hint','');$('dt-state').hidden=true;
  }
  function chooseZone(i){
    if(focus)pause();
    zone=zone===i?null:i;focus=null;
    showLegs=true;updateFilters();repaint(true);
  }
  function buildFacts(){
    states=twinStates.map(k=>{
      const row=el('div',undefined,'dt-state-row'),dt=el('dt'),dd=el('dd');
      const swatch=el('i',undefined,'dt-color dt-'+k);
      dt.append(swatch,el('span',tr(k==='pickup'?'state_pickup':k)));
      row.append(dt,dd);
      return {row,dd,bar:el('span',undefined,'dt-'+k)};
    });
    $('dt-split').replaceChildren(...states.map(item=>item.bar));
    $('dt-states').replaceChildren(...states.map(item=>item.row));
    const peak=Math.max(...data.spector.frames.map(f=>Math.max(...f.zones)),...data.baseline.frames.map(f=>Math.max(...f.zones)));
    const count=fmt(peak).length;
    markers=detail.scenario.zones.map((z,i)=>{
      const b=el('button',undefined,'dt-stop');b.type='button';
      const n=el('b',undefined);
      n.style.minWidth=count+'ch';
      b.append(el('bdi',zoneName(z)),n);
      b.addEventListener('click',()=>chooseZone(i));return b;
    });
    $('dt-nodes').replaceChildren(...markers);
    zoneRows=detail.scenario.zones.map((z,i)=>{
      const b=el('button',undefined,'dt-zone');b.type='button';
      const n=el('strong'),bar=el('progress');
      bar.setAttribute('aria-hidden','true');bar.max=detail.fleet_size;
      b.append(el('bdi',zoneName(z)),n,bar);
      b.addEventListener('click',()=>chooseZone(i));return {b,n,bar};
    });
    $('dt-zones').replaceChildren(...zoneRows.map(item=>item.b));
    counterRows=metricKeys.map(key=>{
      const row=el('div',undefined,'dt-result'),number=el('strong'),delta=el('span',undefined,'muted');
      row.append(el('span',tr(key)),number,delta);
      return {row,number,delta};
    });
    $('dt-counts').replaceChildren(...counterRows.map(item=>item.row));
    text('dt-fleet',fmt(detail.fleet_size));
    text('dt-end','/ '+clock(data.horizon));text('dt-limit',wideTime(data.horizon));
    text('dt-footnote',tr(isFull()?'dtFoot':'dtOldFoot'));
    $('dt-outcomes').hidden=$('dt-sample').hidden=!isFull();
    $('dt-layer').hidden=$('dt-speed').parentElement.hidden=$('dt-play').hidden=!isFull();
    $('dt-layer').disabled=$('dt-play').disabled=false;
    text('dt-plot-title',tr(isFull()?'dtSupply':'dtSteps'));
    title('dt-blur',tr('dtExit'));title('dt-layer',tr('dtLayer'));title('dt-back',tr('dtPrev'));title('dt-next',tr('dtNext'));
    playIcon();
    let start=0;phaseStarts=[];
    $('dt-phase').replaceChildren(...detail.scenario.phases.map((p,i)=>{
      phaseStarts.push(start);start+=p.duration_seconds;
      return new Option(String(i+1).padStart(2,'0')+'  ·  '+displayLabel(p.name,s.lang),String(i));
    }));
    const gap=$('dt-gap');
    if(isFull()){
      const peak=data.spector.frames.reduce((best,f,i)=>{
        const diff=Math.abs(f.completed-data.baseline.frames[i].completed);
        return diff>best.diff?{diff,second:f.second}:best;
      },{diff:0,second:0});
      gap.textContent=peak.diff?tr('dtGap')+' · '+timeText(peak.second):tr('dtTie');
      gap.disabled=!peak.diff;gap.dataset.time=String(peak.second);
    }
    slider.max=isFull()?data.horizon:current().frames.length-1;
    const options=[1,5,15,30,60,120,300,600,1200,3600,7200];
    initialRate=options.reduce((best,n)=>Math.abs(n-data.horizon/90)<Math.abs(best-data.horizon/90)?n:best,1);
    const rate=speeds.value;
    speeds.replaceChildren(...options.filter(n=>n<=Math.max(15,data.horizon/3)).map(n=>new Option(n+'×',String(n))));
    speeds.value=rate||String(initialRate);
    if(!speeds.value)speeds.selectedIndex=0;
    frameIndex=-1;updateFilters();
  }
  function updateFilters(){
    if(!data)return;
    setPressed($('dt-spector'),policy==='spector');setPressed($('dt-baseline'),policy==='baseline');
    setPressed($('dt-layer'),showLegs);
    for(const [id,k] of [['any',null],['pickup',0],['ride',1]])setPressed($('dt-'+id),k===kind);
    $('dt-clear-zone').hidden=zone===null;
    text('dt-zone-note',zone===null?tr('dtFilter'):name(zone)+' · '+tr('dtSupply'));
    for(const [i,b] of markers.entries()){
      setPressed(b,i===zone);setPressed(zoneRows[i].b,i===zone);
    }
    $('dt-legend').hidden=!isFull()||!showLegs;
    text('dt-map-note',tr(!isFull()?'dtHistoric':showLegs?'dtNote':'dtHidden'));
    if(!isFull())return;
    filtered=current().legs.filter(l=>(kind===null||kind===l.kind)&&(zone===null||l.from===zone||l.to===zone));
    const picker=$('dt-leg');
    picker.replaceChildren(...filtered.map((l,i)=>new Option(timeText(l.start)+' · '+tr('dtCar')+' '+fmt(l.vehicle)+' · '+tr(l.kind?'dtOccupied':'dtPickup'),String(i))));
    const index=focus?filtered.indexOf(focus):filtered.findIndex(l=>l.start<=t&&l.end>t&&l.from!==l.to);
    if(index>=0)picker.selectedIndex=index;
    else if(filtered.length)picker.selectedIndex=Math.max(0,filtered.findIndex(l=>l.start>=t));
    $('dt-leg-picker').hidden=!filtered.length;showLeg();
  }
  function legRange(leg){
    const range=timeText(leg.start)+'–'+timeText(Math.min(leg.end,data.horizon));
    // Elapsed times follow the same left-to-right order as the player.
    return s.lang==='ar'?'\u2066'+range+'\u2069':range;
  }
  function showLeg(){
    const leg=filtered[$('dt-leg').selectedIndex];
    $('dt-release').hidden=$('dt-focus').hidden=!focus;
    if(focus){
      text('dt-focus-title',tr('dtCar')+' '+fmt(focus.vehicle)+' · '+tr(focus.kind?'dtOccupied':'dtPickup'));
      text('dt-focus-route',name(focus.from)+(focus.from===focus.to?' · '+tr('dtWithin'):(s.lang==='ar'?' ← ':' → ')+name(focus.to))+
        ' · '+legRange(focus));
    }
    if(!leg){text('dt-leg-info','');return;}
    const from=name(leg.from),to=name(leg.to);
    const where=leg.from===leg.to?from+' · '+tr('dtWithin'):from+(s.lang==='ar'?' ← ':' → ')+to;
    const times=legRange(leg);
    text('dt-leg-info',where+' · '+tr('dtRequest')+' '+fmt(leg.request)+' · '+times+
      (leg.end>data.horizon?' · '+tr('dtEnds'):''));
  }
  function updateFacts(i){
    const f=current().frames[i],ref=data[other(policy)].frames[i];
    for(const [j,k] of twinStates.entries()){
      states[j].dd.textContent=fmt(f[k]);
      states[j].bar.style.flexGrow=String(f[k]);
    }
    text('dt-asof',tr(f.second===data.horizon?'dtAtEnd':'dtAt')+' · '+timeText(f.second));
    for(const [j,n] of f.zones.entries()){
      const b=markers[j],r=zoneRows[j],v=fmt(n);
      b.lastElementChild.textContent=r.n.textContent=v;
      b.dataset.empty=r.b.dataset.empty=String(n===0);
      b.title=name(j)+' · '+v;
      // The visible name and count also provide the accessible button name.
      r.bar.value=n;
    }
    if(isFull()){
      text('dt-compare',tr('dtOther')+' '+label(other(policy))+' · '+timeText(f.second));
      for(const [j,k] of metrics.entries()){
        const delta=f[k]-ref[k];
        counterRows[j].number.textContent=fmt(f[k]);
        counterRows[j].delta.textContent=fmt(ref[k])+'  ·  '+tr('dtDelta')+' '+(delta>0?'+':'')+fmt(delta);
      }
    }
    frameIndex=i;
  }

  function layout(){
    if(!data||s.view!=='twin'||$('dt-ready').hidden||!map.clientWidth)return;
    base=fitCanvas($('dt-base'));overlay=fitCanvas($('dt-overlay'));chart=fitCanvas($('dt-wave'));
    if(!base||!overlay||!chart)return;
    const {w,h,ctx}=base;
    const style=getComputedStyle(map),color=k=>style.getPropertyValue('--'+k).trim();
    palette={theme:document.documentElement.dataset.theme,edge:color('surface'),pin:color('pin'),ride:color('dt-car'),pickup:color('dt-cab')};
    const loaded=mapImage.complete&&mapImage.naturalWidth>0;
    const v=viewport(detail.scenario.zones,w,h,loaded?mapImage.naturalWidth:0,loaded?mapImage.naturalHeight:0);
    pins=v.pins;
    if(v.geographic){
      ctx.drawImage(mapImage,v.dx,v.dy,mapImage.naturalWidth*v.scale,mapImage.naturalHeight*v.scale);
    }else{
      ctx.fillStyle=color('dt-sky');ctx.fillRect(0,0,w,h);
      ctx.fillStyle=color('dt-grid');
      for(let x=10;x<w;x+=18)for(let y=10;y<h;y+=18){ctx.beginPath();ctx.arc(x,y,1.2,0,Math.PI*2);ctx.fill();}
    }
    $('dt-credit').hidden=!v.geographic;
    text('dt-map-title',tr(v.geographic?'dtMap':'dtDiagram'));
    for(const [i,b] of markers.entries()){
      b.hidden=false;b.classList.remove('dt-compact');
      const short=w<450&&v.geographic&&s.lang==='en';
      b.firstElementChild.textContent=short?name(i).replace(/^Riyadh airport$/,'Airport').replace(/ Riyadh$/,''):name(i);
    }
    const locations=placeLabels(pins,markers,w,h);
    for(const [i,p] of pins.entries()){
      const target=locations[i];
      if(target){
        ctx.beginPath();ctx.moveTo(p.x,p.y);ctx.lineTo(target.x,target.y);
        ctx.strokeStyle=color('muted');ctx.lineWidth=1;ctx.globalAlpha=.6;ctx.stroke();ctx.globalAlpha=1;
      }
      ctx.fillStyle=color('halo');ctx.beginPath();ctx.arc(p.x,p.y,17,0,Math.PI*2);ctx.fill();
      ctx.fillStyle=color('pin');ctx.strokeStyle='white';ctx.lineWidth=2.4;
      ctx.beginPath();ctx.arc(p.x,p.y,6,0,Math.PI*2);ctx.fill();ctx.stroke();
    }
    repaint(true);
  }
  function requestLayout(){
    if(layoutId!==null||s.view!=='twin'||!data)return;
    layoutId=requestAnimationFrame(()=>{layoutId=null;layout();});
  }

  let prepared=null;
  function repaint(force=false){
    if(!data||s.view!=='twin')return;
    const frames=current().frames;
    const i=Math.max(0,locateFrame(frames,t)),second=Math.floor(t);
    const refresh=force||frameIndex!==i;
    if(refresh)updateFacts(i);
    if(refresh||second!==lastTick){
      text('dt-time',clock(second));lastTick=second;
      slider.value=String(isFull()?second:i);
      slider.setAttribute('aria-valuetext',timeText(t)+' / '+clock(data.horizon));
      $('dt-phase').value=String(phaseAt(detail.scenario.phases,t));
      $('dt-back').disabled=t<=0;$('dt-next').disabled=t>=data.horizon;
      if(isFull()){
        const active=visibleLegs(filtered,t,null,null);
        prepared=focus?active.filter(l=>l===focus):active;
        const moving=prepared.filter(l=>l.from!==l.to).length;
        text('dt-sample-note',filtered.length?tr('dtLegs')+' · '+fmt(filtered.length)+' / '+fmt(current().legs.length)+
          '   ·   '+tr('dtShown')+' · '+fmt(moving):tr('dtNoLegs'));
      }
    }
    if(!palette)return;
    if(isFull()){
      hits=renderTrails(overlay,pins,showLegs?prepared:[],t,palette,focus);
      graph(chart,frames,data.horizon,t,palette);
    }else{
      const {w,h,ctx}=chart;
      ctx.clearRect(0,0,w,h);ctx.fillStyle=palette.pin;
      for(let j=0;j<frames.length;j++){
        const x=9+(w-18)*j/(frames.length-1);
        ctx.fillRect(x-1,h/2-8,2,16);
      }
    }
  }
  function seek(second){
    pause();focus=null;showLeg();
    t=clamp(second,0,data.horizon);repaint(true);
  }
  function step(delta){
    const frames=current().frames,i=locateFrame(frames,t);
    const next=i+(delta<0&&frames[i].second<t?0:delta);
    seek(frames[clamp(next,0,frames.length-1)].second);
  }
  function tick(now){
    if(!running||!data||s.view!=='twin'||document.hidden){pause();return;}
    const elapsed=timestamp===null?0:Math.min(200,now-timestamp);
    timestamp=now;
    const end=focus?Math.min(data.horizon,focus.end):data.horizon;
    const speed=Number(speeds.value);
    t=Math.min(end,t+elapsed/1000*speed);
    if(!reduced.matches||t===end||Math.floor(t)!==lastTick)repaint();
    if(t>=end)pause();else requestId=requestAnimationFrame(tick);
  }
  function play(){
    if(!isFull())return;
    if(running){pause();return;}
    if(t>=data.horizon||(focus&&t>=focus.end))t=focus?focus.start:0;
    running=true;timestamp=null;playIcon();repaint(true);requestId=requestAnimationFrame(tick);
  }
  function changePolicy(next){
    if(!data||policy===next)return;
    pause();focus=null;policy=next;updateFilters();repaint(true);
  }
  function state(key,hint,canStart,canRetry){
    if(data||detail)clearData();
    $('dt-state').hidden=false;$('dt-ready').hidden=true;
    text('dt-message',tr(key));text('dt-hint',hint?tr(hint):'');
    $('dt-open-studio').hidden=!canStart;$('dt-retry').hidden=!canRetry;
  }
  function render(){
    if(!s.config||s.view!=='twin')return;
    $('dt-stale').hidden=$('connection').dataset.key!=='degraded';
    const runs=s.runs.filter(r=>r.status==='completed'&&r.twin&&!r.benchmark);
    const picker=$('dt-run');
    $('dt-picker').hidden=!runs.length;
    title('dt-new',tr('dtCreate'));
    const options=runs.map(r=>[r.scenario_name+' · '+r.run_id.slice(0,8),r.run_id]);
    if(picker.length!==options.length||options.some(([name,id],i)=>picker.options[i].value!==id||picker.options[i].text!==name)){
      picker.replaceChildren(...options.map(([name,id])=>new Option(name,id)));
    }
    if(!runs.length){
      const waiting=s.runs.some(r=>r.twin&&!r.benchmark&&['queued','running'].includes(r.status));
      state(waiting?'dtWaiting':'dtEmpty',waiting?'dtWaitHint':'dtPrepare',true,false);return;
    }
    if(!runs.some(r=>r.run_id===s.selected)){
      state('loadingRun',null,false,false);
      select(runs[0].run_id);return;
    }
    if(picker.value!==s.selected)picker.value=s.selected;
    if(s.detail?.run_id!==s.selected){
      const fail=failed()===s.selected;
      state(fail?'detailFailed':'loadingRun',null,false,fail);return;
    }
    const fresh=detail!==s.detail;
    if(fresh){
      clearData();
      const decoded=decodeReplay(s.detail);
      if(!decoded){state('dtNoData',null,false,true);return;}
      data=decoded;detail=s.detail;
      const frames=current().frames;
      t=isFull()?frames[Math.max(0,locateFrame(frames,data.horizon/4))].second:0;
    }
    $('dt-state').hidden=true;$('dt-ready').hidden=false;
    if(fresh||lang!==s.lang){
      lang=s.lang;buildFacts();repaint(true);requestLayout();
    }else if(!overlay||!map.clientWidth||overlay.w!==map.clientWidth||palette?.theme!==document.documentElement.dataset.theme)requestLayout();
  }
  $('dt-run').addEventListener('change',e=>{pause();select(e.target.value);});
  $('dt-phase').addEventListener('change',e=>seek(phaseStarts[Number(e.target.value)]));
  $('dt-slider').addEventListener('input',()=>{
    if(!data)return;
    const pos=Number(slider.value);
    seek(isFull()?pos:current().frames[pos].second);
  });
  $('dt-back').addEventListener('click',()=>step(-1));
  $('dt-next').addEventListener('click',()=>step(1));
  $('dt-play').addEventListener('click',play);
  $('dt-gap').addEventListener('click',()=>seek(Number($('dt-gap').dataset.time)));
  for(const id of ['spector','baseline'])$('dt-'+id).addEventListener('click',()=>changePolicy(id));
  for(const id of ['dt-open-studio','dt-new'])$(id).addEventListener('click',showStudio);
  $('dt-retry').addEventListener('click',retry);
  $('dt-proof').addEventListener('click',showReport);
  $('dt-clear-zone').addEventListener('click',()=>chooseZone(null));
  $('dt-layer').addEventListener('click',()=>{
    showLegs=!showLegs;setPressed($('dt-layer'),showLegs);
    $('dt-legend').hidden=!showLegs;text('dt-map-note',tr(showLegs?'dtNote':'dtHidden'));repaint(true);
  });
  for(const [id,v] of [['any',null],['pickup',0],['ride',1]]){
    $('dt-'+id).addEventListener('click',()=>{if(focus)pause();kind=v;focus=null;showLegs=true;updateFilters();repaint(true);});
  }
  $('dt-leg').addEventListener('change',()=>{pause();focus=null;showLeg();repaint(true);});
  function focusLeg(leg,fromStart){
    if(!leg)return;
    pause();focus=leg;showLegs=true;
    if(fromStart){
      t=leg.start;
      // Keep short legs inspectable. Display the actual selected speed.
      const limit=Math.max(1,(Math.min(leg.end,data.horizon)-leg.start)/6);
      const speed=Math.min(limit,Number(speeds.value));
      speeds.value=String(Math.max(...[...speeds.options].map(o=>Number(o.value)).filter(rate=>rate<=speed)));
    }
    updateFilters();repaint(true);
    if(fromStart){
      $('dt-play').focus({preventScroll:true});map.scrollIntoView({block:'start',behavior:reduced.matches?'instant':'smooth'});
      play();
    }
  }
  function hit(event){
    const box=$('dt-overlay').getBoundingClientRect();
    const x=event.clientX-box.left,y=event.clientY-box.top;
    let radius=event.pointerType==='touch'?20:13,chosen=null;
    for(const {leg,p} of hits){
      const distance=Math.hypot(x-p.x,y-p.y);
      if(distance<=radius){radius=distance;chosen=leg;}
    }
    return chosen;
  }
  $('dt-overlay').addEventListener('pointermove',e=>{e.currentTarget.style.cursor=hit(e)?'pointer':'default';});
  $('dt-overlay').addEventListener('click',e=>focusLeg(hit(e),false));
  $('dt-follow').addEventListener('click',()=>focusLeg(filtered[$('dt-leg').selectedIndex],true));
  for(const id of ['dt-blur','dt-release'])$(id).addEventListener('click',()=>{
    pause();focus=null;showLeg();repaint(true);
    $(id==='dt-blur'?'dt-play':'dt-follow').focus({preventScroll:true});
  });
  document.addEventListener('visibilitychange',()=>{if(document.hidden)pause();});
  window.addEventListener('pagehide',leave);
  document.fonts.addEventListener('loadingdone',requestLayout);
  for(const ev of ['load','error'])mapImage.addEventListener(ev,requestLayout);
  const observer=new ResizeObserver(requestLayout);observer.observe(map);observer.observe($('dt-wave'));
  return {render,leave,reset};
}
