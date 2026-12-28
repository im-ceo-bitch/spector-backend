import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {archives,mapState,captureNote,parseObservations,mapsCopy} from '../src/maps.js';

const doc=file=>readFileSync(new URL('../'+file,import.meta.url),'utf8');
const selection={id:'way:42',name:'Street 5',lon:69.3,lat:41.3};
const point={channel:'spector.maps.qa.v1',type:'state',region:'uz-tashkent',dark:false,zoom:18,selection};
const sample=captureNote(point,'address','House number','ios');
const encode=v=>new TextEncoder().encode(JSON.stringify(v));
const bundle=(...rows)=>encode({schema:'spector.maps.observations.v1',observations:rows});

test('map review navigation and form labels cover all three interface languages',()=>{
  const keys=[...Object.keys(mapsCopy.en)].sort();
  for(const lang of ['en','ar','ru']){
    assert.deepEqual(Object.keys(mapsCopy[lang]).sort(),keys);
    for(const key of keys)assert.ok(mapsCopy[lang][key].trim());
  }
  for(const m of doc('index.html').matchAll(/data-mq="([^"]+)"/g))assert.ok(keys.includes(m[1]));
  assert.ok(doc('index.html').includes('data-view="maps"'));
  assert.match(doc('maps-host.html'),/const pinned='[0-9a-f]{64}'/);
  assert.doesNotMatch(doc('maps-host.html'),/allow-same-origin|allow-popups|allow-forms/i);
  assert.doesNotMatch(doc('src/maps.js'),/localStorage|sessionStorage|fetch\(|XMLHttpRequest|innerHTML|Authorization/);
});

test('state events reject foreign channels, wrong coordinates, unstable IDs and unexpected fields',()=>{
  assert.deepEqual(mapState({...point,credential:'never-forward'}),{region:point.region,dark:false,zoom:18,selection});
  for(const change of [{region:'constructor'},{region:'__proto__'},{zoom:NaN},{zoom:21},{channel:'other'},{dark:0},{type:'set'}]){
    assert.equal(mapState({...point,...change}),null);
  }
  for(const change of [{lon:NaN},{lat:82},{id:'way: 10'},{name:'  '},{lon:'69.3'}]){
    assert.equal(mapState({...point,selection:{...selection,...change}}).selection,null);
  }
  assert.equal(mapState({...point,region:'sa-riyadh-ruh'}).selection,null);
});

test('observation import keeps the explicit map revision and accepts optional iOS identity',()=>{
  const ios={...sample,note:'',selection:{name:'Street',lon:69.3,lat:41.3}};
  const local=captureNote({...point,region:'sa-riyadh-ruh',selection:{id:null,name:'الرياض',lon:46.7,lat:24.75}},'entrance',' صحيح ');
  const rows=parseObservations(bundle(ios,local));
  assert.equal(rows[0].selection.id,null);
  assert.equal(rows[0].map_sha256,archives['uz-tashkent']);
  assert.equal(rows[1].map_sha256,archives['sa-riyadh-ruh']);
  assert.equal(rows[1].note,'صحيح');
  assert.equal(rows[1].source,'lab');
  assert.deepEqual(parseObservations(bundle(...rows)),rows);
});

test('observation import is bounded, atomic and rejects unrelated or mismatched records',()=>{
  const invalid=[{map_sha256:'a'.repeat(64)},{category:'route'},{source:'backend'},
    {extra:true},{note:'a'.repeat(501)},{selection:{...selection,password:'x'}},{region:'sa-national'},
    {selection:{...selection,lat:null}},{note:'\u202Ehidden'}];
  for(const change of invalid)assert.throws(()=>parseObservations(bundle(sample,{...sample,...change})));
  assert.throws(()=>parseObservations(bundle(sample,sample),99));
  assert.throws(()=>parseObservations(bundle()));
  assert.throws(()=>parseObservations(new Uint8Array(524289)));
  assert.throws(()=>parseObservations(new Uint8Array([0xff])));
  assert.throws(()=>parseObservations(encode({schema:'wrong',observations:[sample]})));
  assert.throws(()=>parseObservations(encode({schema:'spector.maps.observations.v1',observations:[sample],token:'x'})));
});
