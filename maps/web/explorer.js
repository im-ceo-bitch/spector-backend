'use strict';
const byId = id => document.getElementById(id);
const paths = {
  down:'M6 9l6 6 6-6',search:'M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 0 1 15 0ZM16 16l5 5',
  x:'M6 6l12 12M6 18 18 6',layers:'m12 3 10 5-10 5L2 8Zm-10 9 10 5 10-5M2 16l10 5 10-5',
  moon:'M20.5 14.5A9 9 0 0 1 9.4 3.2 9 9 0 1 0 20.5 14.5Z',
  sun:'M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0ZM12 2v2M2 12h2m8 8v2m8-10h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5',
  plus:'M5 12h14M12 5v14',minus:'M5 12h14',home:'M4 12a8 8 0 1 1 16 0 8 8 0 0 1-16 0ZM12 1v4m0 14v4M1 12h4m14 0h4M10 12a2 2 0 1 1 4 0 2 2 0 0 1-4 0Z',
  route:'M7 5H5a2 2 0 1 0 2 2V5h9a3.5 3.5 0 0 1 0 7H8a3.5 3.5 0 0 0 0 7h9m-1-3 3 3-3 3',
  info:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM12 11v5m0-9v.5',
  pin:'M20 10c0 5-8 12-8 12s-8-7-8-12a8 8 0 1 1 16 0ZM15 10a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z',
  copy:'M8 8h12v13H8zM4 16V4h11', check:'m4 12 5 5L20 6'
};
function icon(name) {
  const svg=document.createElementNS('http://www.w3.org/2000/svg','svg');
  svg.setAttribute('viewBox','0 0 24 24');svg.setAttribute('class','sym');svg.setAttribute('aria-hidden','true');
  const line=document.createElementNS(svg.namespaceURI,'path');line.setAttribute('d',paths[name]);svg.append(line);
  return svg;
}
document.querySelectorAll('[data-i]').forEach(x=>x.replaceWith(icon(x.dataset.i)));
document.querySelectorAll('button[title]').forEach(x=>x.setAttribute('aria-label',x.title));
const regions = {
 'uz-tashkent':{label:'Ташкент',hint:'Узбекистан · TAS',lang:'ru',zoom:15.4},
 'sa-riyadh-ruh':{label:'Эр-Рияд',hint:'Саудовская Аравия · RUH',lang:'ar',zoom:15.4},
 'sa-national':{label:'Вся страна',hint:'Саудовская Аравия · обзор',lang:'ar',zoom:4.5}
};
const localeNames={ru:'Русский',en:'English','uz-Latn':'O‘zbekcha','uz-Cyrl':'Ўзбекча',ar:'العربية'};
const kinds={settlement:'Населённый пункт',city:'Город',town:'Город',village:'Посёлок',hamlet:'Поселение',airport:'Аэропорт',hospital:'Больница',shopping:'Магазин',hotel:'Гостиница',transport:'Транспорт',worship:'Религиозный объект',road:'Улица',mapped_taxi_stand:'Стоянка такси',taxi_stand:'Стоянка такси',mapped_entrance:'Вход'};
const groups={buildings:'Здания',addresses:'Номера домов',places:'Места и транспорт',roads:'Названия улиц',paths:'Пешеходные дорожки'};
const flags=Object.fromEntries(Object.keys(groups).map(k=>[k,true]));
const menus={region:'regionList',language:'locales',layers:'filters'};
let map,gl,doc,selected='uz-tashkent',dark=false,marker,routeShown=false,previousCamera,ready=false, timer;
const active = () => doc.regions[selected];
const national=()=>selected==='sa-national';
const locale=()=>regions[selected].lang;
const isi=()=>matchMedia('(max-width:650px)').matches;
function dismiss(keep) {
  clearTimeout(timer);
  for(const [button,menu] of Object.entries(menus)) {
    if(menu!==keep){byId(menu).hidden=true;byId(button).setAttribute('aria-expanded','false')}
  }
  if(keep!=='results')byId('results').hidden=true;
}
for(const [k,v] of Object.entries(menus))byId(k).onclick=()=>{
  const show=byId(v).hidden;dismiss();
  if(show){byId(v).hidden=false;byId(k).setAttribute('aria-expanded','true')}
};
function row(parent,name,desc,current,fn) {
  const b=document.createElement('button');b.className='row'+(current?' active':'');
  b.append(icon(current?'check':'pin'));
  const t=document.createElement('span');t.dir='auto';t.textContent=name;
  if(desc){const small=document.createElement('small');small.dir='auto';small.textContent=desc;t.append(small)}
  b.append(t);b.onclick=()=>{dismiss();fn()};byId(parent).append(b);
}
function clearDetails() {
  if(marker){marker.remove();marker=null}
  byId('detail').hidden=true;
  markBuilding(null,false);
  delete byId('detail').dataset.key;
  delete byId('detail').dataset.entrance;
  for(const k of ['facts','doors','source','accessNote','neighbors'])byId(k).replaceChildren();
  for(const k of ['doorList','around','neighbors'])byId(k).hidden=true;
  byId('around').setAttribute('aria-expanded','false');byId('around').onclick=null;
}
function showInfo(name,kind,description,coords) {
  clearDetails();byId('category').textContent=kind;
  byId('name').textContent=name;byId('description').textContent=description;
  byId('detail').hidden=false;byId('detail').scrollTop=0;byId('coord').hidden=!coords;
  if(!coords)return;
  const el=document.createElement('div');el.className='marker';
  marker=new gl.Marker({element:el}).setLngLat(coords).addTo(map);
  const xy=coords[1].toFixed(6)+', '+coords[0].toFixed(6);
  const copy=byId('coord');copy.replaceChildren(xy,icon('copy'));
  copy.onclick=async()=>{
    try {await navigator.clipboard.writeText(xy);copy.replaceChildren(xy,icon('check'))}
    catch {const r=document.createRange();r.selectNodeContents(copy);const s=window.getSelection();s.removeAllRanges();s.addRange(r)}
  };
}
function group(layer) {
  if(layer.id==='road-labels')return 'roads';
  if(layer.id.startsWith('footpaths'))return 'paths';
  const source=layer['source-layer'];
  if(source==='supplement')return 'buildings';
  if(source==='places' || source==='overture_places')return 'places';
  if(source==='buildings'||source==='addresses')return source;
  return null;
}
function applyVisibility() {
  if(!ready || !map.getStyle())return;
  for(const layer of map.getStyle().layers) {
    const key=group(layer);if(!key)continue;
    const visible=flags[key] && !(key==='buildings' && layer.type==='fill-extrusion' && map.getPitch()<10);
    map.setLayoutProperty(layer.id,'visibility',visible?'visible':'none');
  }
}
function updateMenus(){
  byId('region').querySelector('span').textContent=regions[selected].label;
  byId('regionList').replaceChildren();byId('locales').replaceChildren();
  for(const [id,item] of Object.entries(regions)){
    row('regionList',id==='sa-national'?'Саудовская Аравия':item.label,
      id==='sa-national'?'Обзор страны':(doc.compact?'Центр · 4 × 4 км':item.hint),id===selected,()=>switchCity(id));
  }
  for(const lang of Object.keys(active().styles).filter(k=>!k.endsWith('-dark'))) {
    row('locales',localeNames[lang]||lang,'',lang===locale(),()=>{
      regions[selected].lang=lang;refreshStyle();
    });
  }
  byId('language').textContent=({'uz-Latn':'UZ','uz-Cyrl':'ЎЗ'}[locale()]||locale().toUpperCase());
  byId('query').placeholder=national()?'Город или посёлок':active().cards?'Адрес, улица или место':'Улица или место';
  byId('route').hidden=!active().route;
  byId('route').classList.toggle('on',routeShown);
  byId('route').querySelector('span').textContent=routeShown?'Скрыть маршрут':'Маршрут в аэропорт';
  byId('about').querySelector('span').textContent=national()?'© OpenStreetMap':'© OpenStreetMap · Overture';
  byId('layers').hidden=national();byId('pitch').hidden=national();
  byId('scope').textContent=(national()?'Обзор Саудовской Аравии до масштаба 10. Для подробной карты Эр-Рияда выбери город в меню.':
    (doc.compact?'Фрагмент центра 4 × 4 км. ':'Пилотная зона города и аэропорта. ')+
    'Высота зданий и номера показаны только при наличии данных. '+
    (active().cards?'Часть контуров получена машинным распознаванием. Данные о местах, входах, адресах и контактах могут быть неполными или устаревшими. Расстояния до соседей указаны по прямой. ':'Поиск по локальному списку названий. '))+
    'Данные за декабрь 2026 года. Инженерная версия для просмотра, без навигации и пробок.';
  byId('credit').textContent=active().tilejson.attribution;
}
function routeLayers(style) {
  const line=active().route.coordinates;
  const features=[{type:'Feature',properties:{},geometry:{type:'LineString',coordinates:line}},
    ...[line[0],line.at(-1)].map((c,i)=>({type:'Feature',geometry:{type:'Point',coordinates:c},properties:{end:i}}))];
  style.sources.journey={type:'geojson',data:{type:'FeatureCollection',features}};
  const routeLine=(id,color,width)=>({id,source:'journey',type:'line',filter:['==',['geometry-type'],'LineString'],
    layout:{'line-cap':'round','line-join':'round'},paint:{'line-color':color,'line-width':width}});
  const first=style.layers.findIndex(l=>l.type==='symbol');
  style.layers.splice(first,0,routeLine('outline-trip',dark?'#162032':'#ffffff',9),routeLine('trip',dark?'#51d6fc':'#1968e3',5.5));
  style.layers.push({id:'endpoints',source:'journey',type:'circle',filter:['==',['geometry-type'],'Point'],
    paint:{'circle-radius':7,'circle-color':['case',['==',['get','end'],1],'#e14939','#087767'],'circle-stroke-color':'#fff','circle-stroke-width':3}});
}
function styleData(){
  const style=structuredClone(active().styles[locale()+(dark?'-dark':'')]);
  supplementStyle(style);
  if(routeShown)routeLayers(style);
  for(const layer of style.layers){
    const g=group(layer);
    if(g && (!flags[g] || (layer.type==='fill-extrusion' && (!map || map.getPitch()<10)))) {
       layer.layout??={};layer.layout.visibility='none';
    }
  }
  return style;
}
function refreshStyle(){
  dismiss();updateMenus();
  if(!map)return;
  ready=false;map.setStyle(styleData(),{diff:false});
}
function currentCamera(){
  return {center:map.getCenter().toArray(),zoom:map.getZoom(),pitch:map.getPitch(),bearing:map.getBearing()};
}
function openHome(){
  map.stop();
  if(national())map.fitBounds(active().bounds,{duration:0,padding:10,maxZoom:7});
  else map.jumpTo({center:active().center,zoom:regions[selected].zoom,bearing:0,pitch:0});
}
function switchCity(id){
  if(id===selected)return;
  map.stop();clearTimeout(timer);selected=id;routeShown=false;previousCamera=null;clearDetails();clearQuery();byId('error').hidden=true;
  map.setMaxBounds(null);map.setMinZoom(0);map.setMaxZoom(national()?10:20);
  map.jumpTo({center:active().center,zoom:regions[id].zoom,bearing:0,pitch:0});
  if(!national())map.setMaxBounds(active().bounds);
  else map.setMaxBounds([24,9,66,40]);
  refreshStyle();openHome();
}
function toggleRoute(){
  if(!active().route)return;
  const r=active().route;
  if(routeShown){
    routeShown=false;clearDetails();refreshStyle();
    if(previousCamera)map.easeTo({...previousCamera,duration:400});
    previousCamera=null;return;
  }
  previousCamera=currentCamera();routeShown=true;refreshStyle();
  showInfo(r.from_name+' → '+r.to_name,'Пример поездки · '+(r.distance_m/1000).toFixed(1).replace('.',',')+' км',
    'Линия по дорогам Spector. Точка посадки не проверена.');
  const bounds=r.coordinates.reduce((b,p)=>b.extend(p),new gl.LngLatBounds());
  const underCard=Math.ceil(innerHeight-byId('detail').getBoundingClientRect().top)+35;
  const padding=isi()?{top:150,bottom:Math.min(underCard,innerHeight-275),left:42,right:78}:{top:95,bottom:95,left:390,right:95};
  if(innerHeight<530){padding.bottom=52;padding.top=45}
  if(innerHeight>=530 && innerWidth>650 && innerWidth<810)padding.bottom=underCard;
  if(innerWidth<810)padding.left=44;
  map.fitBounds(bounds,{pitch:0,bearing:0,padding,duration:650,retainPadding:false});
}
function normalize(s){return s.normalize('NFKD').toLowerCase().replace(/[\u0300-\u036f\u064b-\u065f\u0670\u0640'‘’ʻʼ‛`]/gu,'').replace(/[^\p{L}\p{N}]+/gu,' ').trim()}
function results(){
  const raw=byId('query').value.trim(),query=normalize(raw),other=folded(raw);
  byId('clear').hidden=!byId('query').value;
  dismiss();const panel=byId('results');panel.replaceChildren();
  const dir=directory();
  function hint(message){
    const t=document.createElement('div');t.className='heading';t.textContent=message;panel.append(t);
  }
  if(!query){
    if(!dir.samples.length || raw)return;
    panel.hidden=false;hint('Попробуй на карте');
    for(const r of dir.samples)row('results',r.name,kindLabel(r.kind),false,()=>openRow(r));
    return;
  }
  const found=addressMatches(raw,dir);
  const phrase=other.length>=5 && /\p{L}/u.test(other)?proseKey(raw):null;
  for(const r of dir.names){
    let best=5,label=r.name;
    for(const [i,t] of r.terms.entries()){
      const at=t.indexOf(query);
      let score=at===0?(t===query?0:1):(at!==-1?(t[at-1]===' '?2:3):5);
      if(score>0 && other && r.alt[i].includes(other))score=Math.min(score,r.alt[i]===other?0.5:3.5);
      if(score<best){best=score;label=r.labels[i]}
    }
    if(best<5)found.push({r,best,label});
    else if(phrase && r.addressText?.includes(phrase))found.push({r,best:4,label,byAddress:true});
  }
  found.sort((a,b)=>a.best-b.best||a.r.name.length-b.r.name.length);
  panel.hidden=false;
  if(!found.length)hint('Совпадений нет. Проверь название и номер или попробуй другой язык.');
  for(const {r,label,byAddress} of found.slice(0,8)){
    const extra=r.kind==='address' && active().cards?.entrances[r.id]?.length?'Есть вход':
      label!==r.name?r.name:active().cards?.places[r.id]?.address_text;
    row('results',label,[kindLabel(r.kind),byAddress?'В описании адреса':'',extra].filter(Boolean).join(' · '),false,()=>openRow(r,label));
  }
}
function clearQuery(){clearTimeout(timer);byId('query').value='';byId('clear').hidden=true;dismiss()}
function inspect(e) {
  clearTimeout(timer);dismiss();byId('query').blur();
  const p=e.point;
  const radius=isi()?12:7;
  const hits=map.queryRenderedFeatures([[p.x-radius,p.y-radius],[p.x+radius,p.y+radius]]);
  const point=e.lngLat.toArray();
  const named=x=>x.properties['name_'+locale()]||x.properties.name||x.properties[locale()==='en'?'name_ar':'name_en'];
  const direct=map.queryRenderedFeatures(p);
  const building=direct.find(x=>x.sourceLayer==='buildings')||direct.find(x=>x.sourceLayer==='supplement');
  const focus=direct.find(x=>x.sourceLayer==='addresses' && (!building || building.properties.osm_id===x.properties.osm_id))||
    direct.find(x=>x.geometry.type==='Point' && x.sourceLayer!=='addresses' && named(x))||
    building||hits.find(x=>x.geometry.type==='Point' && named(x))||
    hits.find(x=>x.sourceLayer==='roads' && named(x))||hits.find(x=>x.sourceLayer==='roads')||
    direct.find(x=>x.sourceLayer==='water');
  if(!focus && active().cards){showCard(null,'Точка на карте','Координаты',point,['Выбери «Рядом», чтобы найти адреса и места в пределах 75 м.']);return}
  if(!focus){showInfo('Точка на карте','Координаты','Нет данных о выбранном объекте.',point);return}
  const group=focus.sourceLayer,v=focus.properties;
  const coords=focus.geometry.type==='Point'?focus.geometry.coordinates.slice(0,2):point;
  const info=v.source_id?'Overture Maps':'OpenStreetMap';
  const desc=[];
  if(v.height_m)desc.push('Высота '+v.height_m+' м');
  if(v.bridge===true)desc.push('Мост');
  if(v.tunnel===true)desc.push('Тоннель');
  const id=v.source_id||v.osm_id;
  if(active().cards && group==='supplement'){
    showCard(null,'Контур здания','Здание',coords,['Расчётный контур · Microsoft / Overture']);
    markBuilding(v.source_id,true);return;
  }
  if(active().cards && (group==='addresses' || group==='buildings')){
    const a=active().cards.addresses[id],place=active().cards.places[id];
    const name=place?.name||(a?'Дом '+a[3]:group==='addresses'?'Номер на карте':'Контур здания');
    showCard(id,name,group==='addresses'?'Номер дома':'Здание',coords,desc,true);return;
  }
  if(active().cards && (group==='places'||group==='overture_places')){
    if(!active().cards.places[id])desc.push(info);
    showCard(id,named(focus)||active().cards.places[id]?.name,kindLabel(v.class),coords,desc);return;
  }
  desc.push(info);
  let name=named(focus),cat=kinds[v.class]||'Место';
  if(group==='addresses'){cat='Номер дома';name='Дом '+v.number}
  if(group==='buildings'){
    cat='Здание';name='Контур здания';
    // Only an exact OSM identity links a house number to a building.
    // Never turn the nearest unrelated address into this building's address.
    const record=flags.addresses && map.getLayer('house-numbers') && map.querySourceFeatures('spector',
       {sourceLayer:'addresses',filter:['==',['get','osm_id'],v.osm_id]})[0];
    if(record)name='Дом '+record.properties.number;
    else desc.unshift('Нет связанного номера в загруженных слоях');
  }
  if(group==='roads'){cat='Дорога';name=name||'Участок дороги'}
  if(group==='water'){cat='Вода';name=name||'Водоём'}
  if(active().cards)showCard(null,name||cat,cat,coords,desc);
  else showInfo(name||cat,cat,desc.join(' · '),coords);
}
function bytes(s){
  if(typeof Uint8Array.fromBase64==='function')return Uint8Array.fromBase64(s);
  const raw=atob(s), out=new Uint8Array(raw.length);
  for(let i=0;i<raw.length;i++)out[i]=raw.charCodeAt(i);
  return out;
}
async function protocol(request,abort) {
  const url=new URL(request.url),r=doc.regions[url.hostname];
  if(!r)throw Error('Неизвестная карта');
  if(abort?.signal.aborted)throw new DOMException('Cancelled','AbortError');
  const path=url.pathname.slice(1);
  if(path.startsWith('tiles/')||path.startsWith('supplement/')){
    const key=path.slice(path.indexOf('/')+1).replace(/\.pbf$/,'');
    const t=(path.startsWith('tiles/')?r.tiles:r.supplement)[key];
    if(!t)return {data:new ArrayBuffer(0)};
    const body=new Blob([bytes(t)]).stream().pipeThrough(new DecompressionStream('gzip'));
    return {data:await new Response(body).arrayBuffer()};
  }
  const raw=path.startsWith('glyphs/')?r.glyphs[path.split('/').at(-1)]:r.sprites[path];
  if(!raw)throw Error('Ресурс отсутствует: '+path);
  const data=bytes(raw);
  if(path.endsWith('.json'))return {data:JSON.parse(new TextDecoder().decode(data))};
  return {data:data.buffer};
}
function initControls() {
  let target;
  function step(delta){
    target=Math.max(map.getMinZoom(),Math.min(map.getMaxZoom(),(map.isZooming() && target!=null?target:map.getZoom())+delta));
    map.easeTo({zoom:target,duration:240});
  }
  byId('plus').onclick=()=>step(1);byId('minus').onclick=()=>step(-1);
  map.on('zoomend',()=>{if(!map.isMoving())target=null});
  byId('home').onclick=()=>{if(routeShown)toggleRoute();clearDetails();clearQuery();openHome()};
  byId('compass').onclick=()=>map.easeTo({bearing:0,pitch:0,duration:400});
  byId('pitch').onclick=()=>{
    const tilted=map.getPitch()>10;
    map.easeTo({pitch:tilted?0:53,bearing:tilted?0:-21,zoom:tilted||routeShown?map.getZoom():Math.max(16.9,map.getZoom()),duration:520});
  };
  byId('theme').onclick=()=>{
    dark=!dark;document.body.classList.toggle('dark',dark);
    byId('theme').setAttribute('aria-pressed',String(dark));byId('theme').replaceChildren(icon(dark?'sun':'moon'));
    refreshStyle();
  };
  for(const [id,name] of Object.entries(groups)){
    const lbl=document.createElement('label'),box=document.createElement('input');
    box.type='checkbox';box.id='toggle-'+id;box.checked=true;
    box.onchange=()=>{flags[id]=box.checked;applyVisibility()};
    lbl.append(box,name);byId('filters').append(lbl);
  }
  byId('route').onclick=toggleRoute;byId('close').onclick=clearDetails;
  byId('query').oninput=()=>{clearTimeout(timer);byId('results').hidden=true;timer=setTimeout(results,90)};
  byId('query').onfocus=()=>{if(isi())clearDetails();results()};
  byId('query').onkeydown=e=>{
    if(e.key==='Enter' && byId('query').value.trim()){clearTimeout(timer);results();byId('results').querySelector('button')?.click()}
    if(e.key==='ArrowDown'){e.preventDefault();byId('results').querySelector('button')?.focus()}
  };
  byId('results').onpointerdown=()=>clearTimeout(timer);
  byId('clear').onclick=()=>{clearQuery();clearDetails();byId('query').focus()};
  byId('about').onclick=()=>{dismiss();byId('info').showModal()};
  byId('dismiss').onclick=()=>byId('info').close();
  document.addEventListener('keydown', e=>{if(e.key==='Escape' && !byId('info').open){dismiss();clearDetails();byId('query').blur()}});
  document.addEventListener('pointerdown', e=>{if(!e.target.closest('.menu,#region,#language,#layers,.search,#results'))dismiss()});
}
function updateCamera(){
  byId('zoom').textContent='z '+map.getZoom().toFixed(1);
  byId('compass').firstElementChild.style.transform='rotate('+(-map.getBearing())+'deg)';
  byId('pitch').setAttribute('aria-pressed',String(map.getPitch()>10));
}
async function main(){
  gl=await window.maplibreReady;
  if(!window.DecompressionStream)throw Error('В браузере недоступна распаковка тайлов.');
  const node=byId('snapshot');doc=JSON.parse(node.textContent);node.remove();
  byId('licenses').textContent=byId('maplibre-licenses').textContent+'\n'+doc.notices;
  gl.addProtocol('spector',protocol);updateMenus();
  map=new gl.Map({container:'map',style:styleData(),center:active().center,zoom:regions[selected].zoom,
    maxZoom:20,maxPitch:60,maxBounds:active().bounds,attributionControl:false,fadeDuration:120,
    renderWorldCopies:false,locale:{'ScaleControl.Meters':'м','ScaleControl.Kilometers':'км'}});
  map.addControl(new gl.ScaleControl({unit:'metric',maxWidth:80}),'bottom-left');
  map.on('style.load',()=>{ready=true;applyVisibility()});
  map.on('click',inspect);map.on('dragstart',dismiss);map.on('pitchend',applyVisibility);
  map.on('move',updateCamera);map.on('idle',()=>{byId('boot').hidden=true;updateCamera()});
  map.on('error',e=>{
    if(e.error?.name==='AbortError')return;
    console.error(e.error);byId('boot').hidden=true;byId('error').hidden=false;
    byId('error').textContent='Не удалось отобразить часть карты. '+(e.error?.message||'');
  });
  initControls();updateCamera();
}
main().catch(e=>{
  console.error(e);
  byId('boot').textContent='Открой скачанный файл в актуальном Chrome или Edge с WebGL 2. '+e.message;
});
