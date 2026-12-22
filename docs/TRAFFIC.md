# Block 09 — Spector Traffic Intelligence Engine 0.9.0

## Purpose and scope
A native Rust fleet-probe engine for the Saudi taxi profile. Green taxi
operators may obtain directional speed observations using their own
already-ingested GPS, without Google Maps or a paid traffic API. This is
not a claim that any Saudi operator currently supplies Spector data.
The repository contains only invented test coordinates. Road geometry
and baseline speeds come from the verified Block 03 OSM graph. Observe
OSM/ODbL attribution and derived-database obligations; fleet data has
a separate authorization and retention policy.

## Data flow
1. Authenticated Block 08 ingestion preserves original GPS and arrival
   disposition in PostgreSQL. An authorized operator selects a tenant UUID,
   checksummed graph file and current cut time.
2. The new tenant/device-time index supports a single consistent SELECT of
   the complete five-minute window [cut - 300 s, cut), received by cut.
   Include rejected samples, to prevent bridging over a known bad fix.
   At 100,001 rows the task fails instead of publishing a biased prefix.
3. Sort per vehicle by device time and UUID; ambiguous equal timestamps
   break pair continuity. A fix must be Published, have accuracy <=25 m,
   and have receipt-device lag in [-10, 120] seconds.
4. Use the existing R*-tree and GeoRust closest-point/WGS84 functions.
   Query 1.5x stated accuracy clamped to 8–37.5 m; reject a saturated
   candidate list or competing physical segment within one reported
   accuracy of the best candidate. Forward/reverse edges of one segment
   are not separate physical alternatives.
5. Require two consecutive valid fixes on the **same directed edge**,
   increasing directed fraction, 2–90 s elapsed, displacement and
   along-edge progress greater than both accuracy radii + 5 m, coherent
   projection and 1–180 km/h plausible speed. Ignore device-reported speed
   and heading. No guessed travel-time allocation across intersections,
   junctions, bridges, parallel roads or segment changes; no fake stop speed.
6. Median of pairs per vehicle per edge, then median across vehicle medians.
   Equal weight by vehicle instead of GPS reporting frequency. Publish only
   with >=3 distinct vehicles; include support count and number of valid
   pairs, not identities or coordinates. A trip waiting at a stand can
   still bias the sample; this is uncalibrated fleet speed, not a measurement
   of all traffic.
7. Publish a transactional replacement keyed by tenant + graph SHA-256.
   Equal or older cut never overrides newer cut. Empty windows replace old
   estimates. A reader sees one complete generation; no mixed snapshots.
   The last generation expires at cut + 120 s. No observation is shown
   outside that interval; measurements may be up to seven minutes old just
   before expiry. Ingestion/read API remains available during refresh.

## Local operation
Use a private, disposable DB for development and fixture tests. Apply
migrations with the regular backend or `--migrate-only`. Build the graph
using the commands in the README (replace the synthetic graph with a
properly licensed and validated Saudi regional release before a real pilot).

```sh
# Start service; DATABASE_URL and SPECTOR_API_KEYS_JSON are already configured.
export SPECTOR_TRAFFIC_GRAPH_PATH=data/graphs/saudi-v1.json
target/debug/spector-backend

# From a second authorized operator process, with only DATABASE_URL required:
target/debug/spector-backend --build-traffic "$TENANT_UUID" data/graphs/saudi-v1.json
```

The CLI is one-shot: no embedded daemon, external API, or implicit
migration. Schedule it with a trusted system scheduler every 30–60 s per
tenant and pin the same graph release used by the API. Monitor success,
runtime and coverage; avoid overlapping jobs and do not mark a failed
snapshot as current. If computation already took >=120 s, it refuses
publication; a late transaction remains safely expired on the read path.
If the new graph is corrupt, server startup fails closed. Updating the
map graph itself requires a restart/redeployment; new traffic snapshots
do not. Mount the graph read-only in a container if using Docker.
The default server stays backward-compatible and traffic routes return 503
until the graph is enabled. The binary retains all previous engines.

```sh
curl -fsS -H "Authorization: Bearer $SPECTOR_TOKEN" \
  http://127.0.0.1:8080/v1/traffic/manifest
curl -fsS -H "Authorization: Bearer $SPECTOR_TOKEN" \
  "http://127.0.0.1:8080/v1/traffic/edges?graph_sha256=$GRAPH_SHA&ids=0,1"
```

Graph SHA comes from the manifest; directed edge IDs are local to the
exact artifact and must never be cached across graph releases. Each graph
version and each tenant has independent snapshots. The manifest gives
input record count, eligible pair count, observed edge count and graph
edge count; coverage is observed_edges / graph_edges, not a success SLA.
Each queried edge returns baseline speed, effective cost speed, approximate
full-edge traversal seconds, speed source, condition and optional observation.
No observation means unknown rather than clear road.

| Observed median / baseline | Condition |
|---|---|
| < 0.35 | severe |
| 0.35 to <0.65 | slow |
| 0.65 to <0.85 | moderate |
| >=0.85 | near_baseline |
| unavailable | unknown |

These are engineering heuristics, not official congestion grades. The
effective cost speed is the minimum of the baseline and observed speed
(does not raise the static speed baseline). Full-edge duration is
length_m * 3.6 / effective_speed_kmh; no signal, turn, dwell, pickup
or predicted time is included. Block 10 now uses this graph-pinned traffic snapshot for dynamic route ETA. The original route CLI and matrix API still use static costs. See [ETA.md](ETA.md) for the snapshot-bound planning API.

## Safeguards and operational boundaries
- Tenant-scoped read-only API uses existing bearer keys. No client accepts
  a tenant override, raw traffic observations or publication requests.
  Operators and DB roles remain trusted; vehicle identity attestation,
  anti-Sybil, privacy assessment, RLS and ingress rate limits are later work.
- No public IDs/coordinates in traffic snapshot, but small-group aggregates
  and repeated windows are NOT formal anonymization. Keep traffic private;
  do not export or cross-share without legal/contractual authorization.
- Unknown/offline/no evidence, expiry or incompatible graph is never a
  fabricated jam or closure. Stationary taxis, short OSM segments,
  intersections, sparse coverage and GPS in tunnels often yield unknown.
- Policy intentionally avoids HMM/path matching for now; actual city
  probe recall and bias must be measured. Events, Hajj/Umrah restrictions,
  weather, Ramadan, Makkah/Medina closures and official road feeds are not
  automatically inferred. They require authorized feeds and validation.
- Current bounded worker is a regional pilot, not a national load claim.
  100,000 rows per five-minute window; a high-frequency fleet can exceed
  this. Test partitioned workers, streaming and load in Blocks 18–19.
- Retains just one aggregate snapshot per tenant and graph release.
  Retired-release rows need an operator retention policy (delete the
  snapshot row with exact tenant and graph key; FK cascades). Large
  production telemetry indexes require a planned deployment window;
  telemetry retention is unchanged.
- No Saudi production dataset, network telemetry or live accuracy
  benchmarks have been supplied. No Google dependency and no external
  traffic data requests are made. No competitor performance guarantee.
