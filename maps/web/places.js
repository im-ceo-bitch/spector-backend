'use strict';
// The offline directory and the server have separate indexes. Only an exact
// source key may enrich a card. Nearby objects are independent results.
const directoryCache=new Map();
const placeKinds={
  restaurant:'Ресторан',coffee_shop:'Кофейня',cafe:'Кафе',fast_food_restaurant:'Быстрое питание',
  casual_eatery:'Кафе',pharmacy_and_drug_store:'Аптека',bank_or_credit_union:'Банк',
  shopping_mall:'Торговый центр',muslim_place_of_worship:'Мечеть',automotive_service:'Автосервис',
  gas_station:'АЗС',museum:'Музей',library:'Библиотека',dental_clinic:'Стоматология',gym:'Спортзал',
  park:'Парк',place_of_learning:'Образование',outpatient_care_facility:'Клиника',address:'Адрес',
  fire_station:'Пожарная часть',police_station:'Полиция',convenience_store:'Магазин',
  electronics_store:'Электроника',fashion_and_apparel_store:'Магазин одежды'
};
function kindLabel(kind){return kinds[kind]||placeKinds[kind]||'Место'}
function folded(text){
  const uz={а:'a',б:'b',в:'v',г:'g',д:'d',е:'e',ё:'yo',ж:'j',з:'z',и:'i',й:'y',к:'k',
    л:'l',м:'m',н:'n',о:'o',п:'p',р:'r',с:'s',т:'t',у:'u',ф:'f',х:'x',ц:'ts',ч:'ch',
    ш:'sh',ъ:'',ь:'',э:'e',ю:'yu',я:'ya',ў:'o',ғ:'g',қ:'q',ҳ:'h'};
  const raw=selected==='uz-tashkent'?text.toLowerCase().replace(/[а-яёўғқҳ]/gu,c=>uz[c]):text;
  return normalize(raw.replace(/[٠-٩۰-۹]/gu,d=>String(d.charCodeAt(0)&15)));
}
// Text from a directory can locate a business, never identify a building.
// Preserve separators in compound numbers when matching prose.
function proseKey(s){
  return ' '+folded(s.replace(/(\p{N})\s*([/-])\s*(?=[\p{N}\p{L}])/gu,(_,n,sep)=>
    n+(sep==='/'?'fraction':'range')))+' ';
}
function streetKey(s){
  return folded(s).split(' ').filter(t=>!['kochasi','kocha','ul','ulitsa','дом','dom','street','شارع'].includes(t)).join(' ');
}
function numberKey(s){
  return s.normalize('NFKC').toLowerCase().replace(/[٠-٩۰-۹]/gu,d=>String(d.charCodeAt(0)&15))
    .replace(/\s*([/-])\s*/gu,'$1').replace(/\s+/gu,'');
}
function addressName(cards,a){return a[2]==null?'Дом '+a[3]:cards.streets[a[2]]+', '+a[3]}
function cell(lon,lat){return Math.floor(lon*1000)*100000+Math.floor(lat*1000)}
function directory(){
  if(directoryCache.has(selected))return directoryCache.get(selected);
  const cards=active().cards, names=[], indexed=new Set(), grid=new Map(), samples=[];
  const addPoint=(id,x,y)=>{
    const k=cell(x,y);
    if(!grid.has(k))grid.set(k,[]);
    grid.get(k).push(id);
  };
  const addName=(name,x,y,kind,aliases,id)=>{
    if(id)indexed.add(id);
    const labels=Array.from(new Set([name,...aliases,...(cards?.places[id]?.aliases||[])]));
    const text=cards?.places[id]?.address_text;
    names.push({name,x,y,kind,id,labels,terms:labels.map(normalize),alt:labels.map(folded),
      addressText:text?proseKey(text):null});
  };
  for(const r of active().index)addName(...r);
  const streets=(cards?.streets||[]).map(name=>({key:streetKey(name),ids:[]}));
  if(cards){
    for(const id in cards.addresses){
      const a=cards.addresses[id];addPoint(id,a[0],a[1]);
      if(a[2]!=null){
        streets[a[2]].ids.push(id);
        if(!samples.length && cards.entrances[id]?.length)samples.push(addressRow(id,a));
      }
    }
    if(!samples.length){
      const id=streets.find(s=>s.ids.length)?.ids[0];
      if(id)samples.push(addressRow(id,cards.addresses[id]));
    }
    for(const [id,p] of Object.entries(cards.places)){
      if(!cards.addresses[id])addPoint(id,p.lon,p.lat);
      if(!indexed.has(id))addName(p.name||kindLabel(p.category),p.lon,p.lat,p.category,p.aliases||[],id);
    }
    for(const test of [p=>p.website && p.phone && p.name,p=>p.category==='taxi_stand']){
      const r=names.find(n=>cards.places[n.id] && test(cards.places[n.id]));
      if(r)samples.push(r);
    }
  }
  const result={names,streets,grid,samples};
  directoryCache.set(selected,result);
  return result;
}
function addressRow(id,a){return {id,x:a[0],y:a[1],name:addressName(active().cards,a),kind:'address'}}
function addressMatches(raw,dir){
  if(!active().cards)return [];
  // House identifiers stay atomic: a search for 12 must never select 12A or 12/1.
  const m=raw.trim().match(/^(.+?)[,\s]+(?:дом\s*|№\s*)?(\p{N}+[\p{L}]?(?:[/-][\p{L}\p{N}]+)*)$/iu);
  if(!m)return [];
  const street=streetKey(m[1]),number=numberKey(m[2]),hits=[];
  if(!street)return hits;
  for(const s of dir.streets){
    if(!s.key.includes(street))continue;
    for(const id of s.ids){
      const a=active().cards.addresses[id];
      if(numberKey(a[3])!==number)continue;
      const r=addressRow(id,a);
      hits.push({r,label:r.name,best:s.key===street?-2:1.5});
    }
  }
  return hits;
}
function pointRow(cards,id){
  const p=cards.places[id];
  return p?{id,x:p.lon,y:p.lat,kind:p.category,name:p.name||kindLabel(p.category)}:addressRow(id,cards.addresses[id]);
}
function nearby(point,exclude){
  const cards=active().cards,{grid}=directory(),key=cell(...point),hits=[],origin=new gl.LngLat(...point);
  // Within the two pilot extents the smallest cell side exceeds 80 metres.
  for(let i=-1;i<=1;i++)for(let j=-1;j<=1;j++){
    for(const id of grid.get(key+i*100000+j)||[]){
      if(id===exclude)continue;
      const r=pointRow(cards,id);
      const metres=origin.distanceTo(new gl.LngLat(r.x,r.y));
      if(metres<=75)hits.push({r,metres});
    }
  }
  return hits.sort((a,b)=>a.metres-b.metres).slice(0,3);
}
function cardFocus(coords,zoom){
  const box=byId('detail').getBoundingClientRect();
  const offset=isi()?[0,Math.min(0,(125+box.top-innerHeight)/2)]:[Math.max(0,(box.right+55-innerWidth/2)),0];
  map.easeTo({center:coords,offset,zoom,duration:430,pitch:0,bearing:0});
}
function openRow(r,label=r.name){
  byId('query').blur();
  const xy=[r.x,r.y];
  if(active().cards && r.id){
    const address=active().cards.addresses[r.id];
    showCard(r.id,r.kind==='address'?'Дом '+address[3]:label,kindLabel(r.kind),xy,[],r.kind==='address');
  }else{
    showInfo(label,kindLabel(r.kind),r.kind==='road'?'Одна точка на улице · OpenStreetMap':'OpenStreetMap',xy);
  }
  cardFocus(xy,national()?9.65:r.kind==='address'?18.3:17.3);
}
function fact(title,value){
  const line=document.createElement('div');line.className='fact';
  const key=document.createElement('span'),val=document.createElement('bdi');
  key.textContent=title;val.textContent=value;
  line.append(key,val);byId('facts').append(line);
}
function showCard(id,name,kind,xy,notes=[],isAddress=false,door=null){
  const data=active().cards,p=data.places[id],a=data.addresses[id],doors=data.entrances[id]||[];
  const category=p&&!isAddress?kindLabel(p.category):kind;
  const parts=[];
  if(a)parts.push(a[2]==null?(name==='Дом '+a[3]?'Улица не указана':'Дом '+a[3]+' · улица не указана'):addressName(data,a));
  else if(p?.address_text)parts.push(p.address_text);
  else if(isAddress || kind==='Здание')parts.push('Адрес не указан');
  parts.push(...notes);
  showInfo(name||p?.name||category,category,parts.join(' · '),door?door.slice(1,3):xy);
  const panel=byId('detail');panel.dataset.key=id||'';
  if(id && /^(way|relation):/.test(id))markBuilding(id,false);
  if(p?.address_text&&!a)fact('Адрес','По данным справочника, без проверки');
  if(p?.hours)fact('График',p.hours);
  if(p?.phone)fact('Телефон',p.phone);
  if(p?.website)fact('Сайт',p.website.replace(/^https?:\/\//i,'').replace(/\/$/,''));
  if(doors.length){
    byId('doorList').hidden=false;
    for(const [i,d] of doors.entries()){
      const b=document.createElement('button');
      b.textContent=(d[3]==='main_entrance'?'Главный вход':'Вход')+(doors.length>1?' '+(i+1):'');
      b.setAttribute('aria-pressed',String(door===d));
      b.onclick=()=>{
        const next=door===d?null:d;
        showCard(id,name,kind,xy,notes,isAddress,next);
        cardFocus(next?next.slice(1,3):xy,18.9);
      };
      byId('doors').append(b);
    }
  }
  if(door || p?.category==='taxi_stand'){
    const linked=door?data.access?.[id]?.[door[0]]:undefined;
    const access=linked===true?'У входа найден возможный подъезд. ':
      linked===false?'Для этого входа подъезд не найден в выборке. ':'Метка у входа. ';
    byId('accessNote').textContent=(door?access:'Стоянка отмечена на карте. ')+'Проход и возможность остановки не проверены.';
  }
  if(door)panel.dataset.entrance=door[0];
  const point=door?door.slice(1,3):xy;
  const provider=p?.provider || (id?.includes(':')?'OpenStreetMap':'');
  byId('source').textContent=provider.replace('; ',' · ');
  byId('around').hidden=false;
  byId('around').onclick=()=>{
    const list=byId('neighbors');list.hidden=!list.hidden;
    byId('around').setAttribute('aria-expanded',String(!list.hidden));
    if(list.hidden)return;
    list.replaceChildren();
    const hits=nearby(point,id);
    if(!hits.length)list.textContent='В пределах 75 м нет других адресов или мест в справочнике.';
    for(const {r,metres} of hits){
      row('neighbors',r.name,kindLabel(r.kind)+' · ≈ '+Math.round(metres)+' м',false,()=>openRow(r));
    }
    panel.scrollTop=panel.scrollHeight;
  };
}
function outlineFilter(estimated){
  const feature=estimated?'source_id':'osm_id',d=byId('detail').dataset;
  const id=estimated?d.estimate:d.osm;
  return ['==',['get',feature],id||''];
}
function markBuilding(id,estimated){
  const d=byId('detail').dataset;
  if(!id && !d.estimate && !d.osm)return;
  delete d.estimate;delete d.osm;
  if(id)d[estimated?'estimate':'osm']=id;
  if(!ready)return;
  for(const est of [false,true]){
    const layer=est?'outline-estimate':'outline-building';
    if(map.getLayer(layer))map.setFilter(layer,outlineFilter(est));
  }
}
function supplementStyle(style){
  if(!active().supplement)return;
  style.sources.footprints={type:'vector',tiles:['spector://'+selected+'/supplement/{z}/{x}/{y}.pbf'],
    bounds:active().bounds,minzoom:16,maxzoom:16};
  const idx=style.layers.findIndex(l=>l['source-layer']==='buildings' && l.type==='fill');
  if(idx===-1)throw Error('Отсутствует базовый слой зданий');
  style.layers.splice(idx,0,{id:'estimated-footprints',source:'footprints','source-layer':'supplement',
    type:'fill',minzoom:16,paint:{'fill-color':dark?'#364855':'#e1dfd9',
      'fill-outline-color':dark?'#4b5b67':'#cfcdc6','fill-opacity':['interpolate',['linear'],['zoom'],16,0.45,16.8,0.9]}});
  const base=style.layers[idx+1];
  for(const est of [false,true]){
    style.layers.splice(idx+2,0,{id:est?'outline-estimate':'outline-building',type:'fill',
      source:est?'footprints':base.source,'source-layer':est?'supplement':'buildings',
      minzoom:est?16:base.minzoom,filter:outlineFilter(est),
      paint:{'fill-color':dark?'rgba(97,235,205,.30)':'rgba(3,149,121,.23)',
        'fill-outline-color':dark?'#81fadc':'#007864'}});
  }
}
