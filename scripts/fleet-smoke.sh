#!/usr/bin/env bash
# Disposable PostgreSQL only. Synthetic Riyadh-area GPS, never real fleet locations.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18084 SPECTOR_GRPC_ADDR=127.0.0.1:15055
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true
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
  if curl -fsS --max-time 2 http://127.0.0.1:18084/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 - <<'PY'
import json, os, time, uuid, urllib.request, urllib.error
root='http://127.0.0.1:18084'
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
            if path.startswith('/v1/fleet'): assert r.headers['Cache-Control']=='private, no-store'
            return json.load(r)
    except urllib.error.HTTPError as e:
        assert e.code==expect,(e.code,expect,e.read())
        if path.startswith('/v1/fleet'): assert e.headers['Cache-Control']=='private, no-store'
        return json.load(e)
def uid(): return str(uuid.uuid4())
p,d,v,s=uid(),uid(),uid(),uid()
registry='/v1/fleet/registry'
provider={'kind':'provider','id':p,'external_ref':p,'label':'أسطول الرياض','provider_kind':'partner'}
assert 'hybrid_fleet_rest_v1' in call('/v1/info')['capabilities']
call(registry+'?kind=provider',key=None,expect=401)
call(registry,provider,key=readonly,expect=403)
for r in [provider,{'kind':'driver','id':d,'fleet_id':p,'external_ref':d},
          {'kind':'vehicle','id':v,'fleet_id':p,'external_ref':v,'service_class':'comfort','passenger_seats':4,'wheelchair_accessible':True}]:
    created=call(registry,r,expect=201)
    assert created['created'] and not created['item']['enabled']
    assert not call(registry,r)['created']
    path=registry+'/'+r['kind']+'/'+r['id']
    call(path,key=other,expect=404)
    assert call(path,key=readonly)['revision']==1
    assert call(path+'/status',{'expected_revision':1,'enabled':True})['revision']==2
assert len(call(registry+'?kind=vehicle&fleet_id='+p)['items'])==1
shift={'id':s,'fleet_id':p,'driver_id':d,'vehicle_id':v}
sessions='/v1/fleet/sessions'
assert call(sessions,shift,expect=201)['item']['state']=='available'
assert not call(sessions,shift)['created']
call(sessions,{**shift,'id':uid()},expect=409)
call(sessions+'/'+s,key=other,expect=404)
q='/v1/fleet/candidates?lon=46.67&lat=24.7&radius_m=1000'
assert not call(q)['candidates']
fix={'sample_id':uid(),'recorded_at_ms':int(time.time()*1000)-100,'coordinate':{'lon':46.67,'lat':24.7},'accuracy_m':3}
call('/v1/telemetry/fixes',{'vehicle_id':v,'fixes':[fix]},expect=201)
assert call(q+'&provider_kind=partner&service_class=comfort&min_seats=4&require_wheelchair_accessible=true',key=readonly)['candidates'][0]['vehicle_id']==v
assert not call(q+'&provider_kind=owned')['candidates']
assert not call(q,key=other)['candidates']
transition=sessions+'/'+s+'/transition'
assert call(transition,{'expected_revision':1,'action':'pause'})['state']=='paused'
assert not call(q)['candidates']
call(transition,{'expected_revision':1,'action':'resume'},expect=409)
assert call(transition,{'expected_revision':2,'action':'resume'})['state']=='available'
assert len(call(q)['candidates'])==1
# CORE-02 synthetic operator adapter through the actual private REST API.
assert 'hybrid_fleet_channels_rest_v1' in call('/v1/info')['capabilities']
channel=sessions+'/'+s+'/channel-events'
view=sessions+'/'+s+'/availability'
assert call(view,key=readonly)['reason']=='available'
call(view,key=None,expect=401)
call(view,key=other,expect=404)
base_time=int(time.time()*1000)-1000
def event(rev,kind,**fields):
    return dict(schema_version=1,event_id=uid(),expected_revision=rev,source='synthetic',
                source_id='riyadh-meter-fixture',observed_at_ms=base_time+rev,
                action=dict(kind=kind,**fields))
ev=event(0,'available')
call(channel,ev,key=readonly,expect=403)
call(channel,{**ev,'source':'operator_attested'},expect=400)
assert call(channel,ev,expect=201)['created']
assert not call(channel,ev)['created']
claim=uid()
assert call(channel,event(1,'claim',claim_id=claim,channel='street_hail'),expect=201)['item']['claim']['claim_id']==claim
assert call(view)['reason']=='external_claim' and not call(q)['candidates']
call(channel,event(2,'available'),expect=409)
assert call(channel,event(2,'unknown'),expect=201)['item']['claim']['claim_id']==claim
call(channel,event(3,'release',claim_id=uid()),expect=409)
call(channel,event(3,'release',claim_id=claim),expect=201)
assert call(view)['reason']=='external_unknown' and not call(q)['candidates']
call(channel,event(4,'available'),expect=201)
assert call(view)['eligible_for_digital'] and len(call(q)['candidates'])==1
print('CORE-02 HTTP: street occupation, replay, source, authorization, release/reconciliation and real candidate filtering passed')
call(registry+'/provider/'+p+'/status',{'expected_revision':2,'enabled':False})
assert call(sessions+'/'+s)['close_reason']=='provider_disabled'
assert not call(q)['candidates']
assert not call(sessions+'?open_only=true')['items']
call(q+'&unknown=1',expect=400)
print('Hybrid fleet HTTP smoke passed: auth, replay, active exclusivity, GPS, filtering, CAS, disable, tenant isolation')
PY
kill -TERM "$pid"
wait "$pid"
pid=
