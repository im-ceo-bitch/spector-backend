#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18091 SPECTOR_GRPC_ADDR=127.0.0.1:15062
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
  if curl -fsS --max-time 2 http://127.0.0.1:18091/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18091'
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
            if path.startswith(('/v1/enterprise',)): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith(('/v1/enterprise',)): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
import secrets, hashlib
def uid(): return str(uuid.uuid4())
def credential(): return secrets.token_hex(32)
def digest(key): return hashlib.sha256(key.encode()).hexdigest()
admin='/v1/enterprise/connectors'
feed='/v1/enterprise/feed'
imports='/v1/enterprise/imports'
k,k2,k3=credential(),credential(),credential()
def provision(key, visibility='own_trips', topics=['trip','fare'], intake=True, start='earliest'):
    return {'config':{'id':uid(),'label':'اختبار الرياض','visibility':visibility,'topics':topics,'trip_intake':intake,'start_at':start},'secret_sha256':digest(key)}
a=provision(k); b=provision(k2); observer=provision(k3,'tenant',['fleet','trip'],False)
cid=a['config']['id']
call(admin,a,key=readonly,expect=403)
assert call(admin,a,expect=201)['item']['runtime_mode']=='sandbox'
assert call(admin,a)['replayed']
call(admin,b,expect=201)
call(admin,observer,expect=201)
assert len(call(admin)['items'])==3
call(admin+'/'+cid,key=other,expect=404)
assert 'secret_sha256' not in json.dumps(call(admin+'/'+cid))
call(feed+'/pull',{'limit':1},key=token,expect=401)
call('/v1/trips',key=k,expect=401)
call(admin,key=k,expect=401)
r={'external_id':'Riyadh-demo','pickup':{'lon':46.67,'lat':24.7},'dropoff':{'lon':46.68,'lat':24.71},'service_class':'comfort','passenger_count':2}
first=call(imports,r,key=k,expect=201)
assert call(imports,r,key=k)['replayed']
assert call(imports,r,key=k2,expect=201)['item']['trip_id']!=first['item']['trip_id']
call(imports,{**r,'passenger_count':3},key=k,expect=409)
call(imports,r,key=k3,expect=403)
call(imports+'/'+r['external_id'],key=k3,expect=403)
event=call(feed+'/pull',{'limit':1},key=k)
assert len(event['events'])==1 and event['events'][0]['entity_id']==first['item']['trip_id']
assert event['events'][0]['schema_version']==1 and 'pickup' not in event['events'][0]['payload']
assert call(feed+'/pull',{'limit':100},key=k)['delivery']==event['delivery']
d=event['delivery']
ack={'delivery_id':d['id'],'through_sequence':d['through_sequence']}
call(feed+'/ack',ack,key=k2,expect=404)
call(feed+'/ack',{**ack,'through_sequence':ack['through_sequence']+1},key=k,expect=409)
new=credential()
call(admin+'/'+cid+'/rotate',{'expected_revision':1,'secret_sha256':digest(new)})
call(feed+'/pull',{'limit':1},key=k,expect=401)
assert call(feed+'/pull',{'limit':1},key=new)['delivery']==d
assert not call(feed+'/ack',ack,key=new)['replayed']
assert call(feed+'/ack',ack,key=new)['replayed']
assert call(feed+'/pull',{'limit':100},key=new)['events']==[]
command={'command_id':uid(),'expected_revision':1}
assert call(imports+'/'+r['external_id']+'/cancel',command,key=new)['item']['state']=='cancelled'
assert call(imports+'/'+r['external_id']+'/cancel',command,key=new)['replayed']
assert call(imports+'/'+r['external_id'],key=new)['state']=='cancelled'
provider=uid()
call('/v1/fleet/registry',{'kind':'provider','id':provider,'external_ref':'private-ref','label':'Synthetic Riyadh','provider_kind':'partner'},expect=201)
all_events=call(feed+'/pull',{'limit':100},key=k3)['events']
assert len(all_events)==4,all_events
assert any(e['topic']=='fleet' and e['entity_id']==provider for e in all_events)
assert 'private-ref' not in json.dumps(all_events)
call(admin+'/'+cid+'/revoke',{'expected_revision':2})
call(feed+'/pull',{'limit':1},key=new,expect=401)
print('enterprise HTTP smoke passed: scoped auth, idempotent intake, delivery ack, rotation, revocation, trip/fleet projections')
PY
