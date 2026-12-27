#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18087 SPECTOR_GRPC_ADDR=127.0.0.1:15058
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
  if curl -fsS --max-time 2 http://127.0.0.1:18087/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18087'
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
            if path.startswith(('/v1/fleet','/v1/trips','/v1/fare')): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/fleet','/v1/trips','/v1/fare')): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
from concurrent.futures import ThreadPoolExecutor
sha=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
assert 'pricing_fare_rest_v1' in call('/v1/info')['capabilities']
p=uid();d=uid();v=uid();s=uid()
registry='/v1/fleet/registry'
for r in [
    {'kind':'provider','id':p,'external_ref':p,'label':'Synthetic Riyadh','provider_kind':'partner'},
    {'kind':'driver','id':d,'fleet_id':p,'external_ref':d},
    {'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True}]:
    call(registry,r,expect=201);call(registry+'/'+r['kind']+'/'+r['id']+'/status',{'expected_revision':1,'enabled':True})
call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.6702,'lat':24.7},'accuracy_m':3}
call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
now=int(time.time()*1000)
tariff={'id':uid(),'code':'riyadh-'+uid(),'version':1,'market':'riyadh','service_class':'comfort','kind':'app_upfront','source':'synthetic','approval_ref':'fixture-only',
        'graph_sha256':sha,'valid_from_ms':now-60000,'valid_until_ms':now+600000,'quote_ttl_seconds':120,
        'base_halalas':500,'per_km_halalas':200,'per_minute_halalas':60,'booking_halalas':100,'fixed_discount_halalas':0,
        'multiplier_bps':10000,'max_multiplier_bps':10000,'min_halalas':700,'max_halalas':5000,
        'tax':{'mode':'inclusive','vat_bps':1500,'treatment_ref':'fixture-vat'},'platform_share_bps':1500,'avoid_tolls':False}
pol='/v1/fare/tariffs'
call(pol,tariff,key=readonly,expect=403)
assert call(pol,tariff,expect=201)['item']['tariff']==tariff
assert call(pol,tariff)['replayed']
call(pol+'/'+tariff['id'],key=other,expect=404)
assert len(call(pol,key=readonly)['items'])==1
def trip():
    r={'id':uid(),'external_ref':uid(),'pickup':{'lon':46.6705,'lat':24.7},'dropoff':{'lon':46.6718,'lat':24.7},'service_class':'comfort','passenger_count':2,'wheelchair_accessible':True}
    call('/v1/trips',r,expect=201);return '/v1/trips/'+r['id']
loc=trip();r={'quote_id':uid(),'tariff_id':tariff['id'],'expected_revision':1}
qpath=loc+'/fare/quotes'
call(qpath,r,key=readonly,expect=403)
call(qpath,{**r,'distance_m':1},expect=400)
q=call(qpath,r,expect=201)['item']
assert q['binding_upfront'] and q['currency']=='SAR' and q['evidence']['distance_m']>0 and q['evidence']['graph_sha256']==sha
b=q['breakdown'];assert b['total_halalas']==b['net_halalas']+b['vat_halalas'];assert b['total_halalas']>=700
assert b['nominal_halalas']==max(700,min(5000,500+(200*q['evidence']['distance_m']+500)//1000+q['evidence']['driving_seconds']+100))
assert call(qpath,r)['replayed']
assert call(qpath+'/'+r['quote_id'],key=readonly)==q
call(qpath+'/'+r['quote_id'],key=other,expect=404)
call(qpath,{**r,'expected_revision':2},expect=409)
ar={'quote_id':r['quote_id'],'expected_revision':1}
with ThreadPoolExecutor(max_workers=2) as pool:
    x,y=list(pool.map(lambda _:call(loc+'/fare/accept',ar),range(2)))
assert x['replayed']!=y['replayed'] and x['item']==y['item']
call(loc+'/fare/finalize',{'expected_revision':1},expect=409)
retired=call(pol+'/'+tariff['id']+'/retire',{})['item']['retired_at_ms']
assert retired>0
other_trip=trip()
call(other_trip+'/fare/quotes',{'quote_id':uid(),'tariff_id':tariff['id'],'expected_revision':1},expect=409)
# Dispatch uses the same graph, picks the registered vehicle, price unchanged.
dispatch={'dispatch_id':uid(),'expected_revision':1,'graph_sha256':sha,'radius_m':1000}
assert call(loc+'/dispatch',dispatch)['decision']['trip']['state']=='assigned'
for rev,action in [(2,'accept'),(3,'arrive'),(4,'start'),(5,'complete')]:
    call(loc+'/commands',{'command_id':uid(),'expected_revision':rev,'transition':{'action':action}})
f=call(loc+'/fare/finalize',{'expected_revision':6})['item']
assert f['breakdown']==b and f['currency']=='SAR'
assert call(loc+'/fare/finalize',{'expected_revision':6})['replayed']
assert call(loc+'/fare')['finalized']==f
call(loc+'/fare',key=other,expect=404)
meter={**tariff,'id':uid(),'code':'meter-'+uid(),'kind':'meter_estimate','booking_halalas':0,'platform_share_bps':0}
call(pol,meter,expect=201)
mr={'quote_id':uid(),'tariff_id':meter['id'],'expected_revision':1}
m=call(other_trip+'/fare/quotes',mr,expect=201)['item']
assert not m['binding_upfront'] and m['breakdown']['time_halalas']==0
call(other_trip+'/fare/accept',{'quote_id':mr['quote_id'],'expected_revision':1},expect=422)
# Verify the actual source transaction produces a minimal enterprise feed.
import secrets, hashlib
ek=secrets.token_hex(32)
call('/v1/enterprise/connectors',{'config':{'id':uid(),'label':'Synthetic observer','topics':['fare'],'visibility':'tenant','trip_intake':False,'start_at':'earliest'},'secret_sha256':hashlib.sha256(ek.encode()).hexdigest()},expect=201)
events=call('/v1/enterprise/feed/pull',{'limit':100},key=ek)['events']
assert [e['kind'] for e in events]==['fare.accepted','fare.finalized'],events
for e in events:
    assert e['payload']['currency']=='SAR' and e['payload']['total_halalas']==b['total_halalas']
    assert e['payload']['vat_halalas']==b['vat_halalas'] and 'quote' not in e['payload']
print('Pricing HTTP smoke passed: pinned passenger route, halalas/VAT, immutable quote and agreement, retirement, dispatch, finalization, meter estimate-only, tenant isolation')
PY
kill -TERM "$pid"
wait "$pid"
pid=
