import {test} from 'node:test';
import assert from 'node:assert/strict';
import {clock,phaseAt,visibleLegs,viewport,arcPoint,twinEN,twinAR} from '../src/twin.js';

test('the replay clock is elapsed time and each boundary selects the new period',()=>{
  const phases=[90,45,30].map(duration_seconds=>({duration_seconds}));
  for(const [s,i] of [[0,0],[89.9,0],[90,1],[134,1],[135,2],[165,2]]){
    assert.equal(phaseAt(phases,s),i);
  }
  assert.equal(clock(0),'00:00:00');
  assert.equal(clock(3599.75),'00:59:59');
  assert.equal(clock(86400),'24:00:00');
  assert.equal(clock(172801),'48:00:01');
});

test('a change of leg never displays the same vehicle twice',()=>{
  const a={start:10,end:30,from:0,to:1,kind:0,vehicle:7};
  const b={start:30,end:70,from:1,to:2,kind:1,vehicle:7};
  const show=(t,zone=null,kind=null)=>visibleLegs([a,b],t,zone,kind);
  assert.deepEqual(show(9.99),[]);
  assert.deepEqual(show(10,0,0),[a]);
  assert.deepEqual(show(29.99,1,0),[a]);
  assert.deepEqual(show(30),[b]);
  assert.deepEqual(show(30,0),[]);
  assert.deepEqual(show(30,1,0),[]);
  assert.deepEqual(show(30,2,1),[b]);
  assert.deepEqual(show(70),[]);
});

test('schematic movements stop at the endpoints, separate directions and hide coincident points',()=>{
  const a={x:13,y:50},b={x:213,y:50};
  const pos=(t)=>{const {x,y}=arcPoint(a,b,t);return {x,y};};
  assert.deepEqual(pos(-0.5),a);
  assert.deepEqual(pos(1.5),b);
  assert.equal(pos(0.5).x,113);
  assert.ok(pos(0.5).y>50 && arcPoint(b,a,0.5).y<50);
  assert.equal(arcPoint(a,a,0.5),null);
  assert.equal(arcPoint(a,{x:13,y:50.9},0.25),null);
});

test('one point outside coverage switches the entire view to a diagram',()=>{
  const zones=[{lat:24.96,lon:46.70},{lat:24.7,lon:46.68},{lat:21.5,lon:39.17}]
    .map(center=>({center}));
  const view=(zs,w,h,image=1500)=>viewport(zs,w,h,image,image);
  for(const [w,h] of [[288,330],[820,590]]){
    assert.equal(view(zones.slice(0,2),w,h).geographic,true);
    assert.equal(view(zones.slice(0,2),w,h,0).geographic,false);
    const diagram=view(zones,w,h);
    assert.equal(diagram.geographic,false);
    assert.ok(diagram.pins.every(({x,y})=>x>=0&&x<w&&y>=0&&y<h));
    assert.ok(diagram.pins[0].y<diagram.pins[2].y);
    const [only]=view(zones.slice(2),w,h).pins;
    assert.ok(Math.abs(only.x-w/2)<1e-6&&Math.abs(only.y-h/2)<1e-6);
  }
});

test('all replay controls and evidence caveats have an Arabic label',()=>{
  assert.deepEqual(Object.keys(twinAR).sort(),Object.keys(twinEN).sort());
  for(const text of Object.values(twinAR))assert.match(text,/\p{Script=Arabic}/u);
});
