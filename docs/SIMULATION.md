# 18 — Spector Simulation & Sandbox Engine v1

A native Rust, reproducible, **synthetic** zone-based discrete-event engine
for a Saudi operator evaluation. Run two dispatch strategies on precisely
the same generated requests, virtual fleet, route metrics, traffic assumptions,
SAR tariff and decision clock. It does not use actual passengers, call a
live dispatch service or mutate any PostgreSQL domain table. It does not
simulate millions of simultaneously connected API clients. Block 19 will
measure actual backend throughput, latency, resource usage and saturation.

## Quick start (MacBook Intel or native Linux)

Use the existing Rust workspace and the same Cargo.lock. No Python runtime
or paid cloud service is needed by the engine. Examples and test harnesses
are merely fixtures. Build a local optimized binary:
```sh
cargo build --locked --release -p spector-simulation
target/release/spector-simulation --scenario examples/simulation/riyadh-airport.json --output riyadh-report.json
target/release/spector-simulation --scenario examples/simulation/jeddah-makkah.json --output corridor-report.json
target/release/spector-simulation --scenario examples/simulation/million-requests.json --output million-report.json
```
Output must be a new path (refuses to overwrite). Without --output, JSON is
written to stdout. CLI is entirely offline: no DATABASE_URL, auth secret,
Cloudflare Account ID, paid container, or HTTP server required. MacBook
performance depends on build settings, workload and cooling; benchmark on
the actual host before quoting timing.

## Scope

- Scenario boundaries: 1–16 zones, homogeneous service class, 1–100,000
  vehicles, 1–1,000,000 demand requests, ≤24 phases, ≤7 virtual days,
  10–120 second dispatch ticks, 1–32 trips per batch, ≤1,800 second
  pickup drive cap. One million requests means simulated demand events,
  each evaluated by both strategies, not concurrent real users.
- Phase durations are aligned to tick; exact request totals per phase are
  stratified into ticks and timestamps. Weighted directed OD flow selection
  uses the already-locked rand/ChaCha8 RNG. Scenario seed and ordered
  workload SHA-256 support reproduction. Seed ≤2^53−1 for JSON clients.
- All requests arrive synthetically. Unmatched requests are immediately
  classified at decision as no passenger route or no eligible supply;
  no later retry/queue/abandonment, driver acceptance, fraud or cancellations.
  That conservative limitation affects service rates.
- Vehicles start idle, reserve exactly one vehicle per assignment until
  pickup + passenger driving completes in virtual time, and become available
  in the destination zone. No trips, vehicle IDs or per-request storage
  are retained. Fleet conservation and busy-time bounds are checked.
- Both strategies decide at the same tick boundary and same batch chunk.
  Baseline is stable greedy minimum feasible ETA given then-idle inventory;
  Spector uses maximum-cardinality/minimum-total-ETA assignment using the
  same exact Hungarian solver primitive in spector-dispatch as the live
  batch matcher. Capacity is expanded to exclusive vehicle-equivalent columns
  only if greedy fails the independent optimality lower bound. Both have
  identical pickup/passage eligibility. No cherry-picked weaker comparator
  or guaranteed improvement; Spector can perform worse over a horizon
  because an immediate optimum is not a global forecast/route schedule.
- No automatic proactive repositioning; only the passenger destination
  changes supply distribution. Airport peaks, Jeddah–Makkah demand and
  regional traffic can be configured as phases/flows, not actual airport
  queue admissions or regulator-approved policy. The prior airport
  FIFO/dispatch/fare/telemetry engines remain unchanged and separately tested.
- Travel duration multiplier is phase-specific (5,000–30,000 bps) and
  applied at assignment; no mid-ride dynamic traffic, individual road
  closure, congestion feedback, exact GPS or passenger address. Null
  directed route is inaccessible, never zero-cost.
- Saudi WGS84 operating envelope, bilingual zone labels, UTC time input
  with Asia/Riyadh metadata, integer SAR halalas. Coordinates and
  airport/intercity values in examples are approximate **synthetic** assumptions,
  not actual licensed queue/gate or fare data. Synthetic tariffs are mandatory.

## Routes and data provenance

Request `routes:{"kind":"assumed","rows":[...]}` supplies an ordered square
directed travel matrix. Diagonal must be null (explicit per-zone
`local_pickup` and `local_ride` substitute intra-zone legs); cells are either
null or `{"meters":12000,"seconds":720}`. These are never trusted production
evidence. All coordinates must validate in Saudi operational envelope.

For `routes:{"kind":"pinned_graph"}`, CLI takes `--graph PATH` from the
operator (existing Spector graph artifact). API uses only the native server's
configured SPECTOR_TRAFFIC_GRAPH_PATH. Caller cannot submit a filesystem path.
Set synthetic tariff.graph_sha256 to the exact graph SHA. Engine invokes
existing bounded spector-route-matrix with its conservative route options
and tariff avoid_tolls setting. Off-diagonal metrics are directed static
centroid routes, rounded upward to whole meters/seconds. Unreachable/no
snap or zero-distance between distinct zones is treated as unavailable.
Output includes actual graph SHA and reachable/unreachable centroid
pairs. Local legs remain scenario assumptions even with a real graph; no
live traffic feed or verified address-level pickup result is implied.

## API (native sandbox origin)

`GET /v1/info` advertises `simulation_sandbox_rest_v1` **only** in Sandbox.
The browser/UI can poll these endpoints using a server-held operator
credential through the normal private origin; no connector token or app
user token. Use TLS and appropriate authentication at the edge.

| Method | Path | Scope |
|---|---|---|
| POST | /v1/sandbox/runs | operator read-write |
| GET | /v1/sandbox/runs | operator read |
| GET | /v1/sandbox/runs/{run_id} | operator read |
| POST | /v1/sandbox/runs/{run_id}/cancel | operator read-write |

POST wraps the complete example scenario:
```json
{"run_id":"c8c8a477-e636-4aca-9df5-ab95f70c7306","scenario":{ "...":"scenario from examples/simulation/*.json" }}
```
202 means accepted, not finished. GET returns status running/completed/
cancelled/failed, processed_requests (both strategies evaluated, out of
total_requests), report on completion, sanitized error code on failure.
Identical run ID + typed canonical scenario replays (200), changed scenario
same retained ID conflicts (409). Compare SHA for reproducibility. No results
or credentials returned for other tenants; 404 for another tenant's run.
List newest first, metadata only. Cancel is cooperative; remains running
until bounded worker exits, then cancelled without a partial report. A
configured graph matrix operation is bounded but not interrupted mid-search;
cancellation is checked immediately after it returns.
One computing job globally **per native process**, no hidden queue; concurrent
new submission returns 429 with Retry-After. 16 retained run records total
per process; on the next accepted run the oldest terminal record is evicted.
This is a deliberately small **process-local** registry (not durable;
restart loses run IDs/reports; multi-process instances are independent).
Export finished JSON before restart/eviction. CLI output is persistent;
nothing is stored in or imported into the real trips, fleet, event or
integration tables. Server shutdown requests cancellation before drain.

Sandbox API is forbidden in Production regardless of an authenticated
operator's permissions. Existing PostgreSQL runtime marker still enforces
separate databases. No client mode toggle. Production switching means
deployment of the existing operating engines with operator-approved data,
not promoting a synthetic simulation or report into Production.

## Report and commercial interpretation

Report contains version, synthetic marker, scenario/workload hashes,
time bounds, route evidence, fleet size, identical total requests, both
strategies, per-origin zone counts, phase counts and signed delta
(Spector minus baseline). In each report:
- assignments, completed by demand horizon and still in flight at that
  horizon (exact accounting), no route and no eligible supply counters;
- assignment rate in basis points of all requests, pickup SLA hit rate among
  assigned requests; mean rounded down and p50/p95 nearest-rank wait among
  assigned rides; wait = time from arrival to decision + pickup drive;
  percentiles/SLA are null when assigned=0;
- deadhead and passenger distances for all assignments, vehicle-seconds in
  service clipped to scenario horizon and corresponding fleet utilization;
- projected fare for every accepted assignment (including in-flight),
  completed money for those completed within horizon. Fare uses the same
  pricing calculate function from Block 14, with synthetic upfront tariff;
  gross=net+VAT, net=platform+supplier. No payments/VAT filing/actual
  commission settlement. Fare input uses phase duration estimate and does
  not charge pickup deadheading.
- Estimated supplier variable cost from combined pickup/passenger distance
  and driving time, rounded integer halalas per ride. Contribution =
  supplier net allocation minus these assumed costs. Excludes wages not
  modeled, idle labor, vehicle financing, fixed overheads, airport charges,
  refunds, insurance, taxes other than modeled VAT and regulatory costs.
  Not net profit, ROI guarantee, revenue forecast or real margin.

The workload hash is determined only by OD indices and virtual arrival
seconds (same stream for both strategies), not outcome. A report has no
wall-clock performance or host-specific info, so identical scenario, code
version and graph yields identical output. The optimized assignment can
improve immediate service cardinality/ETA but results must be evaluated
against operator-supplied assumptions and real historical demand/road data.
No real Saudi operator deal, approval or commercial uplift is claimed.
