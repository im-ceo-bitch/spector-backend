# Block 19 — Reliability & Performance Engine

## Scope

All runtime protections are native Rust and reuse existing Tokio, Axum,
tower-http, Tonic, SQLx and tracing. No new dependency, Redis, paid Cloudflare
container, Google Maps or application protocol is introduced. Changes are
compatible with the cumulative 13–18 plus Mobile Integration 02 overlay.
No new DB migration; existing passenger and operator contracts remain.

### Resource budgets

| Resource | Default | Intel MacBook Sandbox launcher |
|---|---:|---:|
| Shared business request admission (REST passenger/operator + Core gRPC) | 128 | 32 |
| Existing domain operation permits, separately allocated | 128 | 32 |
| Blocking route/matrix/ETA/geocoding work | 2 | 2 |
| Map response admission, separate from business | 8 | 8 |
| PostgreSQL pool | 16 | 8 |
| Background simulations | 1 | 1 |
| Simulation history | 16 | 16 |

Admission is fail-fast rather than a growing wait queue: 503 + Retry-After
(HTTP) or UNAVAILABLE (gRPC). Readiness/liveness bypass admission. Health
probes coalesce by a short one-second cache; when a stale-cache refresh
is already in progress, another probe fails closed instead of queueing.
All enabled dependency checks have a shared two-second budget. Standard
gRPC health is refreshed every two seconds; it is not a substitute for
request-level health.

The shared business pool is not per-tenant fairness or a total TCP connection
limit. Map requests use their own pool; they still share machine CPU, RAM
and network. Existing per-connection gRPC cap and body/message limits remain.
Request observations measure handler execution through response creation, not
client network download or pre-decoding transport time. gRPC admission works
at the RPC method boundary, after decoding. Run behind the existing private
Cloudflare edge and ingress protections; production requires separate
connection/rate controls, tenant quotas and capacity testing.

Heavy blocking operations already hold their CPU/domain permits until work
actually finishes, even if caller cancels. Request timeout does not terminate
all Rust CPU work or prove an operation did not commit. Never blindly retry
writes; use existing idempotency keys and reconcile the result. No automatic
mutation retries or circuit-breaker that might incorrectly replay a request.

### PostgreSQL and shutdown

Migration/maintenance pool remains separate. Runtime pool sets server-side
statement timeout (request budget), lock timeout (half budget, capped 2s),
idle-in-transaction timeout (2x request budget) on **each** connection.
Pool acquisition is capped at min(request deadline, 5s). Server-side
statement timeout applies per statement, not entire transaction. PostgreSQL
transaction atomicity and existing tenant isolation remain unchanged.

On SIGTERM/SIGINT: close admission, readiness becomes false, cancel sandbox
runs, signal transports, wait for simulation completion and active requests,
then close the pool. Deadline overruns are logged and returned as failure.
The configured shutdown timeout applies to the drain stage and independently
to pool close. Tokio blocking threads may outlive that stage; an operational
supervisor must enforce its own final process deadline. Never force-terminate
a production process as a substitute for reconciling uncertain writes.

### Private status

Native launcher enables **127.0.0.1:9090**. Explicit
`SPECTOR_OBSERVABILITY_HTTP_ADDR` is rejected unless distinct and loopback.
Never put this listener in the Cloudflare Tunnel public ingress, never expose
through a reverse proxy, and do not use it as a tenant API. These aggregate
metrics contain no credentials, tenant/vehicle/session IDs, precise locations,
paths or request payloads. Local users can read them; no auth on this
loopback-only listener.

```bash
curl -fsS http://127.0.0.1:9090/v1/reliability
curl -fsS http://127.0.0.1:9090/v1/reliability/storage
curl -fsS http://127.0.0.1:9090/health/ready
```

JSON has stable schema version 1: transport-specific admitted/rejected,
in-flight, non-overlapping outcome counts, latency sum and disjoint buckets
(upper bounds in ms; final bucket overflow). Unavailable counts are admitted
requests that returned 503/UNAVAILABLE; rejected counts are front-door load
shedding, not admitted or included in histogram. Cancellation includes future
drop/disconnect where observable. Domain timeouts mapped to 503 by existing
contracts are unavailable, not explicit 408/DEADLINE_EXCEEDED timeouts.
Counters are process-local and reset on restart; snapshot is not a persistent
audit trail. CPU/operation availability includes held background work where
the operation owns those permits. SQL pool counters report open and idle
connections. Metrics are JSON for local inspection, not a Prometheus server.

## Repeatable measurements

Native Intel 8 GiB: build with `CARGO_BUILD_JOBS=2`, use local dedicated
PostgreSQL, keep graph and PMTiles files on disk, close unnecessary apps,
and test Riyadh regional extracts first. These are conservative starting values,
not measured Mac hardware guarantees. Do not import a whole-country graph
without measuring memory beforehand.

```bash
CARGO_BUILD_JOBS=2 cargo build --release --locked -p spector-server -p spector-simulation
# terminal A (configured dedicated Sandbox credentials/database)
bash scripts/run-native-sandbox.sh

# terminal B: set SPECTOR_BENCH_TOKEN privately to a sandbox read-only key
python3 scripts/reliability-bench.py --profile operator-events --requests 1000 --concurrency 8
python3 scripts/reliability-bench.py --profile operator-events --requests 3000 --concurrency 32 --max-unavailable-fraction 0.05
# passenger route: use an actual paired sandbox credential and synthetic Riyadh graph
python3 scripts/reliability-bench.py --origin http://127.0.0.1:8081 --profile passenger-route --requests 500 --concurrency 2

# independent offline simulation, no DB required (two dispatch strategies)
python3 scripts/simulation-bench.py
```

HTTP harness uses bounded worker count and fixed read-only profiles, local
literal loopback only, no automatic retries, no real trip writes. It reports
all status codes, success-only and all-request p50/p95/p99/max, wall time,
successful/attempted throughput; threshold failure exits nonzero. Specify
`--max-p95-ms` for a measured hardware-specific gate. Tokens are env-only,
requests and returned records are not included in reports. Simulation harness
runs the existing seeded million-request fixture, checks complete results for
both strategies, records work/scenario hashes, real wall time and child peak
RSS (Linux/macOS). Logical requests per second includes both simulations and
is not HTTP throughput. Fixture uses synthetic routes/supply/tariffs and is
not evidence of real Saudi demand, pricing, traffic or commercial outcomes.

Cloudflare free resources continue serving existing edge/tiles where applicable;
native Rust and PostgreSQL handle heavy sandbox work locally. Production is
still subject to Block 20 (packaging, security, operator infrastructure,
observability integration, backup/restore, actual Saudi source validation,
capacity and availability targets). No benchmarks guarantee a million
simultaneous users.
