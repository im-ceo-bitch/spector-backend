#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18099 SPECTOR_GRPC_ADDR=127.0.0.1:15069 SPECTOR_MOBILE_HTTP_ADDR=127.0.0.1:18100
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
geo="${SPECTOR_GEOCODING_BINARY:-target/debug/spector-geocoding}"
maps="${SPECTOR_MAPS_DELIVERY_BINARY:-target/debug/spector-maps-delivery}"
"$geo" build --map-root "$work/maps" --region saudi-synthetic --release v1 --dataset osm --graph "$work/graph.json" --output "$work/gazetteer.json" > "$work/geo.log"
"$maps" build --map-root "$work/maps" --region saudi-synthetic --release v1 --graph "$work/graph.json" --gazetteer "$work/gazetteer.json" --output "$work/region.pmtiles" > "$work/map.log"
export SPECTOR_MOBILE_GAZETTEER_PATH="$work/gazetteer.json" SPECTOR_MOBILE_MAP_ARCHIVE_PATH="$work/region.pmtiles"
export SPECTOR_MOBILE_MAP_SHA256="$(sha256sum "$work/region.pmtiles" | cut -d' ' -f1)"
export SPECTOR_MOBILE_MAP_BASE_URL=http://127.0.0.1:18100
export SPECTOR_MOBILE_SIMULATION_SCENARIO_PATH=labs/examples/simulation/riyadh-airport.json
export MOBILE_AIRPORT
MOBILE_AIRPORT=$(python3 -c 'import uuid;print(uuid.uuid4())')
export SMOKE_TENANT SMOKE_OTHER SMOKE_TOKEN SMOKE_OTHER_TOKEN SMOKE_READ_TOKEN
SMOKE_TENANT=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_OTHER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_OTHER_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_READ_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
export SPECTOR_API_KEYS_JSON
SPECTOR_API_KEYS_JSON=$(python3 -c 'import os,json;print(json.dumps([dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_TOKEN"],scope="read_write"),dict(tenant_id=os.environ["SMOKE_OTHER"],token=os.environ["SMOKE_OTHER_TOKEN"],scope="read_only"),dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_READ_TOKEN"],scope="read_only")]))')
export MOBILE_TARIFF MOBILE_ONE MOBILE_TWO MOBILE_EXPIRED MOBILE_SESSION MOBILE_SECOND
MOBILE_TARIFF=$(python3 -c 'import uuid;print(uuid.uuid4())')
MOBILE_SESSION=$(python3 -c 'import uuid;print(uuid.uuid4())')
MOBILE_SECOND=$(python3 -c 'import uuid;print(uuid.uuid4())')
MOBILE_ONE=$(python3 -c 'import secrets;print(secrets.token_hex(32))')
MOBILE_TWO=$(python3 -c 'import secrets;print(secrets.token_hex(32))')
MOBILE_EXPIRED=$(python3 -c 'import secrets;print(secrets.token_hex(32))')
export SPECTOR_MOBILE_SESSIONS_JSON
SPECTOR_MOBILE_SESSIONS_JSON=$(python3 -c 'import json,time,os,hashlib,uuid; print(json.dumps([dict(tenant_id=os.environ["SMOKE_TENANT"],session_id=s,secret_sha256=hashlib.sha256(os.environ[k].encode()).hexdigest(),expires_at_ms=int(time.time()*1000)+delta,tariff_ids=[os.environ["MOBILE_TARIFF"]],demo_enabled=(k in ("MOBILE_ONE","MOBILE_TWO")),mobility_policy_ids=[os.environ["MOBILE_AIRPORT"]] if k=="MOBILE_TWO" else []) for k,s,delta in [("MOBILE_ONE",os.environ["MOBILE_SESSION"],3600000),("MOBILE_TWO",os.environ["MOBILE_SECOND"],3600000),("MOBILE_EXPIRED",str(uuid.uuid4()),-1000)]]))')
"$binary" >"$work/server.log" 2>&1 &
pid=$!
ready=false
for _ in $(seq 1 100); do
  if curl -fsS --max-time 2 http://127.0.0.1:18099/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor
root='http://127.0.0.1:18099'; edge='http://127.0.0.1:18100'
op=os.environ['SMOKE_TOKEN']; a=os.environ['MOBILE_ONE']; b=os.environ['MOBILE_TWO']; expired=os.environ['MOBILE_EXPIRED']
def call(path, body=None, key=op, expect=200, method=None, origin=None):
    headers={'Authorization':'Bearer '+key} if key else {}
    if body is not None:
        headers['Content-Type']='application/json'; body=json.dumps(body).encode()
    req=urllib.request.Request((origin or (edge if path.startswith("/v1/mobile") else root))+path,data=body,headers=headers,method=method)
    try:
        with urllib.request.urlopen(req,timeout=20) as r:
            assert r.status==expect,(path,r.status,expect)
            if path.startswith('/v1/mobile'): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        data=e.read()
        assert e.code==expect,(path,e.code,expect,data)
        return json.loads(data)
def uid(): return str(uuid.uuid4())
prefix='/v1/mobile'
sha=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
assert 'mobile_passenger_sandbox_rest_v1' in call('/v1/info')['capabilities']
call(prefix+'/session',key=op,expect=401)
call(prefix+'/session',key=expired,expect=401)
call('/v1/trips',key=a,expect=401)
call('/v1/trips',key=op,expect=404,origin=edge)
call('/v1/sandbox/runs',key=op,expect=404,origin=edge)
call(prefix+'/session',key=a,expect=404,origin=root)
call('/v1/fare/tariffs',key=a,expect=401)
now=int(time.time()*1000)
tariff={'id':os.environ['MOBILE_TARIFF'],'code':'mobile-'+uid(),'version':1,'market':'riyadh','service_class':'comfort','kind':'app_upfront','source':'synthetic','approval_ref':'fixture-only',
        'graph_sha256':sha,'valid_from_ms':now-60000,'valid_until_ms':now+600000,'quote_ttl_seconds':120,
        'base_halalas':500,'per_km_halalas':200,'per_minute_halalas':60,'booking_halalas':100,'fixed_discount_halalas':0,
        'multiplier_bps':10000,'max_multiplier_bps':10000,'min_halalas':700,'max_halalas':5000,
        'tax':{'mode':'inclusive','vat_bps':1500,'treatment_ref':'fixture-vat'},'platform_share_bps':1500,'avoid_tolls':False}
call('/v1/fare/tariffs',tariff,expect=201)
session=call(prefix+'/session',key=a)
assert session['mode']=='sandbox' and session['session_id']==os.environ['MOBILE_SESSION'] and session['service_classes']==['comfort']
assert session['map']['graph_sha256']==sha and session['sandbox_enabled'] and session['driver_simulation_enabled']
version=session['map']['version']
style=call('/maps/'+version+'/style-en.json',key=None,origin=edge)
assert style['version']==8 and 'spector' in style['sources']
assert call('/maps/current.json',key=None,origin=edge)['version']==version
search=call('/v1/mobile/search',{'query':'Synthetic Main','language':'en'},key=a)
assert search['hits'] and search['status']=='ok' and search['search_version']=='saudi-search-v2'
assert search['graph_sha256']==sha and search['gazetteer_sha256']==json.load(open(os.environ['SPECTOR_MOBILE_GAZETTEER_PATH']))['sha256']
assert search['overlay_sha256'] is None and all(h['address_verified'] is False and h['source']['license']=='ODbL-1.0' for h in search['hits'])
short=call('/v1/mobile/search',{'query':'ABCD ۱۲۳۴'},key=a)
assert short['status']=='official_short_address_unavailable' and not short['hits']
assert not call('/v1/mobile/search',{'query':'','structured_address':{'building_number':'9999999999999999'}},key=a)['hits']
call('/v1/mobile/search',{'query':'Synthetic Main'},key=op,expect=401)
rev=call('/v1/mobile/reverse',{'coordinate':{'lon':46.6705,'lat':24.7}},key=a)
assert rev['graph_sha256']==sha and not rev['address_verified']
pu=call('/v1/mobile/pickup',{'coordinate':{'lon':46.6705,'lat':24.7}},key=a)
assert pu['candidates'] and not pu['stopping_permission_verified']
assert pu['pickup_version']=='saudi-pickup-v2' and pu['access_sha256'] is None
assert pu['fallback_required'] and all(x['walking']['status']=='unavailable' for x in pu['candidates'])
assert not pu['pedestrian_access_verified'] and not pu['curb_side_verified']
assert pu['policy_status']=='no_applicable_operator_zone'
call(prefix+'/pickup',{'coordinate':{'lon':46.6705,'lat':24.7},'radius_m':999},key=a,expect=400)
job_id=uid()
job=call(prefix+'/sandbox/runs',{'run_id':job_id,'requests':1000},key=a)
assert job['total_requests']==1000
call(prefix+'/sandbox/runs/'+job_id,key=b,expect=404)
call('/v1/sandbox/runs/'+job_id,key=op,expect=404)
for _ in range(100):
    job=call(prefix+'/sandbox/runs/'+job_id,key=a)
    if job['status']!='running': break
    time.sleep(.2)
assert job['status']=='completed' and job['report']['synthetic'] and job['report']['total_requests']==1000,job
j={'pickup':{'lon':46.6705,'lat':24.7},'dropoff':{'lon':46.6718,'lat':24.7}}
r=call(prefix+'/route',j,key=a)
assert r['graph_sha256']==sha and r['distance_m']>0 and r['driving_seconds']>0 and len(r['geometry'])>=2
before=call('/v1/trips')['items']
q=call(prefix+'/quotes',j,key=a)[0]
assert q['currency']=='SAR' and q['total_halalas']>=700 and q['distance_m']>0
assert call('/v1/trips')['items']==before
assert call(prefix+'/bookings/active',key=a) is None
booking={'booking_id':uid(),'quote_id':q['id'],'expected_total_halalas':q['total_halalas']}
call(prefix+'/bookings',booking,key=b,expect=404)
call(prefix+'/bookings',{**booking,'expected_total_halalas':1},key=a,expect=409)
# Genuine supply in the same scoped fleet; dispatch uses the real engine.
p,d,v,s=[uid() for _ in range(4)]
for entry in [
    {'kind':'provider','id':p,'external_ref':p,'label':'Synthetic mobile','provider_kind':'partner'},
    {'kind':'driver','id':d,'fleet_id':p,'external_ref':d},
    {'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':False}]:
    call('/v1/fleet/registry',entry,expect=201)
    call('/v1/fleet/registry/'+entry['kind']+'/'+entry['id']+'/status',{'expected_revision':1,'enabled':True})
call('/v1/fleet/sessions',{'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v},expect=201)
call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[{'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.6702,'lat':24.7},'accuracy_m':3}]},expect=201)
context=call(prefix+'/context',{**j,'service_class':'comfort'},key=a)
assert context['nearby_available']==1 and context['radius_m']==3000
with ThreadPoolExecutor(max_workers=2) as pool:
    x,y=list(pool.map(lambda _:call(prefix+'/bookings',booking,key=a),range(2)))
assert x['id']==y['id'] and x['booking_id']==booking['booking_id']
id=x['id']; path=prefix+'/bookings/'+id
actual=call(path,key=a)
if os.environ.get('SPECTOR_MOBILE_BATCH_DISPATCH')=='true':
    for _ in range(100):
        if actual['state']=='assigned':break
        time.sleep(.1);actual=call(path,key=a)
    qv=call('/v1/trips/'+id+'/dispatch/queue')
    assert qv['last_result']=='assigned'
    assert call('/v1/trips/'+id+'/dispatch/queue/history')['items'][0]['result']=='assigned'
assert actual['state']=='assigned',actual
assert actual['quote']==q and 'assignment' not in actual and actual['revision']==2
assert actual['telemetry']['coordinate']['lon']==46.6702 and 'vehicle_id' not in actual['telemetry']
# CORE-05 passenger ETA projection uses exactly the owned booking and same pinned engine.
eta=call(path+'/eta',key=a)
assert eta['trip_id']==id and eta['trip_revision']==actual['revision'] and eta['live_leg']=='pickup',eta
assert eta['live_status']=='estimated' and eta['estimated_pickup_at_ms'] and eta['passenger_road_ms']>0,eta
assert eta['live_basis']=='static_baseline' and eta['live_arrival_at_ms'],eta
assert not ({'observation','cohort','dispatch_id','vehicle_id','graph_sha256','advice','route'} & eta.keys()),eta
call(path+'/eta',key=b,expect=404)
call(path+'/eta',key=None,expect=401)
call(path+'/eta',key=op,expect=401)

assert call(prefix+'/bookings/active',key=a)['id']==id
call(path,key=b,expect=404);call(path+'/cancel',{},key=b,expect=404)
assert call(prefix+'/bookings/active',key=b) is None
assert call('/v1/trips/'+id+'/fare')['accepted']['quote']['breakdown']['total_halalas']==q['total_halalas']
assert len(call('/v1/trips')['items'])==len(before)+1
q2=call(prefix+'/quotes',j,key=a)[0]
call(prefix+'/bookings',{'booking_id':uid(),'quote_id':q2['id'],'expected_total_halalas':q2['total_halalas']},key=a,expect=409)
# Operator drives real state; passenger is read-only except cancellation.
call(path+'/advance',{'command_id':uid(),'expected_revision':2},key=b,expect=404)
advance={'command_id':uid(),'expected_revision':2}
call(path+'/advance',advance,key=a)
assert call(path+'/advance',advance,key=a)['revision']==3
call(path+'/advance',{**advance,'expected_revision':3},key=a,expect=409)
assert call(path,key=a)['state']=='accepted'
cancelled=call(path+'/cancel',{},key=a)
assert cancelled['state']=='cancelled' and cancelled['revision']==4
assert call(path+'/cancel',{},key=a)==cancelled
assert call(prefix+'/bookings/active',key=a) is None
assert call(prefix+'/bookings',booking,key=a)==cancelled
call(prefix+'/bookings',{**booking,'quote_id':q2['id']},key=a,expect=409)
# Airport-aware booking: exact policy and FIFO ticket, no ordinary dispatch.
d2,v2,s2=uid(),uid(),uid()
for entry in [{'kind':'driver','id':d2,'fleet_id':p,'external_ref':d2},{'kind':'vehicle','id':v2,'fleet_id':p,'external_ref':v2,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':False}]:
    call('/v1/fleet/registry',entry,expect=201)
    call('/v1/fleet/registry/'+entry['kind']+'/'+entry['id']+'/status',{'expected_revision':1,'enabled':True})
call('/v1/fleet/sessions',{'id':s2,'fleet_id':p,'driver_id':d2,'vehicle_id':v2},expect=201)
call('/v1/telemetry/fixes',{'vehicle_id':v2,'fixes':[{'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.6702,'lat':24.7},'accuracy_m':3}]},expect=201)
policy=os.environ['MOBILE_AIRPORT']
now=int(time.time()*1000)
def zone(lon,r):return dict(center=dict(lon=lon,lat=24.7),radius_m=r)
call('/v1/mobility/policies',dict(id=policy,code='mobile-airport-'+uid(),version=1,graph_sha256=sha,source='synthetic',approval_ref='fixture-only',valid_from_ms=now-60000,valid_until_ms=now+600000,service=dict(kind='airport_queue',airport_iata='RUH',terminal='Synthetic terminal',pickup=zone(46.6705,30),staging=zone(46.6703,40),fleet_ids=[p],service_class='comfort',capacity=2,ticket_ttl_seconds=300,max_pickup_radius_m=1000,max_pickup_seconds=300,avoid_tolls=False)),expect=201)
staging_check=call(prefix+'/pickup',{'coordinate':{'lon':46.6703,'lat':24.7}},key=b)
assert staging_check['policy_status']=='sandbox_staging_not_passenger_pickup' and not staging_check['candidates']
unbound=call(prefix+'/pickup',{'coordinate':{'lon':46.6703,'lat':24.7}},key=a)
assert unbound['policy_status']=='no_applicable_operator_zone'
allowed_pickup=call(prefix+'/pickup',{'coordinate':{'lon':46.67075,'lat':24.7}},key=b)
assert allowed_pickup['policy_status']=='sandbox_airport_zone_limited'

base='/v1/mobility/airports/'+policy
ticket=uid()
call(base+'/tickets',dict(ticket_id=ticket,session_id=s2,expected_session_revision=1),expect=201)
ctx=call(prefix+'/context',{**j,'service_class':'comfort'},key=b)
assert ctx['facilities']==[{'kind':'airport_queue','label':'RUH · Synthetic terminal','waiting':1}]
aq=call(prefix+'/quotes',j,key=b)[0]
ride=call(prefix+'/bookings',{'booking_id':uid(),'quote_id':aq['id'],'expected_total_halalas':aq['total_halalas']},key=b)
assert ride['state']=='assigned',ride
assert not call(base+'/queue')['waiting']
airport_path=prefix+'/bookings/'+ride['id']
for state in ['accepted','arrived','in_progress','completed']:
    ride=call(airport_path+'/advance',{'command_id':uid(),'expected_revision':ride['revision']},key=b)
    assert ride['state']==state,ride
print('Mobile smoke passed: isolated pairing, pinned map/geocoding/pickup, supply, actual simulation, quotes, ordinary and FIFO airport dispatch, driver simulation, cancellation, recovery and replay')
PY
