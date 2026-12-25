#!/usr/bin/env bash
# Requires disposable PostgreSQL and the same debug binary as scripts/smoke.sh.
set -euo pipefail
: "${TEST_DATABASE_URL:?Set a disposable TEST_DATABASE_URL}"
export DATABASE_URL="$TEST_DATABASE_URL"
export SPECTOR_HTTP_ADDR=127.0.0.1:18219 SPECTOR_GRPC_ADDR=127.0.0.1:15219
export SPECTOR_OBSERVABILITY_HTTP_ADDR=127.0.0.1:19219
export SPECTOR_CONCURRENCY_LIMIT=32 SPECTOR_DB_MAX_CONNECTIONS=8 SPECTOR_CPU_WORKERS=2
export SPECTOR_RUNTIME_MODE=sandbox SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true
export SPECTOR_BENCH_TOKEN SPECTOR_API_KEYS_JSON
SPECTOR_BENCH_TOKEN=$(python3 -c 'import secrets; print(secrets.token_urlsafe(32))')
SPECTOR_API_KEYS_JSON=$(python3 -c 'import json,uuid,os;print(json.dumps([dict(tenant_id=str(uuid.uuid4()),token=os.environ["SPECTOR_BENCH_TOKEN"],scope="read_only")]))')
work=$(mktemp -d)
binary="${SPECTOR_SMOKE_BINARY:-target/debug/spector-backend}"
"$binary" >"$work/server.log" 2>&1 &
pid=$!
cleanup() {
  if kill -0 "$pid" 2>/dev/null; then kill -TERM "$pid" 2>/dev/null || true; wait "$pid" || true; fi
  rm -rf "$work"
}
trap cleanup EXIT
ready=false
for _ in $(seq 1 100); do
  if curl -fsS --max-time 2 http://127.0.0.1:18219/health/ready >/dev/null 2>&1; then ready=true; break; fi
  if ! kill -0 "$pid" 2>/dev/null; then cat "$work/server.log"; exit 1; fi
  sleep 0.2
done
if [ "$ready" != true ]; then cat "$work/server.log"; exit 1; fi
python3 scripts/reliability-bench.py --origin http://127.0.0.1:18219 --profile operator-events --requests 160 --concurrency 8 >"$work/bench.json"
cat "$work/bench.json"
test "$(curl -sS --max-time 5 -o /dev/null -w '%{http_code}' http://127.0.0.1:18219/v1/reliability)" = 404
curl -fsS http://127.0.0.1:19219/v1/reliability >"$work/metrics.json"
curl -fsS http://127.0.0.1:19219/v1/reliability/storage >"$work/storage.json"
python3 - "$work" <<'PY'
import json, pathlib, sys
p=pathlib.Path(sys.argv[1])
bench=json.loads((p/'bench.json').read_text())
assert bench['statuses']=={'200':160} and bench['thresholds_passed']
report=json.loads((p/'metrics.json').read_text())
counts=report['transports'][0]['counts']
assert counts['success']==160 and counts['in_flight']==0
assert sum(counts['latency_bins'])==counts['admitted']
assert counts['client_error']==1 and not report['draining']
assert report['cpu_workers']==2 and report['cpu_workers_available']==2
db=json.loads((p/'storage.json').read_text())
assert 0 <= db['idle'] <= db['connections'] <= 8
PY
kill -TERM "$pid"
wait "$pid"
echo "Reliability smoke: actual authenticated HTTP requests, counters, dedicated observability and SIGTERM passed"
