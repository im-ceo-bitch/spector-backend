#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18093 SPECTOR_GRPC_ADDR=127.0.0.1:15064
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
  if curl -fsS --max-time 2 http://127.0.0.1:18093/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18093'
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
            if path.startswith(('/v1/sandbox',)): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/sandbox',)): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
from copy import deepcopy
base='/v1/sandbox/runs'
assert 'simulation_sandbox_rest_v1' in call('/v1/info')['capabilities']
s=json.load(open('labs/examples/simulation/riyadh-airport.json'))
s['phases']=s['phases'][:1];s['phases'][0]['duration_seconds']=600;s['phases'][0]['requests']=300
rid=uid(); req={'run_id':rid,'scenario':s}
before=call('/v1/trips')
call(base,req,key=None,expect=401)
call(base,req,key=readonly,expect=403)
call(base,{'run_id':uid(),'scenario':{**s,'batch_size':33}},expect=400)
assert call(base,req,expect=202)['status']=='running'
assert call(base,req)['run_id']==rid
call(base,{'run_id':rid,'scenario':{**s,'seed':9}},expect=409)
call(base+'/'+rid,key=other,expect=404)
assert call(base,key=other)==[]
assert call(base+'/'+rid,key=readonly)['run_id']==rid
call(base+'/'+rid+'/cancel',{},key=readonly,expect=403)
def wait(id):
    deadline=time.monotonic()+60
    previous=0
    while time.monotonic()<deadline:
        r=call(base+'/'+id)
        assert r['processed_requests']>=previous
        previous=r['processed_requests']
        if r['status']!='running': return r
        time.sleep(.025)
    raise AssertionError('sandbox job did not finish')
r=wait(rid);assert r['status']=='completed',r
report=r['report'];assert report['total_requests']==300 and r['processed_requests']==300
assert report['runtime_mode']=='sandbox' and report['synthetic'] and report['currency']=='SAR'
assert report['route_evidence']['kind']=='assumed'
assert all(x['metrics']['counts']['requests']==300 for x in (report['baseline'],report['spector']))
assert call(base,req)['report']==report
assert call(base,key=readonly)[0]['report'] is None
# Native pinned road graph path is server-owned. Exercise real matrix routing.
p=deepcopy(s);p['zones']=p['zones'][:2];p['zones'][0]['center']={'lon':46.6705,'lat':24.7};p['zones'][1]['center']={'lon':46.6718,'lat':24.7}
p['phases'][0]['flows']=[{'from':0,'to':1,'weight':1},{'from':1,'to':0,'weight':1}]
p['routes']={'kind':'pinned_graph'}
p['tariff']['graph_sha256']=json.load(open(os.environ['SPECTOR_TRAFFIC_GRAPH_PATH']))['sha256']
bad=deepcopy(p);bad['tariff']['graph_sha256']='1'*64
call(base,{'run_id':uid(),'scenario':bad},expect=400)
pid=uid();call(base,{'run_id':pid,'scenario':p},expect=202)
g=wait(pid);assert g['status']=='completed',g
ev=g['report']['route_evidence']
assert ev['kind']=='pinned_graph_centroids' and ev['graph_sha256']==p['tariff']['graph_sha256']
assert ev['reachable_off_diagonal']>=1,ev
# Cancellation of large workload; capacity bounded while it is in progress.
large=json.load(open('labs/examples/simulation/million-requests.json'))
lid=uid();call(base,{'run_id':lid,'scenario':large},expect=202)
call(base,{'run_id':uid(),'scenario':large},expect=429)
cancel=call(base+'/'+lid+'/cancel',{})
assert cancel['cancellation_requested']
final=wait(lid);assert final['status']=='cancelled' and final['report'] is None
assert call('/v1/trips')==before
print('Simulation HTTP smoke passed: auth, scope, replay/conflict, isolated jobs, bounded capacity, cancellation, pinned route matrix, no trip writes')
PY
