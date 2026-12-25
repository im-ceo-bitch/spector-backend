#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_UPGRADE_DATABASE_URL:?Set a disposable TEST_UPGRADE_DATABASE_URL}"
export DATABASE_URL="$TEST_UPGRADE_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18092 SPECTOR_GRPC_ADDR=127.0.0.1:15063
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true SPECTOR_RUNTIME_MODE=sandbox
work=$(mktemp -d)
pid=
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
: "${SPECTOR_PREVIOUS_BINARY:?Set path to trusted Block 16 native binary}"
unset SPECTOR_TRAFFIC_GRAPH_PATH
export SMOKE_TENANT SMOKE_OTHER SMOKE_TOKEN SMOKE_OTHER_TOKEN SMOKE_READ_TOKEN
SMOKE_TENANT=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_OTHER=$(python3 -c 'import uuid;print(uuid.uuid4())')
SMOKE_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_OTHER_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
SMOKE_READ_TOKEN=$(python3 -c 'import secrets;print(secrets.token_urlsafe(32))')
export SPECTOR_API_KEYS_JSON
SPECTOR_API_KEYS_JSON=$(python3 -c 'import os,json;print(json.dumps([dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_TOKEN"],scope="read_write"),dict(tenant_id=os.environ["SMOKE_OTHER"],token=os.environ["SMOKE_OTHER_TOKEN"],scope="read_only"),dict(tenant_id=os.environ["SMOKE_TENANT"],token=os.environ["SMOKE_READ_TOKEN"],scope="read_only")]))')
# Requires a dedicated newly created empty database, not an existing test DB.
start() {
  "$1" >"$work/server.log" 2>&1 &
  pid=$!
  for _ in $(seq 1 100); do
    if curl -fsS --max-time 2 http://127.0.0.1:18092/health/ready >/dev/null 2>&1; then return 0; fi
    if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; return 1; fi
    sleep 0.2
  done
  cat "$work/server.log"; return 1
}
stop() { kill -TERM "$pid"; wait "$pid"; pid=; }
export WORK="$work"
cat >"$work/check.py" <<'PY'
import os, json, uuid, secrets, hashlib, urllib.request, sys
from pathlib import Path
work=Path(os.environ['WORK'])
admin=os.environ['SMOKE_TOKEN']
def call(path, body=None, key=admin):
    h={'Authorization':'Bearer '+key}
    if body is not None:
        h['Content-Type']='application/json'; body=json.dumps(body).encode()
    with urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:18092'+path,data=body,headers=h),timeout=10) as r:
        return json.load(r)
def uid(): return str(uuid.uuid4())
def trip():
    return {'id':uid(),'external_ref':uid(),'pickup':{'lon':46.67,'lat':24.7},'dropoff':{'lon':46.68,'lat':24.71},'service_class':'comfort','passenger_count':2}
if sys.argv[1]=='old':
    assert 'enterprise_integration_rest_v1' not in call('/v1/info')['capabilities']
    tr=trip(); p=uid()
    call('/v1/trips',tr)
    call('/v1/fleet/registry',{'kind':'provider','id':p,'external_ref':uid(),'label':'Riyadh demo','provider_kind':'partner'})
    (work/'old.json').write_text(json.dumps([tr['id'],p]))
elif sys.argv[1]=='new':
    assert 'enterprise_integration_rest_v1' in call('/v1/info')['capabilities']
    def connector(start):
        k=secrets.token_hex(32)
        call('/v1/enterprise/connectors',{'config':{'id':uid(),'label':'Upgrade trial','topics':['trip','fleet'],'visibility':'tenant','trip_intake':False,'start_at':start},'secret_sha256':hashlib.sha256(k.encode()).hexdigest()})
        return k
    k=connector('earliest')
    pull='/v1/enterprise/feed/pull'
    initial=call(pull,{'limit':100},k)
    assert len(initial['events'])==2 and all(e['snapshot'] for e in initial['events'])
    assert set(e['entity_id'] for e in initial['events'])==set(json.loads((work/'old.json').read_text()))
    d=initial['delivery']
    call('/v1/enterprise/feed/ack',{'delivery_id':d['id'],'through_sequence':d['through_sequence']},k)
    latest=connector('latest')
    assert call(pull,{'limit':100},latest)['events']==[]
    tr=trip(); call('/v1/trips',tr)
    for key in [k,latest]:
        e=call(pull,{'limit':100},key)['events']
        assert len(e)==1 and not e[0]['snapshot'] and e[0]['entity_id']==tr['id']
    pending=call(pull,{'limit':100},k)
    (work/'pending.json').write_text(json.dumps({'key':k,'delivery':pending['delivery'],'events':pending['events']}))
    print('Block 16 -> 17 upgrade smoke passed: existing state snapshot, latest cursor and new deltas')
else:
    saved=json.loads((work/'pending.json').read_text())
    replay=call('/v1/enterprise/feed/pull',{'limit':1},saved['key'])
    assert replay['replayed'] and replay['delivery']==saved['delivery'] and replay['events']==saved['events']
    call('/v1/enterprise/feed/ack',{'delivery_id':replay['delivery']['id'],'through_sequence':replay['delivery']['through_sequence']},saved['key'])
    assert call('/v1/enterprise/feed/pull',{'limit':100},saved['key'])['events']==[]
    print('Pending feed replay survived native process restart')
PY
start "$SPECTOR_PREVIOUS_BINARY"
python3 "$work/check.py" old
stop
start "$binary"
python3 "$work/check.py" new
stop
start "$binary"
python3 "$work/check.py" restart
stop
