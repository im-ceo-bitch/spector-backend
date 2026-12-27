#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18089 SPECTOR_GRPC_ADDR=127.0.0.1:15060
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true SPECTOR_RUNTIME_MODE=sandbox
work=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
map="${SPECTOR_MAP_DATA_BINARY:-target/debug/spector-map-data}"
graph="${SPECTOR_GRAPH_BINARY:-target/debug/spector-road-graph}"
"$map" --root "$work/maps" sync maps/examples/road-graph/manifest.json --activate > "$work/catalog.log"
"$graph" build --map-root "$work/maps" --region saudi-synthetic --release v1 --dataset osm --output "$work/graph.json" > "$work/graph.log"
export SPECTOR_TRAFFIC_GRAPH_PATH="$work/graph.json"
export SMOKE_TENANT SMOKE_OTHER SMOKE_TOKEN SMOKE_OTHER_TOKEN SMOKE_READ_TOKEN
SMOKE_TENANT=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_OTHER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_OTHER_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_READ_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
export SPECTOR_API_KEYS_JSON
SPECTOR_API_KEYS_JSON=$(python3 -c 'import os,json;print(json.dumps([dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_TOKEN"],scope="read_write"),dict(tenant_id=os.environ["SMOKE_OTHER"],token=os.environ["SMOKE_OTHER_TOKEN"],scope="read_only"),dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_READ_TOKEN"],scope="read_only")]))')
"$binary" >"$work/server.log" 2>&1 &
pid=$!
ready=false
for _ in $(seq 1 100); do
  if curl -fsS --max-time 2 http://127.0.0.1:18089/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18089'
token=os.environ['SMOKE_TOKEN']
other=os.environ['SMOKE_OTHER_TOKEN']
readonly=os.environ['SMOKE_READ_TOKEN']
def call(path, body=None, key=token, expect=200):
    headers={'Authorization':'Bearer '+key} if key else {}
    if body is not None:
        headers['Content-Type']='application/json'
        body=json.dumps(body).encode()
    req=urllib.request.Request(root+path,data=body,headers=headers)
    try:
        with urllib.request.urlopen(req,timeout=5) as r:
            assert r.status in (expect if isinstance(expect,tuple) else (expect,)),(r.status,expect)
            if path.startswith(('/v1/fleet','/v1/trips','/v1/mobility')): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/fleet','/v1/trips','/v1/mobility')): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
from concurrent.futures import ThreadPoolExecutor
sha=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
assert 'airport_regional_mobility_rest_v1' in call('/v1/info')['capabilities']
registry='/v1/fleet/registry'
def register(r):
    call(registry,r,expect=201)
    call(registry+'/'+r['kind']+'/'+r['id']+'/status',{'expected_revision':1,'enabled':True})
p=uid()
register({'kind':'provider','id':p,'external_ref':p,'label':'Synthetic Riyadh','provider_kind':'partner'})
sessions=[]
for lon in (46.6702,46.6704,46.6703,46.68):
    d,v,s=uid(),uid(),uid()
    register({'kind':'driver','id':d,'fleet_id':p,'external_ref':d})
    register({'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True})
    call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
    fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':lon,'lat':24.7},'accuracy_m':3}
    call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
    sessions.append((s,v))
def zone(lon,r):return dict(center=dict(lon=lon,lat=24.7),radius_m=r)
now=int(time.time()*1000)
policy=dict(id=uid(),code='ruh-synthetic-'+uid(),version=1,graph_sha256=sha,source='synthetic',approval_ref='fixture-only',
    valid_from_ms=now-60000,valid_until_ms=now+600000,service=dict(kind='airport_queue',airport_iata='RUH',terminal='Synthetic terminal',
    pickup=zone(46.6705,30),staging=zone(46.6703,40),fleet_ids=[p],service_class='comfort',capacity=2,ticket_ttl_seconds=300,
    max_pickup_radius_m=1000,max_pickup_seconds=300,avoid_tolls=False))
pol='/v1/mobility/policies'
call(pol,policy,key=None,expect=401)
call(pol,policy,key=readonly,expect=403)
call(pol,{**policy,'source':'operator_approved'},expect=403)
call(pol,{**policy,'service':{**policy['service'],'capacity':501}},expect=400)
call(pol,{**policy,'service':{**policy['service'],'fleet_ids':[uid()]}},expect=400)
assert not call(pol,policy,expect=201)['replayed']
assert call(pol,policy)['replayed']
call(pol,{**policy,'approval_ref':'different'},expect=409)
call(pol,{**policy,'id':uid(),'version':2},expect=409)
assert call(pol+'/'+policy['id'],key=readonly)['policy']==policy
call(pol+'/'+policy['id'],key=other,expect=404)
assert len(call(pol,key=readonly)['items'])==1
assert not call(pol,key=other)['items']
base='/v1/mobility/airports/'+policy['id']
def ticket(i):return dict(ticket_id=uid(),session_id=sessions[i][0],expected_session_revision=1)
a,b,c,d=[ticket(i) for i in range(4)]
call(base+'/tickets',d,expect=409)
call(base+'/tickets',a,key=readonly,expect=403)
assert not call(base+'/tickets',a,expect=201)['replayed']
assert call(base+'/tickets',a)['replayed']
assert not call(base+'/tickets',b,expect=201)['replayed']
call(base+'/tickets',c,expect=409)
assert [x['id'] for x in call(base+'/queue',key=readonly)['waiting']]==[a['ticket_id'],b['ticket_id']]
call(base+'/queue',key=other,expect=404)
def new_trip(pickup=46.6705,dropoff=46.6718,cls='comfort'):
    t=dict(id=uid(),external_ref=uid(),pickup=dict(lon=pickup,lat=24.7),dropoff=dict(lon=dropoff,lat=24.7),service_class=cls,passenger_count=2,wheelchair_accessible=True)
    call('/v1/trips',t,expect=201);return t
t=new_trip()
loc='/v1/trips/'+t['id']
# Normal supply search and generic assignment must respect queue reservation.
candidates=call('/v1/fleet/candidates?lon=46.6705&lat=24.7&radius_m=1000&limit=100')['candidates']
assert all(x['session_id'] not in (sessions[0][0],sessions[1][0]) for x in candidates)
call(loc+'/commands',dict(command_id=uid(),expected_revision=1,transition=dict(action='assign',session_id=sessions[0][0],expected_session_revision=1,max_pickup_distance_m=1000)),expect=422)
def claim(tid,trip):return dict(claim_id=uid(),expected_ticket_id=tid,trip_id=trip['id'],expected_trip_revision=1)
bad=claim(b['ticket_id'],t);call(base+'/claims',bad,expect=409)
wrong=new_trip(pickup=46.68);call(base+'/claims',claim(a['ticket_id'],wrong),expect=400)
# Disconnect from the graph; no ticket/trip mutation for unreachable trip.
unreachable=new_trip(dropoff=46.8)
call(base+'/claims',claim(a['ticket_id'],unreachable),expect=422)
assert call(base+'/queue')['waiting'][0]['id']==a['ticket_id']
r=claim(a['ticket_id'],t)
call(base+'/claims',r,key=readonly,expect=403)
with ThreadPoolExecutor(max_workers=2) as pool:
    result=list(pool.map(lambda _:call(base+'/claims',r,expect=(200,201)),range(2)))
assert sum(x['replayed'] for x in result)==1
decision=result[0]['item']
assert result[1]['item']==decision
assert decision['trip']['assignment']['session_id']==sessions[0][0]
assert decision['trip']['state']=='assigned' and decision['ticket']['state']=='claimed'
assert decision['plan']['ranked'][0]['quote']['passenger_distance_m']>0
assert call(base+'/claims/'+r['claim_id'],key=readonly)==decision
call(base+'/claims/'+r['claim_id'],key=other,expect=404)
call(base+'/claims',{**r,'trip_id':uid()},expect=409)
call(base+'/tickets/'+a['ticket_id']+'/withdraw',{},expect=409)
assert len(call(base+'/queue')['waiting'])==1
assert not call(base+'/tickets/'+b['ticket_id']+'/withdraw',{})['replayed']
assert call(base+'/tickets/'+b['ticket_id']+'/withdraw',{})['replayed']
assert not call(base+'/queue')['waiting']
# Retiring releases waiting supply without undoing an already assigned trip.
call(base+'/tickets',c,expect=201)
assert not call(pol+'/'+policy['id']+'/retire',{})['replayed']
assert call(pol+'/'+policy['id']+'/retire',{})['replayed']
call(base+'/queue',expect=403)
assert call(base+'/tickets',c)['item']['state']=='withdrawn'
assert call(loc)['state']=='assigned'
# The regional preview runs the existing ETA engine on the synthetic graph.
regional={**policy,'id':uid(),'code':'regional-demo-'+uid(),'service':dict(kind='regional_corridor',origin_label='Synthetic west',destination_label='Synthetic east',
    origin=zone(46.6705,30),destination=zone(46.6718,30),service_classes=['comfort'],max_distance_m=1000,max_driving_seconds=600,avoid_tolls=False)}
call(pol,regional,expect=201)
rp='/v1/mobility/regions/'+regional['id']+'/preview'
rt=new_trip()
preview=call(rp,dict(trip_id=rt['id'],expected_trip_revision=1),key=readonly)
assert preview['advisory_only'] and preview['runtime_mode']=='sandbox'
assert preview['eta']['context']['graph_sha256']==sha and preview['eta']['leg']['route']['distance_m']>0
assert call('/v1/trips/'+rt['id'])['state']=='requested'
reverse=new_trip(pickup=46.6718,dropoff=46.6705)
call(rp,dict(trip_id=reverse['id'],expected_trip_revision=1),expect=400)
call(rp,dict(trip_id=rt['id'],expected_trip_revision=2),expect=409)
call(rp,dict(trip_id=rt['id'],expected_trip_revision=1),key=other,expect=404)
# Verify the actual source transaction produces a minimal enterprise feed.
import secrets, hashlib
ek=secrets.token_hex(32)
call('/v1/enterprise/connectors',{'config':{'id':uid(),'label':'Synthetic observer','topics':['mobility'],'visibility':'tenant','trip_intake':False,'start_at':'earliest'},'secret_sha256':hashlib.sha256(ek.encode()).hexdigest()},expect=201)
events=call('/v1/enterprise/feed/pull',{'limit':100},key=ek)['events']
assert any(e['kind']=='mobility.policy' for e in events)
assert any(e['kind']=='airport.ticket_state' and e['payload']['state']=='claimed' for e in events)
assert all('policy' not in e['payload'] and 'pickup' not in e['payload'] for e in events)
print('Mobility HTTP smoke passed: policy scope, queue capacity/FIFO, reservation guard, unreachable trip, concurrent atomic replay, retirement and pinned directed regional ETA')
PY
