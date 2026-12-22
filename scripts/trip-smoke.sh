#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18085 SPECTOR_GRPC_ADDR=127.0.0.1:15056
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true SPECTOR_RUNTIME_MODE=sandbox
work=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
unset SPECTOR_TRAFFIC_GRAPH_PATH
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
  if curl -fsS --max-time 2 http://127.0.0.1:18085/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18085'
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
p,d,v,s=uid(),uid(),uid(),uid()
registry='/v1/fleet/registry'
info=call('/v1/info')
assert 'trip_lifecycle_rest_v1' in info['capabilities'] and info['runtime_mode']=='sandbox'
for r in [{'kind':'provider','id':p,'external_ref':p,'label':'Riyadh trial','provider_kind':'partner'},
          {'kind':'driver','id':d,'fleet_id':p,'external_ref':d},
          {'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True}]:
    call(registry,r,expect=201)
    call(registry+'/'+r['kind']+'/'+r['id']+'/status',{'expected_revision':1,'enabled':True})
call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.67,'lat':24.7},'accuracy_m':3}
call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
trips='/v1/trips'
trip={'id':uid(),'external_ref':uid(),'pickup':{'lon':46.67,'lat':24.7},'dropoff':{'lon':46.68,'lat':24.71},'service_class':'comfort','passenger_count':2,'wheelchair_accessible':True}
call(trips,trip,key=None,expect=401)
call(trips,trip,key=readonly,expect=403)
assert call(trips,trip,expect=201)['trip']['state']=='requested'
assert not call(trips,trip)['created']
loc=trips+'/'+trip['id']
call(loc,key=other,expect=404)
assert call(loc,key=readonly)['state']=='requested'
def transition(rev,action,**kwargs):
    return {'command_id':uid(),'expected_revision':rev,'transition':{'action':action,**kwargs}}
commands=loc+'/commands'
a=transition(1,'assign',session_id=s,expected_session_revision=1,max_pickup_distance_m=1000.)
call(commands,a,key=readonly,expect=403)
assert call(commands,a)['trip']['state']=='assigned'
q='/v1/fleet/candidates?lon=46.67&lat=24.7&radius_m=1000'
assert not call(q)['candidates']
call(commands,transition(1,'accept'),expect=409)
call(commands,transition(2,'start'),expect=422)
for rev,action,state in [(2,'accept','accepted'),(3,'arrive','arrived'),(4,'start','in_progress'),(5,'complete','completed')]:
    assert call(commands,transition(rev,action))['trip']['state']==state
replay=call(commands,a)
assert replay['replayed'] and replay['trip']['state']=='assigned'
assert call(loc)['state']=='completed'
assert len(call(q)['candidates'])==1
journal=call(loc+'/journal?limit=2')
assert journal['has_more'] and journal['next_after_revision']==2
assert [x['revision'] for x in call(loc+'/journal?after_revision=2')['items']]==[3,4,5,6]
assert len(call(trips+'?state=completed')['items'])==1
print('Trip HTTP smoke passed: scope, tenant isolation, idempotency, lifecycle, claim visibility and journal cursor')
PY
kill -TERM "$pid"
wait "$pid"
pid=
