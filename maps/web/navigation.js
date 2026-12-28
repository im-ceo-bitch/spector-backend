// The Rust planner and matcher are authoritative. The viewer only renders their
// pinned output. File/blob viewers never send coordinates or request location.
function mountNavigation() {
  const $=byId;
  const local=location.protocol==='http:' && location.hostname==='127.0.0.1' && parent===window;
  const liveRegion=()=>doc.regions[selected]?.route?.graph_sha256;
  const titles={city:'По городу',airport:'В аэропорт',detour:'С отклонением',custom:'Свой маршрут'};
  const states={
    acquiring:'Поиск дороги',uncertain:'Сигнал неоднозначен',tracking:'На маршруте',deviating:'Отклонение',
    off_route:'Вне маршрута',rerouted:'Маршрут перестроен',arrived:'Конец маршрута'
  };
  const turns={
    depart:['Начало пути','M12 20V4m-7 7 7-7 7 7'],
    straight:['Прямо','M12 20V4m-7 7 7-7 7 7'],
    slight_left:['Плавно налево','M18 21v-6L7 4m0 10V4h10'],
    slight_right:['Плавно направо','M6 21v-6L17 4M7 4h10v10'],
    left:['Налево','M19 21v-9q0-3-3-3H4m6-6L4 9l6 6'],
    right:['Направо','M5 21v-9q0-3 3-3h12m-6-6 6 6-6 6'],
    sharp_left:['Круто налево','M19 21V7q0-5-4-1L4 17m0-9v9h9'],
    sharp_right:['Круто направо','M5 21V7q0-5 4-1l11 11m-9 0h9V8'],
    roundabout:['Круговое движение','M12 21v-5a6 6 0 1 0-6-6m-3-3 3 4 4-4'],
    exit_roundabout:['Съезд с круга','M9 21v-4a6 6 0 1 0-5-9m10-1 5-5m-6 0h6v6'],
    arrive:['Конец пути','M6 21V4h14l-4 4 4 4H6']
  };
  const warnings={
    restricted_road:'Для остановки выбери другую дорогу.',
    check_side:'Проверь сторону дороги.',far:'До дороги далеко. Проверь проход.',
    unverified:'Место остановки не подтверждено.'
  };
  const errors={
    no_snap:'Рядом с точкой нет подходящей дороги. Выбери точку ближе к проезжей части.',
    no_route:'Между точками не найден допустимый путь. Выбери другую пару.',
    invalid:'Проверь обе точки и версию карты.',budget:'Превышен лимит поиска. Попробуй более короткий путь.'
  };
  const metres=m=>m>=1000?(m/1000).toFixed(1).replace('.',',')+' км':Math.round(m)+' м';
  function duration(s) {
    if(s<60)return Math.ceil(s)+' с';
    const m=Math.ceil(s/60);
    return m<60?m+' мин':Math.floor(m/60)+' ч '+m%60+' мин';
  }
  const stamp=ms=>Math.floor(ms/60000)+':'+String(Math.floor(ms/1000)%60).padStart(2,'0');
  const metric=x=>Number.isFinite(x) && x>=0;
  const pair=p=>Array.isArray(p)&&p.length===2&&p.every(Number.isFinite)
    && Math.abs(p[0])<=180 && Math.abs(p[1])<=85;
  const same=(a,b)=>pair(a)&&pair(b)&&Math.abs(a[0]-b[0])<1e-7&&Math.abs(a[1]-b[1])<1e-7;
  const list=(a,max)=>Array.isArray(a)&&a.length<=max;
  const validLine=r=>list(r?.geometry,100001)&&r.geometry.length>1&&r.geometry.every(pair)
    && metric(r.distance_m)&&metric(r.duration_s);
  function valid(s) {
    return s?.region===selected&&s.graph_sha256===liveRegion()&&Object.hasOwn(titles,s.id)
      &&pair(s.origin)&&pair(s.destination)&&list(s.routes,8)&&s.routes.length>0&&s.routes.every(r=>
        validLine(r)&&(!r.alternative||validLine(r.alternative))&&metric(r.origin_offset_m)
        &&metric(r.destination_offset_m)&&list(r.maneuvers,10000)&&r.maneuvers.every(m=>
          metric(m?.at_m)&&Object.hasOwn(turns,m.kind)&&(m.road==null||typeof m.road==='string')))
      &&list(s.frames,100000)&&s.frames.every((f,i)=>metric(f?.t_ms)&&(!i||f.t_ms>s.frames[i-1].t_ms)
        &&pair(f.raw)&&(f.matched==null||pair(f.matched))&&metric(f.confidence)&&f.confidence<=1
        &&Object.hasOwn(states,f.state)&&Number.isInteger(f.route)&&s.routes[f.route]
        &&metric(f.remaining_m)&&metric(f.remaining_s)
        &&(f.next==null || (Number.isInteger(f.next)&&s.routes[f.route].maneuvers[f.next]))
        &&(f.to_next_m==null||metric(f.to_next_m)));
  }

  let city=null, opened=false, ride=null, plan=null, index=0, pending=null, frameRequest=0;
  let endpoints=[null,null], follow=false, samples=[], lastDemo='', timeStart=0, clockStart=0;
  let padded=false;
  const stops=[],pins={};
  const tray=$('navTray'), launch=$('navLaunch'), chooser=$('navScenario'), seek=$('navSeek');
  const reduced=matchMedia('(prefers-reduced-motion: reduce)');
  $('name').after($('navAssign'));
  $('navBuild').hidden=!local;
  if(local){
    $('navOpen').querySelector('span').textContent='Примеры';
    $('navOpen').querySelector('svg').remove();
  }
  function setLabel(button,title) {
    button.title=title;button.setAttribute('aria-label',title);
  }
  function status(message='',error=false) {
    $('navHint').textContent=message;$('navHint').classList.toggle('alert',error);
  }
  function toggleFollow(on) {
    follow=on;$('navFollow').setAttribute('aria-pressed',String(on));
  }
  function playLabel(on) {
    const b=$('navPlay');
    b.replaceChildren(icon(on?'navPause':'navResume'));
    setLabel(b,on?'Пауза':'Воспроизвести поездку');
  }
  paths.navPause='M8 5v14m8-14v14';
  paths.navResume='M6 4v16l13-8Z';
  function pause() {
    if(frameRequest)cancelAnimationFrame(frameRequest);
    frameRequest=0;playLabel(false);
  }
  function removePin(id){
    pins[id]?.remove();delete pins[id];
  }
  function pin(id,point,samePixel=false) {
    if(!point){removePin(id);return}
    if(!pins[id]){
      const el=document.createElement('div');
      el.setAttribute('aria-hidden','true');el.className='navDot '+id;
      pins[id]=new gl.Marker({element:el}).setLngLat(point).addTo(map);
    }else pins[id].setLngLat(point);
    pins[id].getElement().classList.toggle('both',samePixel);
  }
  function clearStops() {
    for(const stop of stops)stop.remove();
    stops.length=0;
  }
  function setStops(points) {
    clearStops();
    points.forEach((p,i)=>{
      if(!p)return;
      const el=document.createElement('div');
      el.className='navStop'+(i?' end':'');el.textContent=i?'Б':'А';
      stops.push(new gl.Marker({element:el}).setLngLat(p).addTo(map));
    });
  }
  function lineData() {
    const features=[];
    function add(kind,coordinates){
      features.push({type:'Feature',properties:{kind},geometry:{type:'LineString',coordinates}});
    }
    if(plan) {
      if(plan.alternative)add('alternative',plan.alternative.geometry);
      add('main',plan.geometry);
      // Dotted leaders denote offsets, never a walkable connection.
      if(plan===ride.routes[0]&&plan.origin_offset_m>0.5)add('offset',[ride.origin,plan.geometry[0]]);
      if(plan.destination_offset_m>0.5)add('offset',[ride.destination,plan.geometry.at(-1)]);
    }
    return {type:'FeatureCollection',features};
  }
  function drawLines() {
    if(!ready)return;
    const source='spector-navigation',layer=map.getSource(source);
    if(layer){layer.setData(lineData());return}
    if(!plan)return;
    map.addSource(source,{type:'geojson',data:lineData(),tolerance:0.05});
    const before=map.getStyle().layers.find(l=>l.type==='symbol')?.id;
    function add(id,kind,color,width,dash){
      const paint={'line-color':color,'line-width':width};
      if(dash)paint['line-dasharray']=dash;
      map.addLayer({id:'nav-'+id,type:'line',source,filter:['==',['get','kind'],kind],
                    layout:{'line-cap':'round','line-join':'round'},paint},before);
    }
    add('alternative','alternative',dark?'#caacf4':'#875ab4',4,[2,2]);
    add('border','main',dark?'#162032':'#fff',9);
    add('main','main',dark?'#51d6fc':'#1968e3',5.5);
    add('offset','offset',dark?'#ffc670':'#864912',3,[0.8,1.6]);
  }
  // Allow the camera to place a route near the edge of the pilot above
  // the controls. Routing and picks retain the original coverage limits.
  function cameraBounds(enable){
    if(!enable && !padded)return;
    padded=enable;
    if(city!==selected||national())return;
    const [w,s,e,n]=active().bounds;
    const dx=enable?(e-w)*0.55:0,dy=enable?(n-s)*0.55:0;
    map.setMaxBounds([w-dx,s-dy,e+dx,n+dy]);
  }
  function padding(){
    const pane=tray.getBoundingClientRect();
    if(innerWidth>740)return {left:Math.ceil(pane.right)+30,right:95,top:60,bottom:72};
    const top=Math.min(innerHeight*.28,Math.ceil($('header').getBoundingClientRect().bottom)+25);
    return {left:26,right:isi()?78:92,top,bottom:Math.min(innerHeight-top-70,Math.ceil(innerHeight-pane.top)+18)};
  }
  function fit() {
    if(!plan)return;
    toggleFollow(false);
    cameraBounds(true);
    const b=new gl.LngLatBounds();
    for(const p of plan.geometry)b.extend(p);
    if(plan.alternative)for(const p of plan.alternative.geometry)b.extend(p);
    if(plan===ride.routes[0])b.extend(ride.origin);
    b.extend(ride.destination);
    map.stop().fitBounds(b,{padding:padding(),maxZoom:18,retainPadding:false,pitch:0,bearing:0,
                            duration:reduced.matches?0:360});
  }
  function center(instant=false){
    const frame=ride?.frames[index];
    if(!follow||!frame)return;
    const p=padding();
    map.easeTo({center:frame.matched||frame.raw,zoom:Math.max(16.1,map.getZoom()),
      duration:instant||reduced.matches?0:125,offset:[(p.left-p.right)/2,(p.top-p.bottom)/2],
      easing:t=>t});
  }
  function clearRide() {
    pause();toggleFollow(false);
    if(pending){pending.abort();pending=null}
    ride=plan=null;index=0;cameraBounds(false);
    clearStops();removePin('raw');removePin('matched');drawLines();
    $('navDetails').open=false;
  }
  function close() {
    clearRide();endpoints=[null,null];opened=false;tray.hidden=true;launch.hidden=national();
  }
  function show(form) {
    clearRide();clearDetails();clearQuery();opened=true;
    $('navForm').hidden=!form;$('navRide').hidden=form;
    $('navKind').textContent=form?'Маршрут · локальный расчёт':'Тестовая поездка · симуляция';
    tray.hidden=false;launch.hidden=true;tray.scrollTop=0;
  }
  function regionChanged() {
    if(city===selected)return;
    close();city=selected;lastDemo='';
    $('navAssign').hidden=!local||national();
    if(national())return;
    samples=doc.navigation.scenarios.filter(s=>s.region===city&&valid(s));
    samples.sort((a,b)=>['city','airport','detour'].indexOf(a.id)-['city','airport','detour'].indexOf(b.id));
    $('navOpen').hidden=$('navSamples').hidden=!samples.length;
    if(!samples.length){
      $('error').textContent='Не удалось проверить маршруты для выбранной карты.';
      $('error').hidden=false;
    }
  }
  function pick(i) {
    if(!local||!marker||national()||$('detail').hidden)return;
    const xy=marker.getLngLat().toArray();
    const [w,s,e,n]=active().bounds;
    if(xy[0]<w||xy[1]<s||xy[0]>e||xy[1]>n){
      form();status('Выбери точку в пределах карты города.',true);return;
    }
    const entrance=$('detail').dataset.entrance;
    const label=entrance?$('doors').querySelector('[aria-pressed=true]')?.textContent:'';
    const address=$('description').textContent;
    const title=$('name').textContent;
    const name=(title.startsWith('Дом ')&&address?address:title)+(label?' · '+label:'');
    endpoints[i]={xy,name};form();
  }
  function updateForm() {
    for(const [i,id] of ['navA','navB'].entries()){
      const name=endpoints[i]?.name||(i?'Куда':'Откуда');
      $(id).querySelector('b').textContent=name;$(id).title=name;
    }
    const complete=endpoints.every(Boolean);
    $('navSwap').disabled=!!pending||endpoints.every(x=>!x);
    $('navCalc').disabled=!!pending||!complete;
    $('navCalc').textContent=pending?'Строим…':'Построить';
    status(pending?'Идёт поиск пути по дорожному графу.':complete?
      'Координаты обеих точек будут переданы локальному движку.':
      'Найди адрес или нажми на карту. В карточке выбери «Отсюда» для А и «Сюда» для Б.');
    setStops(endpoints.map(e=>e?.xy));
  }
  function form() {
    show(true);updateForm();
  }
  async function calculate(event) {
    event.preventDefault();
    if(!local||pending||!endpoints.every(Boolean)||national())return;
    const abort=new AbortController();pending=abort;
    const timeout=setTimeout(()=>abort.abort(),18000);
    const [origin,destination]=endpoints.map(e=>e.xy);
    const body=JSON.stringify({region:selected,graph_sha256:liveRegion(),origin,destination});
    let failure='';
    updateForm();
    try {
      const response=await fetch('/route',{method:'POST',credentials:'omit',cache:'no-store',redirect:'error',
        mode:'same-origin',referrerPolicy:'no-referrer',signal:abort.signal,headers:{'Content-Type':'application/json'},body});
      if(!response.ok){
        const reason=response.status===422?(await response.json()).error:null;
        failure=Object.hasOwn(errors,reason)?errors[reason]:'Локальный движок недоступен.';
        return;
      }
      const output=await response.json();
      if(pending!==abort)return;
      if(!valid(output)||output.id!=='custom'||!same(output.origin,origin)||!same(output.destination,destination)){
        failure='Не удалось подтвердить маршрут для этих точек и версии карты.';
        return;
      }
      pending=null;start(output);
    }catch(e){
      failure=e.name==='AbortError'?'Расчёт занял слишком много времени.':'Локальный движок недоступен.';
    }finally{
      clearTimeout(timeout);
      if(pending===abort){pending=null;updateForm();status(failure,true)}
    }
  }
  function accessText(name,offset,point) {
    const side=point?.side==='left'?'слева':point?.side==='right'?'справа':'сторона неизвестна';
    const caution=Object.hasOwn(warnings,point?.review)?warnings[point.review]:warnings.unverified;
    return name+' · '+metres(offset)+' до дороги, '+side+'. '+caution;
  }
  function choosePlan(next) {
    plan=next;
    drawLines();
    setStops([next===ride.routes[0]?ride.origin:next.geometry[0],ride.destination]);
    const description=$('navOffset');
    description.replaceChildren();
    if(plan===ride.routes[0]){
      description.append(accessText('А',plan.origin_offset_m,plan.pickup),document.createElement('br'));
    }else description.append('А · место перестроения',document.createElement('br'));
    description.append(accessText('Б',plan.destination_offset_m,plan.dropoff));
    const alt=plan.alternative;
    $('navAlt').hidden=!alt;
    if(alt)$('navAlt').textContent='Альтернатива пунктиром · '+duration(alt.duration_s)+' · '+metres(alt.distance_m);
    const list=$('navSteps');list.replaceChildren();
    for(const m of plan.maneuvers){
      const item=document.createElement('li'),distance=document.createElement('small'),name=document.createElement('span');
      distance.textContent=metres(m.at_m);
      name.textContent=turns[m.kind][0]+(m.road?' · '+m.road:'');item.append(distance,name);list.append(item);
    }
    const blocked=[plan.pickup,plan.dropoff].some(x=>x?.review==='restricted_road');
    $('navCaution').textContent=blocked?'Для остановки выбери другую дорогу.':'Остановка и проход к точкам не проверены.';
  }
  function frame(i,immediate=false) {
    if(!ride)return;
    const f=ride.frames[i];
    if(!$('navJump').hidden)$('navJump').textContent=f?.state==='rerouted'?'До смены пути':'Перестроение';
    index=i;
    if(plan!==ride.routes[f?.route??0])choosePlan(ride.routes[f?.route??0]);
    const usable=f?.matched&&['tracking','rerouted'].includes(f.state);
    const m=usable&&f.next!=null?plan.maneuvers[f.next]:null;
    const current=$('navSteps').querySelector('[aria-current]');
    const next=m?$('navSteps').children[f.next]:null;
    if(current!==next){current?.removeAttribute('aria-current');next?.setAttribute('aria-current','true')}
    const completed=f?.state==='arrived';
    const kind=m?.kind||(completed?'arrive':null);
    const waiting=f?.state==='acquiring'&&i===0;
    const signal=kind?turns[kind][0]:!f?'Обзор пути':waiting?'Маршрут готов':states[f.state];
    const arrow=$('navArrow');arrow.replaceChildren();
    if(kind){paths.navArrow=turns[kind][1];arrow.append(icon('navArrow'))}
    else arrow.append(icon('route'));
    $('navTurn').textContent=signal+(m&&f.to_next_m!=null&&f.to_next_m>=1?' через '+metres(f.to_next_m):'');
    const sub=waiting?'Запусти повтор или выбери кадр':f?.state==='rerouted'?'Показан новый путь':
      (!kind&&f?'Подсказки приостановлены':'');
    $('navStreet').textContent=m?.road||sub;
    $('navDuration').textContent=duration(f?.remaining_s??plan.duration_s);
    $('navDistance').textContent=metres(f?.remaining_m??plan.distance_m);
    if(!f)return;
    const label=f.matched?(' · '+f.confidence.toFixed(2).replace('.',',')):'';
    $('navStatus').textContent=(kind||waiting?states[f.state]:f.matched?'Привязка':'Без привязки')+label;
    $('navStatus').title='Оценка привязки к дороге от 0 до 1';
    $('navTime').textContent=stamp(f.t_ms-ride.frames[0].t_ms)+' / '+stamp(ride.frames.at(-1).t_ms-ride.frames[0].t_ms);
    seek.value=i;$('navPrev').disabled=i===0;$('navNext').disabled=i===ride.frames.length-1;
    // Keep the endpoint labels visible in the full-route overview.
    pin('raw',waiting||completed?null:f.raw);
    pin('matched',waiting||completed?null:f.matched,f.matched&&map.project(f.raw).dist(map.project(f.matched))<13);
    center(immediate);
  }
  function start(s) {
    if(!s)return;
    show(false);
    ride=s;if(s.id!=='custom')lastDemo=s.id;
    chooser.replaceChildren();
    for(const option of s.id==='custom'?[s,...samples]:samples){
      const name=option.id==='airport'?titles.airport+(city==='uz-tashkent'?' TAS':' RUH'):titles[option.id];
      chooser.add(new Option(name,option.id,false,s.id===option.id));
    }
    $('navEdit').hidden=!local;
    $('navEdit').textContent=s.id==='custom'?'Изменить':'Свой путь';
    const count=s.frames.length;
    seek.max=Math.max(0,count-1);$('navPlayer').hidden=count<2;
    const reroute=s.frames.findIndex(f=>f.state==='rerouted');
    $('navJump').hidden=reroute<0;
    $('navJump').onclick=()=>{pause();toggleFollow(true);frame(index===reroute?Math.max(0,reroute-1):reroute,true)};
    frame(0);fit();
  }
  function tick(now) {
    if(!ride||!frameRequest)return;
    const target=timeStart+(now-clockStart)*Number($('navSpeed').value);
    let i=index;
    while(i+1<ride.frames.length&&ride.frames[i+1].t_ms<=target)i++;
    if(i!==index)frame(i);
    if(i+1===ride.frames.length)pause();
    else frameRequest=requestAnimationFrame(tick);
  }
  function play() {
    if(frameRequest){pause();return}
    if(!ride||ride.frames.length<2)return;
    if(index===ride.frames.length-1)frame(0,true);
    if(index===0){toggleFollow(true);center(true)}
    timeStart=ride.frames[index].t_ms;clockStart=performance.now();
    playLabel(true);frameRequest=requestAnimationFrame(tick);
  }
  $('navFrom').onclick=()=>pick(0);$('navTo').onclick=()=>pick(1);
  $('navForm').onsubmit=calculate;
  $('navSwap').onclick=()=>{if(!pending){endpoints.reverse();updateForm()}};
  for(const id of ['navA','navB'])$(id).onclick=()=>{$('query').focus();$('query').select()};
  $('navClose').onclick=close;
  $('navOpen').onclick=$('navSamples').onclick=()=>start(samples.find(s=>s.id===lastDemo)||samples[0]);
  $('navBuild').onclick=$('navEdit').onclick=form;
  chooser.onchange=()=>start(samples.find(s=>s.id===chooser.value));
  $('navPrev').onclick=()=>{pause();frame(Math.max(0,index-1),true)};
  $('navNext').onclick=()=>{pause();frame(Math.min(ride.frames.length-1,index+1),true)};
  $('navPlay').onclick=play;
  $('navSpeed').onchange=()=>{if(frameRequest){pause();play()}};
  seek.oninput=()=>{pause();frame(Number(seek.value),true)};
  $('navFollow').onclick=()=>{toggleFollow(!follow);center(true)};
  $('navFit').onclick=fit;
  $('navDetails').ontoggle=()=>{if($('navDetails').open)pause()};
  $('home').addEventListener('click',close);
  document.addEventListener('visibilitychange',()=>{if(document.hidden)pause()});
  document.addEventListener('keydown',e=>{if(e.key==='Escape'&&opened&&!$('info').open)close()});
  $('query').addEventListener('focus',pause);
  map.on('dragstart',()=>toggleFollow(false));
  map.on('move',regionChanged);
  map.on('style.load',()=>{regionChanged();drawLines()});
  new MutationObserver(()=>{
    if(!$('detail').hidden){
      pause();toggleFollow(false);
      if(pending){pending.abort();pending=null;updateForm()}
    }
  }).observe($('detail'),{attributes:true,attributeFilter:['hidden']});
  regionChanged();
}
