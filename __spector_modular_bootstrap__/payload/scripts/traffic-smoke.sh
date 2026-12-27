#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18082 SPECTOR_GRPC_ADDR=127.0.0.1:15053
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true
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
export SMOKE_TENANT SMOKE_OTHER SMOKE_TOKEN SMOKE_OTHER_TOKEN SMOKE_DRIVER SMOKE_STALE_DRIVER
SMOKE_DRIVER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_STALE_DRIVER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_TENANT=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_OTHER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_OTHER_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
export SPECTOR_API_KEYS_JSON
SPECTOR_API_KEYS_JSON=$(python3 -c 'import os,json;print(json.dumps([dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_TOKEN"],scope="read_write"),dict(tenant_id=os.environ["SMOKE_OTHER"],token=os.environ["SMOKE_OTHER_TOKEN"],scope="read_only")]))')
"$binary" >"$work/server.log" 2>&1 &
pid=$!
ready=false
for _ in $(seq 1 100); do
  if curl -fsS --max-time 2 http://127.0.0.1:18082/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import os,json,time,uuid,urllib.request,urllib.error
root='http://127.0.0.1:18082'
token=os.environ['SMOKE_TOKEN']
def get(path, token=None, body=None, expect=200):
    headers={'Authorization':'Bearer '+token} if token else {}
    if body is not None:
        headers['Content-Type']='application/json'
        body=json.dumps(body).encode()
    req=urllib.request.Request(root+path,data=body,headers=headers)
    try:
        with urllib.request.urlopen(req,timeout=5) as resp:
            assert resp.status==expect,(resp.status,expect)
            if path.startswith(('/v1/traffic','/v1/eta')): assert resp.headers['Cache-Control']=='private, no-store'
            return json.load(resp)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
get('/v1/traffic/manifest',expect=401)
assert get('/v1/traffic/manifest',token)['snapshot_status']=='missing'
caps=get('/v1/info',token)['capabilities']
assert 'traffic_intelligence_rest_v1' in caps and 'eta_planning_rest_v1' in caps
sha=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
route={'graph_sha256':sha,'origin':{'lon':46.6702,'lat':24.7},'destination':{'lon':46.6708,'lat':24.7}}
get('/v1/eta/route',body=route,expect=401)
static=get('/v1/eta/route',token,route)
assert static['context']['snapshot_status']=='missing'
assert static['leg']['coverage']['basis']=='static_baseline'
assert static['leg']['driving_seconds']==static['leg']['baseline_driving_seconds']
t=int(time.time()*1000)
for _ in range(3):
    body={'vehicle_id':str(uuid.uuid4()),'fixes':[
        {'sample_id':str(uuid.uuid4()),'recorded_at_ms':t-d,'coordinate':{'lon':lon,'lat':24.7},
         'accuracy_m':3.,'speed_mps':None,'heading_deg':None}
        for d,lon in [(21000,46.6702),(1000,46.6708)]]}
    r=get('/v1/telemetry/fixes',token,body,expect=201)
    assert all(x['record']['disposition']=='published' for x in r['receipts'])
for key,age in [('SMOKE_DRIVER',1000),('SMOKE_STALE_DRIVER',45000)]:
    body={'vehicle_id':os.environ[key],'fixes':[{
        'sample_id':str(uuid.uuid4()),'recorded_at_ms':t-age,
        'coordinate':{'lon':46.6702,'lat':24.7},'accuracy_m':3.,'speed_mps':None,'heading_deg':None}]}
    get('/v1/telemetry/fixes',token,body,expect=201)
PY
"$binary" --build-traffic "$SMOKE_TENANT" "$SPECTOR_TRAFFIC_GRAPH_PATH" > "$work/publish.log"
python3 - <<'PY'
import os,json,urllib.request,urllib.error
root='http://127.0.0.1:18082'
token=os.environ['SMOKE_TOKEN']
other=os.environ['SMOKE_OTHER_TOKEN']
graph=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))
sha=graph['sha256']
id=next(i for i,e in enumerate(graph['graph']['edges']) if e['osm_way']==100)
other_id=next(i for i,e in enumerate(graph['graph']['edges']) if e['osm_way']==101)
def get(path, key=token, expect=200):
    req=urllib.request.Request(root+path,headers={'Authorization':'Bearer '+key})
    try:
        with urllib.request.urlopen(req,timeout=5) as r:
            assert r.status==expect
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
manifest=get('/v1/traffic/manifest')
assert manifest['snapshot_status']=='fresh' and manifest['graph_sha256']==sha and manifest['snapshot']['observed_edges']==1
base='/v1/traffic/edges'
r=get(f'{base}/{id}?graph_sha256={sha}')
e=r['edges'][0]
assert e['speed_source']=='fleet_probes' and e['condition']=='severe' and e['observation']['distinct_vehicles']==3,e
assert 10<e['effective_speed_kmh']<12
r=get(f'{base}?graph_sha256={sha}&ids={id},{other_id}')
assert [e['edge_id'] for e in r['edges']]==[id,other_id]
assert r['edges'][1]['speed_source']=='static_baseline'
r=get(f'{base}/{id}?graph_sha256={sha}',other)
assert r['snapshot_status']=='missing' and r['edges'][0]['observation'] is None
get(f'{base}/{id}',expect=400)
get(f'{base}/{id}?graph_sha256={"0"*64}',expect=400)
get(f'{base}?graph_sha256={sha}&ids={id},{id}',expect=400)
get(f'{base}/4294967295?graph_sha256={sha}',expect=400)
def post(path, body, key=token, expect=200, code=None):
    req=urllib.request.Request(root+path,data=json.dumps(body).encode(),headers={'Authorization':'Bearer '+key,'Content-Type':'application/json'})
    try:
        with urllib.request.urlopen(req,timeout=5) as r:
            assert r.status==expect
            assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if code: assert json.load(e)['code']==code
q=dict(graph_sha256=sha,origin=dict(lon=46.6702,lat=24.7),destination=dict(lon=46.6708,lat=24.7))
r=post('/v1/eta/route',q)
assert r['context']['snapshot_status']=='fresh'
assert r['leg']['coverage']['basis']=='fleet_probes'
assert r['leg']['driving_seconds']>r['leg']['baseline_driving_seconds']
assert 20<=r['leg']['driving_seconds']<=21
assert r['leg']['route']['cost_model']=='saudi-taxi-speed-overlay-v1'
other_r=post('/v1/eta/route',q,other)
assert other_r['leg']['coverage']['basis']=='static_baseline' and other_r['context']['snapshot_status']=='missing'
post('/v1/eta/route',dict(q,graph_sha256='0'*64),expect=400,code='invalid_request')
post('/v1/eta/route',dict(q,destination=dict(lon=47.,lat=25.)),expect=422,code='no_route')
ride=dict(graph_sha256=sha,vehicle_id=os.environ['SMOKE_DRIVER'],pickup=dict(lon=46.6705,lat=24.7),
    destination=dict(lon=46.6718,lat=24.7),pickup_wait_seconds=30)
r=post('/v1/eta/ride',ride)
assert r['pickup']['route']['destination_snap']['coordinate']==r['passenger']['route']['origin_snap']['coordinate']
assert r['pickup']['coverage']['basis']=='fleet_probes' and r['passenger']['coverage']['basis']=='mixed'
assert r['passenger']['estimated_departure_at_ms']==r['pickup']['estimated_arrival_at_ms']+30000
assert r['total_elapsed_seconds']==r['pickup']['driving_seconds']+30+r['passenger']['driving_seconds']
post('/v1/eta/ride',ride,other,expect=422,code='vehicle_location_unavailable')
post('/v1/eta/ride',dict(ride,vehicle_id=os.environ['SMOKE_STALE_DRIVER']),expect=422,code='vehicle_location_unavailable')
PY
kill -TERM "$pid"
wait "$pid"
pid=
echo "Traffic smoke: real HTTP, GPS + PostgreSQL, operator publication without restart, edge batch, graph pin, tenant isolation, fallback, route ETA and two-leg ride ETA passed"
