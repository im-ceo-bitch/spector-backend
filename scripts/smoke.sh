#!/usr/bin/env bash
# Run only against a disposable database. Requires curl and Python 3.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18080
export SPECTOR_GRPC_ADDR=127.0.0.1:15051
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true
TOKEN=$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')
export SPECTOR_API_KEYS_JSON
SPECTOR_API_KEYS_JSON=$(python3 -c 'import json,uuid,sys;print(json.dumps([dict(tenant_id=str(uuid.uuid4()),token=sys.argv[1],scope="read_write")]))' "$TOKEN")
logfile=$(mktemp)
response=$(mktemp)
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
"$binary" >"$logfile" 2>&1 &
pid=$!
cleanup() {
  if kill -0 "$pid" 2>/dev/null; then
    kill -TERM "$pid" 2>/dev/null || true
    wait "$pid" || true
  fi
  rm -f "$logfile" "$response"
}
trap cleanup EXIT
ready=false
for _ in $(seq 1 50); do
  if curl -fsS --max-time 2 http://127.0.0.1:18080/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$logfile"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$logfile"; exit 1; fi
code=$(curl -sS --max-time 5 -o "$response" -w '%{http_code}' http://127.0.0.1:18080/v1/info)
test "$code" = 401
body='{"kind":"core.smoke","idempotency_key":"smoke","payload":{"probe":true}}'
for expected in 201 200; do
  code=$(curl -sS --max-time 5 -o "$response" -w '%{http_code}' -X POST \
    -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d "$body" http://127.0.0.1:18080/v1/events)
  test "$code" = "$expected"
  python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); assert r["event"]["sequence"]==1; assert r["created"]==(sys.argv[2]=="201")' "$response" "$expected"
done
# Block 08: real HTTP over loopback, durable sample replay and nearby query.
telemetry=$(python3 -c 'import json,time,uuid; print(json.dumps({"vehicle_id":str(uuid.uuid4()),"fixes":[{"sample_id":str(uuid.uuid4()),"recorded_at_ms":int(time.time()*1000),"coordinate":{"lon":46.67,"lat":24.7},"accuracy_m":5.0,"speed_mps":0.0,"heading_deg":None}]}))')
vehicle=$(python3 -c 'import json,sys;print(json.loads(sys.argv[1])["vehicle_id"])' "$telemetry")
sample=$(python3 -c 'import json,sys;print(json.loads(sys.argv[1])["fixes"][0]["sample_id"])' "$telemetry")
for expected in 201 200; do
  code=$(curl -sS --max-time 5 -o "$response" -w '%{http_code}' -X POST \
    -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' -d "$telemetry" http://127.0.0.1:18080/v1/telemetry/fixes)
  test "$code" = "$expected"
  python3 -c 'import json,sys; r=json.load(open(sys.argv[1])); assert r["latest"]["record"]["fix"]["sample_id"]==sys.argv[2]; assert r["receipts"][0]["created"]==(sys.argv[3]=="201")' "$response" "$sample" "$expected"
done
curl -fsS --max-time 5 -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:18080/v1/telemetry/vehicles/$vehicle/location" > "$response"
python3 -c 'import json,sys; assert json.load(open(sys.argv[1]))["location"]["record"]["fix"]["sample_id"]==sys.argv[2]' "$response" "$sample"
curl -fsS --max-time 5 -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:18080/v1/telemetry/nearby?lon=46.67&lat=24.7&radius_m=100" > "$response"
python3 -c 'import json,sys; assert any(x["location"]["record"]["vehicle_id"]==sys.argv[2] for x in json.load(open(sys.argv[1]))["locations"])' "$response" "$vehicle"
kill -TERM "$pid"
# GNU timeout is not needed; the backend has its own shutdown deadline.
wait "$pid"
echo "Smoke: executable boot, readiness, authentication, REST event + telemetry replay, latest/nearby and SIGTERM passed"
