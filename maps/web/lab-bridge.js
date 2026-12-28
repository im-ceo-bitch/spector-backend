// Only the sandboxed, verified local Lab snapshot participates. Opening the
// standalone file directly never publishes observations to a parent page.
function attachMapLab() {
  if(parent===window || location.protocol!=='blob:')return;
  const channel='spector.maps.qa.v1';
  const send=message=>parent.postMessage({channel,...message},'*');
  let previous='',pending=false,started=false;
  const report=()=>{
    if(!started || pending)return;
    pending=true;
    queueMicrotask(()=>{
      pending=false;
      const detail=byId('detail');
      let selection=null;
      if(marker && !detail.hidden){
        const {lng,lat}=marker.getLngLat();
        selection={id:detail.dataset.entrance||detail.dataset.key||detail.dataset.estimate||null,
          name:byId('name').textContent.slice(0,180),lon:lng,lat};
      }
      const message={type:'state',region:selected,dark,zoom:map.getZoom(),selection};
      const value=JSON.stringify(message);
      if(value!==previous){previous=value;send(message)}
    });
  };
  window.addEventListener('message',event=>{
    const msg=event.data;
    if(event.source!==parent || !started || msg?.channel!==channel || msg.type!=='set'
      || !Object.hasOwn(regions,msg.region) || typeof msg.dark!=='boolean')return;
    // Only coordinates cross the frame boundary for a saved observation.
    // Its title, note and source ID are untrusted and never become map facts.
    const pin=msg.focus;
    if(pin!=null){
      const [w,s,e,n]=msg.region==='sa-national'?[24,9,66,40]:doc.regions[msg.region].bounds;
      if(!Array.isArray(pin)||pin.length!==2||!pin.every(Number.isFinite)
         ||pin[0]<w||pin[0]>e||pin[1]<s||pin[1]>n)return;
    }
    if(msg.region!==selected)switchCity(msg.region);
    if(msg.dark!==dark)byId('theme').click();
    if(pin){
      if(routeShown)toggleRoute();
      clearQuery();map.stop();
      showInfo('Место замечания','Spector Lab','Координаты из замечания. Нажми на объект, чтобы проверить его по карте.',pin);
      cardFocus(pin,national()?9.6:18.1);
    }
    report();
  });
  const observer=new MutationObserver(report);
  observer.observe(byId('detail'),{attributes:true,childList:true,subtree:true});
  observer.observe(document.body,{attributes:true,attributeFilter:['class']});
  map.on('moveend',report);
  map.on('style.load',report);
  map.once('idle',()=>{started=true;send({type:'ready'});report()});
}
