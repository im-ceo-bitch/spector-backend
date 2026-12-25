#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18088 SPECTOR_GRPC_ADDR=127.0.0.1:15059
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true SPECTOR_RUNTIME_MODE=sandbox
work=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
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
  if curl -fsS --max-time 2 http://127.0.0.1:18088/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18088'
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
            if path.startswith(('/v1/fleet','/v1/trips','/v1/demand')): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/fleet','/v1/trips','/v1/demand')): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
from concurrent.futures import ThreadPoolExecutor
assert 'demand_intelligence_rest_v1' in call('/v1/info')['capabilities']
now=int(time.time()*1000)
slot=1800000; week=7*24*60*60*1000
target=(now//slot+1)*slot
zones=[dict(id='west',west=46.65,east=46.67,south=24.69,north=24.71),dict(id='east',west=46.67,east=46.69,south=24.69,north=24.71)]
req=dict(market='riyadh-demo',service_class='comfort',zones=zones,trips_per_vehicle=1,reserve_vehicles_per_zone=0)
analysis='/v1/demand/analysis'
coverage='/v1/demand/coverage'
call(analysis,req,key=None,expect=401)
call(analysis,{**req,'zones':[zones[0],zones[0]]},expect=400)
r=call(analysis,req,key=readonly)
assert r['advisory_only'] and r['runtime_mode']=='sandbox'
assert r['zones'][0]['expected_requests_milli'] is None
call(coverage,dict(slot_start_ms=target,evidence_ref='future'),expect=400)
for i in range(1,5):
    c=dict(slot_start_ms=target-i*week,evidence_ref='synthetic-'+str(i))
    call(coverage,c,key=readonly,expect=403)
    assert not call(coverage,c,expect=201)['replayed']
    assert call(coverage,c)['replayed']
    call(coverage,{**c,'evidence_ref':'conflict'},expect=409)
p=uid();d=uid();v=uid();s=uid()
registry='/v1/fleet/registry'
for item in [
    {'kind':'provider','id':p,'external_ref':p,'label':'Synthetic Riyadh','provider_kind':'partner'},
    {'kind':'driver','id':d,'fleet_id':p,'external_ref':d},
    {'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True}]:
    call(registry,item,expect=201)
    call(registry+'/'+item['kind']+'/'+item['id']+'/status',{'expected_revision':1,'enabled':True})
call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.66,'lat':24.7},'accuracy_m':3}
call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
trip={'id':uid(),'external_ref':uid(),'pickup':{'lon':46.661,'lat':24.7},'dropoff':{'lon':46.675,'lat':24.7},'service_class':'comfort','passenger_count':1,'wheelchair_accessible':False}
call('/v1/trips',trip,expect=201)
time.sleep(.02)
r=call(analysis,req)
assert r['schedule']['forecast']['start_ms']==target
assert r['zones'][0]['comparable_slots']==4 and r['zones'][0]['expected_requests_milli']==0
assert r['zones'][0]['available_vehicles']==1 and r['zones'][0]['current_requests']==1
assert r['zones'][0]['surplus_vehicles']==1
assert r['zones'][1]['available_vehicles']==0
o=call(analysis,req,key=other)
assert o['zones'][0]['available_vehicles']==0 and o['zones'][0]['expected_requests_milli'] is None
assert o['zones'][0]['current_requests']==0
# Claim the available vehicle through real trip assignment, not a demand mutation.
call('/v1/trips/'+trip['id']+'/commands',{'command_id':uid(),'expected_revision':1,'transition':{'action':'assign','session_id':s,'expected_session_revision':1,'max_pickup_distance_m':1000}})
r=call(analysis,req)
assert r['zones'][0]['available_vehicles']==0 and r['zones'][0]['current_requests']==1
print('Demand coverage, tenant-scoped forecast and live supply smoke passed')
PY
