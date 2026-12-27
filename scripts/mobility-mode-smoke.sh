#!/usr/bin/env bash
# ONLY an empty disposable database. This sets a permanent production marker.
# Never supply a live DSN or reuse the sandbox test database for this test.
set -euo pipefail
: "${TEST_PRODUCTION_ADMIN_DATABASE_URL:?Supply administrator DSN to a NEW EMPTY disposable DB only}"
: "${TEST_PRODUCTION_DATABASE_URL:?Supply spector_runtime DSN to the same disposable database}"
export DATABASE_URL="$TEST_PRODUCTION_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18090 SPECTOR_GRPC_ADDR=127.0.0.1:15061
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=false SPECTOR_RUNTIME_MODE=production
unset SPECTOR_TRAFFIC_GRAPH_PATH
work=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
unset SPECTOR_API_KEYS_JSON
export SMOKE_TENANT SMOKE_TOKEN SPECTOR_API_KEYS_FILE
SMOKE_TENANT=$(python3 -c 'import uuid;print(uuid.uuid4())')
SPECTOR_API_KEYS_FILE="$work/credentials.json"
python3 scripts/operator-credential.py --tenant "$SMOKE_TENANT" --scope read_write --registry "$SPECTOR_API_KEYS_FILE" --client-secret "$work/client-token" >/dev/null
SMOKE_TOKEN=$(cat "$work/client-token")
DATABASE_URL="$TEST_PRODUCTION_ADMIN_DATABASE_URL" "$binary" --migrate-only >"$work/migrate.log" 2>&1 || { cat "$work/migrate.log"; exit 1; }
# The test DBA must have created a fresh limited login named spector_runtime.
psql "$TEST_PRODUCTION_ADMIN_DATABASE_URL" -X -v ON_ERROR_STOP=1 -f ops/production/runtime-grants.sql >"$work/grants.log" 2>&1 || { cat "$work/grants.log"; exit 1; }
if SPECTOR_AUTO_MIGRATE=true "$binary" >"$work/auto.log" 2>&1; then
    echo "Production accepted automatic migration" >&2; exit 1
fi
if DATABASE_URL="$TEST_PRODUCTION_ADMIN_DATABASE_URL" "$binary" >"$work/privileged.log" 2>&1; then
    echo "Production accepted privileged serving role" >&2; exit 1
fi
if SPECTOR_MOBILE_HTTP_ADDR=127.0.0.1:8081 "$binary" >"$work/mobile.log" 2>&1; then
    echo "Production accepted sandbox configuration" >&2; exit 1
fi
"$binary" >"$work/server.log" 2>&1 &
pid=$!
ready=false
for _ in $(seq 1 100); do
  if curl -fsS --max-time 2 http://127.0.0.1:18090/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18090'
def call(path,body=None,expect=200,key=None):
    headers={'Authorization':'Bearer '+(key or os.environ['SMOKE_TOKEN'])}
    if body is not None:
        headers['Content-Type']='application/json'
        body=json.dumps(body).encode()
    try:
        with urllib.request.urlopen(urllib.request.Request(root+path,data=body,headers=headers),timeout=5) as r:
            assert r.status==expect,(r.status,expect)
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        return json.load(e)
now=int(time.time()*1000)
# Fake coordinates and approval ref only on this disposable production-mode DB.
policy=dict(id=str(uuid.uuid4()),code='mode-fixture',version=1,graph_sha256='a'*64,source='synthetic',approval_ref='disposable-mode-fixture-only',
    valid_from_ms=now-1000,valid_until_ms=now+600000,service=dict(kind='regional_corridor',origin_label='Fixture A',destination_label='Fixture B',
    origin=dict(center=dict(lon=46.67,lat=24.7),radius_m=30),destination=dict(center=dict(lon=46.68,lat=24.7),radius_m=30),
    service_classes=['comfort'],max_distance_m=10000,max_driving_seconds=600,avoid_tolls=False))
assert call('/v1/info')['runtime_mode']=='production'
assert 'simulation_sandbox_rest_v1' not in call('/v1/info')['capabilities']
call('/v1/sandbox/runs',expect=403)
call('/v1/sandbox/runs',{'run_id':str(uuid.uuid4()),'scenario':{}},expect=403)
assert call('/v1/mobility/policies',policy,expect=403)['code']=='policy_inactive'
policy['source']='operator_approved'
assert call('/v1/mobility/policies',policy,expect=201)['item']['policy']['source']=='operator_approved'
import secrets,hashlib
k=secrets.token_hex(32)
connector=call('/v1/enterprise/connectors',{'config':{'id':str(uuid.uuid4()),'label':'Disposable production-mode fixture','topics':['mobility'],'visibility':'tenant','trip_intake':False,'start_at':'earliest'},'secret_sha256':hashlib.sha256(k.encode()).hexdigest()},expect=201)
assert connector['item']['runtime_mode']=='production'
feed=call('/v1/enterprise/feed/pull',{'limit':100},key=k)
assert feed['runtime_mode']=='production' and len(feed['events'])==1
# Digest is not itself a credential; private cache-control applies on all results.
with urllib.request.urlopen(urllib.request.Request(root+'/v1/info',headers={'Authorization':'Bearer '+os.environ['SMOKE_TOKEN']}),timeout=5) as r:
    assert r.headers['Cache-Control']=='private, no-store'
    assert r.headers['X-Content-Type-Options']=='nosniff'
call('/v1/info',expect=401,key=hashlib.sha256(os.environ['SMOKE_TOKEN'].encode()).hexdigest())
# CORE-02: exercise dedicated production-role table grants and mode enforcement.
def uid(): return str(uuid.uuid4())
p,d,v,s=uid(),uid(),uid(),uid()
for r in [dict(kind='provider',id=p,external_ref=p,label='fixture only',provider_kind='partner'),
          dict(kind='driver',id=d,external_ref=d,fleet_id=p),
          dict(kind='vehicle',id=v,external_ref=v,fleet_id=p,service_class='comfort',passenger_seats=4,wheelchair_accessible=False)]:
    call('/v1/fleet/registry',r,expect=201)
    call('/v1/fleet/registry/'+r['kind']+'/'+r['id']+'/status',dict(expected_revision=1,enabled=True))
path='/v1/fleet/sessions/'+s
call('/v1/fleet/sessions',dict(id=s,fleet_id=p,driver_id=d,vehicle_id=v),expect=201)
event=dict(schema_version=1,event_id=uid(),expected_revision=0,source='synthetic',source_id='test-only-adapter',observed_at_ms=int(time.time()*1000)-100,action=dict(kind='unknown'))
call(path+'/channel-events',event,expect=400)
event['source']='operator_attested'
assert call(path+'/channel-events',event,expect=201)['item']['source']=='operator_attested'
assert call(path+'/availability')['reason']=='external_unknown'
print('CORE-02 production-mode fixture: synthetic rejection, attested provenance and restricted-role DML passed')
# CORE-03: real production serving role exercises recovery metadata and audit.
trip=uid();tp='/v1/trips/'+trip
call('/v1/trips',dict(id=trip,external_ref=trip,pickup=dict(lon=46.67,lat=24.7),dropoff=dict(lon=46.68,lat=24.71),
    service_class='comfort',passenger_count=1,wheelchair_accessible=False),expect=201)
assert call(tp+'/recovery')['control']['assignment_attempts']==0
resolution=dict(command_id=uid(),expected_revision=1,resolution='fail_no_supply',expected_session_id=None,
    passenger_not_onboard=True,evidence_ref='disposable-case')
result=call(tp+'/recovery/resolve',resolution)
assert result['event']['trip']['state']=='cancelled'
assert call(tp+'/recovery/resolve',resolution)['replayed']
assert call(tp+'/receipts/'+resolution['command_id'])['result']['state']=='cancelled'
assert call(tp+'/recovery/events')['items'][0]['operator_command']==resolution
print('CORE-03 restricted production role: metadata, resolution/replay and receipt passed')

print('Disposable production-mode API rejects synthetic policy and accepts operator-attested source')
PY
kill -TERM "$pid"
wait "$pid"
pid=
if DATABASE_URL="$TEST_PRODUCTION_ADMIN_DATABASE_URL" SPECTOR_RUNTIME_MODE=sandbox "$binary" --migrate-only >"$work/mismatch.log" 2>&1; then
    echo "Unexpectedly accepted mismatched DB runtime marker" >&2
    exit 1
fi
echo 'Database runtime marker rejects sandbox use of production-marked database'
