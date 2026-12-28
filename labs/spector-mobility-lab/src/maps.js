// Private, volatile QA notes. No network, run registry or persistence layer.
const channel='spector.maps.qa.v1';
const regions={
  'uz-tashkent':[69.05,41.16,69.47,41.44],
  'sa-riyadh-ruh':[46.45,24.45,47.05,25.05],
  'sa-national':[24,9,66,40]
};
export const archives=Object.freeze({
  'uz-tashkent':'e4520538a3dc5a7df777d7569eec3ae62997f8f66bb5ec06bf20865673779572',
  'sa-riyadh-ruh':'8ff872233a23b891e6bf8b3be53de795547af44fd1b14ebaa3a99fbfde9f27b8',
  'sa-national':'b0db0c91a023b7254b2e9ac620670bfb2ddc2afc9506ab83d5be250797a2362b'
});
const categories=['address','geometry','entrance','label','other'];
const maxNotes=100;
export const mapsCopy={
  en:{
    locate:'Show on map',load:'Import JSON',invalid:'The file must contain up to 100 valid notes from these map releases, within the remaining limit.',added:'Notes added',lab:'Lab',
    title:'Map review',short:'Maps',subtitle:'Check buildings, addresses and entrances on the Spector map.',
    choose:'Open map file',close:'Close map',idle:'Choose the local map',loading:'Opening map…',checking:'Checking file…',
    intro:'Select Spector-Maps-Lab.html or Spector-Maps-Navigation.html on this device. Lab checks the file before it opens. Nothing is uploaded.',
    rejected:'This file could not be verified. Choose the original map file and use HTTPS or localhost.',
    failed:'The map did not start. Check WebGL 2 support and reopen the file.',ready:'Map open',
    region:'Region',tashkent:'Tashkent',riyadh:'Riyadh',national:'Saudi Arabia · overview',theme:'Appearance',light:'Light',dark:'Dark',
    point:'Selected point',tap:'Select a building or place on the map.',category:'Issue',address:'Address',geometry:'Building outline',
    entrance:'Entrance or access',label:'Map label',other:'Other',note:'What needs fixing?',save:'Save note',
    privacy:'Notes stay in this tab until you clear them, reload or lock Lab. Export includes coordinates. Avoid personal information.',
    notes:'Review notes',empty:'No notes yet.',remove:'Remove',clear:'Clear all',confirm:'Delete all review notes?',download:'Export JSON',
    cap:'100 notes saved. Export and clear to continue.',notice:'The map shows available data. Stopping and access permissions have not been verified.',
    full:'Expand map',compact:'Return to split view'
  },
  ru:{
    locate:'Показать на карте',load:'Импорт JSON',invalid:'Проверь формат, версию карты и число записей. В списке может быть до 100 замечаний.',added:'Добавлено замечаний',lab:'Lab',
    title:'Проверка карты',short:'Карта',subtitle:'Проверь здания, адреса и входы на карте Spector.',
    choose:'Открыть карту',close:'Закрыть карту',idle:'Выбери файл карты',loading:'Открываем карту…',checking:'Проверяем файл…',
    intro:'Выбери Spector-Maps-Lab.html или Spector-Maps-Navigation.html на устройстве. Перед открытием Lab проверит файл. Данные останутся на устройстве.',
    rejected:'Не удалось проверить файл. Выбери исходную версию карты и открой Lab по HTTPS или на localhost.',
    failed:'Карта не запустилась. Проверь поддержку WebGL 2 и открой файл заново.',ready:'Карта открыта',
    region:'Регион',tashkent:'Ташкент',riyadh:'Эр-Рияд',national:'Саудовская Аравия · обзор',theme:'Оформление',light:'Светлое',dark:'Тёмное',
    point:'Выбранная точка',tap:'Нажми на здание или место на карте.',category:'Проблема',address:'Адрес',geometry:'Контур здания',
    entrance:'Вход или подъезд',label:'Подпись на карте',other:'Другое',note:'Что нужно исправить?',save:'Сохранить замечание',
    privacy:'Заметки остаются во вкладке до очистки, перезагрузки или блокировки Lab. В экспорт попадают координаты. Не добавляй личные данные.',
    notes:'Замечания',empty:'Пока нет замечаний.',remove:'Удалить',clear:'Очистить',confirm:'Удалить все замечания?',download:'Скачать JSON',
    cap:'Сохранено 100 замечаний. Скачай и очисти список, чтобы продолжить.',notice:'Карта показывает доступные данные. Возможность остановки и прохода не проверена.',
    full:'Развернуть карту',compact:'Вернуться к двум панелям'
  },
  ar:{
    locate:'عرض على الخريطة',load:'استيراد JSON',invalid:'تحقق من تنسيق الملف وإصدار الخريطة. الحد الأقصى ١٠٠ ملاحظة في القائمة.',added:'عدد الملاحظات المضافة',lab:'المختبر',
    title:'مراجعة الخريطة',short:'الخريطة',subtitle:'تحقّق من المباني والعناوين والمداخل على خريطة Spector.',
    choose:'فتح ملف الخريطة',close:'إغلاق الخريطة',idle:'اختر ملف الخريطة',loading:'جارٍ فتح الخريطة…',checking:'جارٍ التحقق من الملف…',
    intro:'اختر ملف Spector-Maps-Lab.html أو Spector-Maps-Navigation.html على هذا الجهاز. يتحقق المختبر من الملف قبل فتحه. لن يتم رفع أي بيانات.',
    rejected:'تعذر التحقق من الملف. اختر النسخة الأصلية واستخدم HTTPS أو localhost.',
    failed:'تعذر تشغيل الخريطة. تأكد من دعم WebGL 2 وأعد فتح الملف.',ready:'الخريطة مفتوحة',
    region:'المنطقة',tashkent:'طشقند',riyadh:'الرياض',national:'السعودية · نظرة عامة',theme:'المظهر',light:'فاتح',dark:'داكن',
    point:'النقطة المحددة',tap:'اختر مبنى أو مكاناً على الخريطة.',category:'المشكلة',address:'العنوان',geometry:'حدود المبنى',
    entrance:'المدخل أو الوصول',label:'تسمية على الخريطة',other:'أخرى',note:'ما الذي يحتاج إلى تصحيح؟',save:'حفظ الملاحظة',
    privacy:'تبقى الملاحظات في هذه الصفحة حتى مسحها أو إعادة التحميل أو قفل المختبر. يتضمن التصدير الإحداثيات. تجنب البيانات الشخصية.',
    notes:'ملاحظات المراجعة',empty:'لا توجد ملاحظات بعد.',remove:'حذف',clear:'مسح الكل',confirm:'هل تريد حذف جميع الملاحظات؟',download:'تصدير JSON',
    cap:'تم حفظ ١٠٠ ملاحظة. صدّر القائمة وامسحها للمتابعة.',notice:'تعرض الخريطة البيانات المتوفرة. لم يتم التحقق من السماح بالتوقف أو المرور.',
    full:'توسيع الخريطة',compact:'العودة إلى العرض المقسّم'
  }
};
const safeText=s=>typeof s==='string'&&!/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\u202a-\u202e\u2066-\u2069]/u.test(s);
export function mapState(m){
  if(m?.channel!==channel||m.type!=='state'||typeof m.region!=='string'||!Object.hasOwn(regions,m.region)||
    typeof m.dark!=='boolean'||!Number.isFinite(m.zoom)||m.zoom<0||m.zoom>20.01)return null;
  const {region,dark,zoom}=m,state={region,dark,zoom,selection:null};
  if(m.selection===null)return state;
  const {id,name,lon,lat}=m.selection??{},[w,s,e,n]=regions[region];
  if(!safeText(name)||!name.trim()||name.length>256||!Number.isFinite(lon)||!Number.isFinite(lat)||
     lat<s||lat>n||lon<w||lon>e||(id!==null&&(typeof id!=='string'||!/^[a-zA-Z0-9:_-]{1,140}$/.test(id)))){
    return state;
  }
  state.selection={id,name,lon,lat};
  return state;
}
function exactFields(value,keys){
  return value!==null&&typeof value==='object'&&!Array.isArray(value)&&
    Object.keys(value).length===keys.length&&keys.every(k=>Object.hasOwn(value,k));
}
export function captureNote(state,category,note,source='lab'){
  if(!state?.selection||!categories.includes(category)||!safeText(note)||note.length>500||
     !['ios','lab'].includes(source))return null;
  const normalized=mapState({...state,selection:{...state.selection,id:state.selection.id??null},channel,type:'state'});
  if(!normalized?.selection)return null;
  return {source,...normalized,category,note:note.trim(),map_sha256:archives[normalized.region]};
}
const schema='spector.maps.observations.v1';
export function parseObservations(bytes,count=0){
  if(!bytes.byteLength||bytes.byteLength>524288)throw Error('size');
  const data=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));
  if(!exactFields(data,['schema','observations'])||data.schema!==schema||!Array.isArray(data.observations)||
    !data.observations.length||data.observations.length+count>maxNotes)throw Error('format');
  // Validate and rebuild every row before mutating the visible list. Archive
  // equality confirms the declared map version, not who made the observation.
  return data.observations.map(o=>{
    if(!exactFields(o,['source','region','dark','zoom','selection','category','note','map_sha256'])||
      (!exactFields(o.selection,['id','name','lon','lat'])&&!exactFields(o.selection,['name','lon','lat'])))throw Error('fields');
    const entry=captureNote(o,o.category,o.note,o.source);
    if(!entry||entry.map_sha256!==o.map_sha256)throw Error('observation');
    return entry;
  });
}
function coords({lat,lon}){return lat.toFixed(6)+', '+lon.toFixed(6)}
const key=s=>s?.selection?JSON.stringify([s.region,s.selection]):'';
export function createMapReview({$,language,active,hostURL}){
  const packaged=location.protocol==='file:'&&typeof hostURL==='string'&&hostURL.startsWith('blob:');
  const source=packaged?hostURL:'/maps-host.html';
  let epoch=0,host=null,timeout,pending,stage='idle',digest=null,state=null,notes=[],expanded=false;
  const t=k=>mapsCopy[language()][k];
  const text=(id,str)=>{$(id).textContent=str};
  function selection(){
    const point=state?.selection;
    text('mapsName',point?.name||t('tap'));
    text('mapsCoords',point?coords(point):'');
    for(const id of ['mapsNote','mapsCategory'])$(id).disabled=!point;
    $('mapsSave').disabled=!point||notes.length>=maxNotes||!$('mapsNote').value.trim();
    $('mapsLimit').hidden=notes.length<maxNotes;
  }
  function renderNotes(){
    const list=$('mapsList');list.replaceChildren();
    text('mapsCount',notes.length);
    $('mapsEmpty').hidden=!!notes.length;
    $('mapsClear').disabled=$('mapsExport').disabled=!notes.length;
    notes.forEach((entry,index)=>{
      const li=document.createElement('li'),row=document.createElement('div');
      const heading=document.createElement('strong'),details=document.createElement('small'),p=document.createElement('p');
      heading.textContent=entry.selection.name;heading.dir=p.dir='auto';
      details.textContent=[entry.source==='ios'?'iOS':t('lab'),t(entry.region==='sa-national'?'national':entry.region==='uz-tashkent'?'tashkent':'riyadh'),
        t(entry.category),'\u2066'+coords(entry.selection)+'\u2069'].join(' · ');
      p.textContent=entry.note;row.append(heading,details,p);
      if(stage==='ready'){
        const locate=document.createElement('button');
        locate.type='button';locate.className='map-note-locate';locate.textContent=t('locate');
        locate.onclick=()=>{
          if(!host||!active()||stage!=='ready')return;
          const {region,dark,selection:{lon,lat}}=entry;
          host.contentWindow.postMessage({channel,type:'set',region,dark,focus:[lon,lat]},'*');
          $('mapsViewport').scrollIntoView({block:'center'});
        };
        row.append(locate);
      }
      const button=document.createElement('button');button.className='quiet';button.type='button';button.textContent=t('remove');
      button.addEventListener('click',()=>{notes.splice(index,1);renderNotes()});
      li.append(row,button);list.prepend(li);
    });
    selection();
  }
  function render(){
    document.querySelectorAll('[data-mq]').forEach(el=>{el.textContent=t(el.dataset.mq)});
    if(host)host.title=t('title');
    $('mapsLoader').hidden=stage==='ready';
    $('mapsTools').hidden=$('mapsPanel').hidden=stage!=='ready';
    $('mapsClose').hidden=!host;
    $('mapsChoose').hidden=!!host;
    $('mapsIntro').hidden=stage!=='idle';
    $('mapsStatus').dataset.state=stage;
    text('mapsStatus',t(stage));
    $('mapsReview').classList.toggle('expanded',expanded);
    $('mapsExpand').setAttribute('aria-pressed',String(expanded));
    text('mapsExpand',t(expanded?'compact':'full'));
    renderNotes();
  }
  function close(next='idle'){
    clearTimeout(timeout);
    host?.remove();host=null;pending=digest=state=null;expanded=false;stage=next;
    $('mapsFile').value='';$('mapsNote').value='';$('mapsCategory').selectedIndex=0;
    render();
  }
  function reset(){
    epoch++;notes=[];$('mapsImportFile').value='';text('mapsImportStatus','');close();
  }
  function open(file){
    close();
    if(!active()||!file)return;
    if(!file.size||file.size>256*1024**2)return close('rejected');
    stage='checking';pending=file;
    host=document.createElement('iframe');host.id='mapsFrame';host.setAttribute('sandbox','allow-scripts');
    host.referrerPolicy='no-referrer';host.src=source;
    $('mapsViewport').append(host);render();
    timeout=setTimeout(()=>close('failed'),60000);
  }
  function send(){
    if(stage!=='ready'||!host)return;
    if(state?.region!==$('mapsRegion').value){state=null;$('mapsNote').value='';selection();}
    host.contentWindow.postMessage({channel,type:'set',region:$('mapsRegion').value,dark:$('mapsTheme').value==='dark'},'*');
  }
  window.addEventListener('message',event=>{
    if(!active()||!host||event.source!==host.contentWindow||event.origin!=='null'||event.data?.channel!==channel)return;
    const m=event.data;
    if(m.type==='host'&&pending){
      host.contentWindow.postMessage({channel,type:'open',file:pending},'*');
      pending=null;return;
    }
    if(m.type==='rejected')return close('rejected');
    if(m.type==='verified'&&stage==='checking'&&typeof m.hash==='string'&&/^[a-f0-9]{64}$/.test(m.hash)){
      digest=m.hash;stage='loading';render();return;
    }
    if(!digest)return;
    if(m.type==='ready'&&stage==='loading'){
      clearTimeout(timeout);stage='ready';render();return;
    }
    const next=mapState(m);
    if(!next)return;
    if(key(state)!==key(next))$('mapsNote').value='';
    state=next;
    $('mapsRegion').value=state.region;$('mapsTheme').value=state.dark?'dark':'light';
    text('mapsZoom','z '+state.zoom.toFixed(1));selection();
  });
  $('mapsChoose').onclick=()=>$('mapsFile').click();
  $('mapsFile').onchange=()=>open($('mapsFile').files[0]);
  $('mapsClose').onclick=()=>close();
  $('mapsRegion').onchange=$('mapsTheme').onchange=send;
  $('mapsNote').oninput=selection;
  $('mapsExpand').onclick=()=>{expanded=!expanded;render()};
  $('mapsSave').onclick=()=>{
    if(stage!=='ready'||notes.length>=maxNotes)return;
    const note=captureNote(state,$('mapsCategory').value,$('mapsNote').value);
    if(note){notes.push(note);$('mapsNote').value='';renderNotes()}
  };
  $('mapsClear').onclick=()=>{if(confirm(t('confirm'))){epoch++;notes=[];text('mapsImportStatus','');renderNotes()}};
  $('mapsImport').onclick=()=>$('mapsImportFile').click();
  $('mapsImportFile').onchange=async()=>{
    const input=$('mapsImportFile'),file=input.files[0],session=++epoch;
    input.value='';text('mapsImportStatus','');
    if(!file||!active())return;
    try{
      if(!file.size||file.size>524288)throw Error('size');
      const bytes=await file.arrayBuffer();
      if(!active()||session!==epoch)return;
      const entries=parseObservations(bytes,notes.length);
      notes.push(...entries);renderNotes();text('mapsImportStatus',t('added')+' · '+entries.length);
    }catch{
      if(active()&&session===epoch)text('mapsImportStatus',t('invalid'));
    }
  };
  $('mapsExport').onclick=()=>{
    if(!notes.length||!active())return;
    const blob=new Blob([JSON.stringify({schema,observations:notes},null,2)],{type:'application/json'});
    const url=URL.createObjectURL(blob),link=document.createElement('a');
    link.href=url;link.download='Spector-Maps-Observations.json';link.click();setTimeout(()=>URL.revokeObjectURL(url),2000);
  };
  window.addEventListener('pagehide',reset);
  return {render,reset,open};
}
