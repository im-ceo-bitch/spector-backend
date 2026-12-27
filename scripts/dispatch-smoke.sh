#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18086 SPECTOR_GRPC_ADDR=127.0.0.1:15057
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
  if curl -fsS --max-time 2 http://127.0.0.1:18086/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18086'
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
            assert r.status==expect,(r.status,expect)
            if path.startswith(('/v1/fleet','/v1/trips')): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/fleet','/v1/trips')): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
from concurrent.futures import ThreadPoolExecutor
sha=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
assert 'dispatch_rest_v1' in call('/v1/info')['capabilities']
p=uid()
registry='/v1/fleet/registry'
def register(r):
    call(registry,r,expect=201)
    call(registry+'/'+r['kind']+'/'+r['id']+'/status',{'expected_revision':1,'enabled':True})
register({'kind':'provider','id':p,'external_ref':p,'label':'Synthetic Riyadh','provider_kind':'partner'})
for lon in (46.6702,46.6704):
    d,v,s=uid(),uid(),uid()
    register({'kind':'driver','id':d,'fleet_id':p,'external_ref':d})
    register({'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True})
    call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
    fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':lon,'lat':24.7},'accuracy_m':3}
    call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
def new_trip(cls='comfort',dropoff=None):
    trip={'id':uid(),'external_ref':uid(),'pickup':{'lon':46.6705,'lat':24.7},'dropoff':dropoff or {'lon':46.6718,'lat':24.7},'service_class':cls,'passenger_count':2,'wheelchair_accessible':True}
    call('/v1/trips',trip,expect=201)
    return '/v1/trips/'+trip['id']
def request():
    return {'dispatch_id':uid(),'expected_revision':1,'graph_sha256':sha,'radius_m':1000,'candidate_limit':8,'max_pickup_seconds':900}
loc=new_trip()
r=request()
call(loc+'/dispatch',r,key=None,expect=401)
call(loc+'/dispatch',r,key=readonly,expect=403)
call(loc+'/dispatch/preview',r,key=other,expect=404)
call(loc+'/dispatch/preview',{**r,'candidate_limit':13},expect=400)
call(loc+'/dispatch/preview',{**r,'graph_sha256':'a'*64},expect=400)
preview=call(loc+'/dispatch/preview',r,key=readonly)
assert preview['disposition']=='ranked' and preview['considered']==2 and len(preview['ranked'])==2,preview
assert preview['ranked'][0]['quote']['pickup_seconds']<=preview['ranked'][1]['quote']['pickup_seconds']
assert call(loc)['state']=='requested'
with ThreadPoolExecutor(max_workers=2) as pool:
    x,y=list(pool.map(lambda _:call(loc+'/dispatch',r),range(2)))
assert x['decision']==y['decision'] and x['replayed']!=y['replayed'],(x,y)
decision=x['decision']
assert decision['trip']['state']=='assigned' and decision['selected_index']==0
assert decision['trip']['assignment']['vehicle_id']==preview['ranked'][0]['vehicle_id']
attempt=loc+'/dispatch/'+r['dispatch_id']
assert call(attempt,key=readonly)==decision
call(attempt,key=other,expect=404)
call(loc+'/dispatch',{**r,'max_pickup_seconds':800},expect=409)
assert call(loc+'/commands',{'command_id':uid(),'expected_revision':2,'transition':{'action':'accept'}})['trip']['state']=='accepted'
assert call(loc+'/dispatch',r)['decision']==decision
assert len(call(loc+'/journal')['items'])==3
n=new_trip('business');nr=request()
o=call(n+'/dispatch',nr)
assert o['decision']['plan']['disposition']=='no_eligible_supply' and o['decision']['trip']['state']=='requested'
assert call(n+'/dispatch',nr)['replayed']
n=new_trip(dropoff={'lon':46.8,'lat':24.8});nr=request()
o=call(n+'/dispatch',nr)
assert o['decision']['plan']['disposition']=='no_feasible_route',o
assert o['decision']['trip']['state']=='requested'
print('Dispatch HTTP smoke passed: graph ETA, read-only preview, concurrent replay, allocation, tenant isolation, no-supply and no-route decisions')
PY
kill -TERM "$pid"
wait "$pid"
pid=
