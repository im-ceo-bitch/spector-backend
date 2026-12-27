> Latest cumulative LAB-04 uses schema v4 and the optional pinned Riyadh/RUH road network. See LAB-04.md for compatibility and migration.

> LAB-03 supersedes the migration and export envelope version below when installing the latest cumulative ZIP. See LAB-03.md.

# Spector Mobility Lab — LAB-02 Saudi Scenario & Data Intelligence
Date: 2026-12-26. Status: source implementation, runtime acceptance open (see LAB-02-VALIDATION.md). Continuation of LAB-01; does not change Spector Maps, Core policy code, the shared simulation engine, production DB or Cloudflare.

## Scope
- A Rust scenario compiler in crates/spector-lab/src/scenarios.rs. Inputs: region, profile, exact fleet size, logical request total, seed, traffic multiplier, name. It produces a bounded native Scenario consumed unchanged by spector_simulation::run.
- Versioned authored catalog (data/saudi-catalog-v1.json): 4 regional models, 18 total zones, 5 demand profiles, 18 allowed region/profile pairs. Profile Pilgrimage is intentionally limited to Jeddah–Makkah and Madinah. Each run has 24 one-hour phases and a complete directed OD weight matrix including within-zone flows. Region anchors are approximate *model* anchors, not verified station, terminal, access gate or navigation points.
- A reproducibility manifest constructed by Rust, not claimed by browser: version, catalog+fare-template SHA-256, exact GenerationInput, scenario SHA-256, dataset ID, data mode, route method, source/assumptions. On new POST /runs the server re-generates from the supplied reference and compares the scenario fingerprint. Any mismatch is rejected. Legacy/manual synthetic runs remain accepted with generation=null. No false attribution. Retries of already-retained requests compare original scenario fingerprint and generation reference, and return the original run.
- Additive LAB database migration v2 persists the server-authored manifest. Worker verifies data mode and scenario fingerprint (does not depend on the currently available catalog to execute a previously queued scenario). No rewrites of existing v1 results or Core migrations.
- Aggregate replay contract v1 (schema JSON + strict Rust validator). Hour-level OD counts only, whitelisted region zones, 10+ requests per included cell, unique hour/OD, bounded count and exact total including suppressed requests. Accepts synthetic fixture only, validation-only (executable=false). A real partner replay needs jointly authorized, minimized, reviewed data and a future private deployment/adapter; a digest is not authorization or a guarantee of anonymity. No ingestion/execution of partner data on the demo Mac. Do not send names, phone numbers, coordinates, identifiers, GPS or trip/person-level events.
- Studio web generator, English/Arabic controls, 24-hour demand chart, selectable hour OD heat table, true server-provenance rendering/export. Editing generated parameters requires regeneration; applying JSON clears generator reference; old presets still work. No browser-side reimplementation of simulation or generated scenario data.

## Model catalog and reproducibility
| Region | Zones | Supported profiles |
|---|---:|---|
| Riyadh / RUH | 5 | weekday, weekend, airport_peak, ramadan_night |
| Jeddah–Makkah / JED | 5 | all 5 |
| Madinah / MED | 4 | all 5 |
| Dammam–Khobar / DMM | 4 | weekday, weekend, airport_peak, ramadan_night |

The catalog contains original synthetic assumptions only. Included approximate geographic anchors are not field-surveyed. No external dataset imported, no observed mobility demand, no national address data, airport queue data, operator tariff or live traffic. Profile labels describe hypotheses, not actual weekend/event schedules, religious dates, prayer times, access restrictions or numbers of pilgrims.

Algorithm v1:
1. Read validated immutable embedded catalog and existing national synthetic tariff/cost fixture (examples/simulation/jeddah-makkah.json). Hash version, raw catalog and raw fixture as length-prefixed UTF-8 bytes (8-byte big-endian length per part). Bump generator version on algorithm changes; retain input+scenario snapshots in database.
2. Fixed arbitrary model day begins 00:00 Asia/Riyadh; all profiles use same anchor. This timestamp is not the date of a real event. Total requests 1–1,000,000; fleet 1–100,000 (engine logical bounds, not measured device throughput). JS-safe non-negative seed. Traffic scale 0.75–1.50; each hour has authored multiplier and deterministic integer scaling.
3. Allocate exact totals using largest remainder, stable ascending input index on ties. Hour weights receive bounded 90–110% seeded SHA-256 jitter. Fleet allocation uses zone weights; seed drives simulation RNG and generated hour/OD jitter. This is a synthetic day, not a statistically calibrated forecast.
4. One assumed route matrix: integer planar approximation (111 km/degree latitude, 100 km/degree longitude), integer square root, deterministic directed detour 125–140%, assumed speeds 38/65 km/h. Local pickup/ride assumptions are distinct; diagonal matrix is null as required by engine. Not a road graph, safe routing map or geocoded ingress. No real road restrictions modeled in LAB-02.
5. OD relative sampling weights combine zone home/jobs/visitor/airport attraction, hour/profile direction biases, crude distance penalty and deterministic 90–110% jitter. Weight bounds 1–1,000,000. The generator supplies the simulator with exact hourly totals plus relative OD weights. The engine samples OD and computes comparison on identical seeded workload. The UI shows percentages of *weights*, not realized trips.
6. Confirm engine constraints and exact counts, horizon 86,400s, serialized size ≤128 KiB. Report carries engine workload fingerprint, separate from generator/catalog fingerprint. No generated commercial KPIs in JS.

Profile weights and role coefficients are editable **source** model assumptions under version control. Changing model content/version changes the catalog digest and new submissions must regenerate. For a reproducible comparison keep the same generated input and scenario fingerprint, not just the same label or regional name. Exact scenario is always stored even if future catalog changes.

## API (all existing bearer-token and loopback restrictions remain)
| Method and path | Description |
|---|---|
| GET /v1/lab/config | Compatible v1 API; adds generator capability and catalog fingerprint, partner_replay_enabled=false |
| GET /v1/lab/scenarios/catalog | Generator version, catalog SHA-256, regional/profile labels and assumed data |
| POST /v1/lab/scenarios/generate | Validated GenerationInput -> scenario and server-generated manifest, no persistent run yet |
| POST /v1/lab/runs | Existing shape + optional generation reference only. Recompute and attest on new submission; conflict on changed provenance for same run ID. |
| GET /v1/lab/runs, /v1/lab/runs/{id} | Additive generation field (null/manual or typed manifest); previous runs retain existing data |
| POST /v1/lab/replay/validate | Validate synthetic aggregate envelope only; no persistence and no executable replay; 403 for partner_aggregated |

Example generate input:
```json
{"region":"madinah","profile":"ramadan_night","seed":42,"requests":10000,"fleet":500,"traffic_scale_bps":10000,"name":"Madinah night sensitivity"}
```
POST /runs: use returned exact scenario and `generation.reference`, not full manifest. Legacy clients can omit generation. Export envelope lab_schema_version=2 while Simulation Report schema stays 1.

## Apply and run
1. Keep the same single local PostgreSQL server and dedicated Lab role/database. Stop LAB-01 service before migration. Back up the dedicated Lab database. Do not apply these migrations to production.
2. Fresh DB: apply 001 then 002. Existing LAB-01 DB: apply 002 (idempotent for legitimate schema v2).
```sh
psql "$SPECTOR_LAB_DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/spector-lab/db/002-scenario-provenance.sql
```
3. Follow LAB-01.md local build/run instructions. LAB-02 requires schema v2; old binary intentionally rejects it. Rollback requires a reviewed database backup/downgrade; do not drop generation column to conceal evidence. No dependency or registry lock changes compared with LAB-01.
4. Run `npm --prefix spector-mobility-lab run check`, `cargo test --locked -p spector-lab`, ignored PG lifecycle test on disposable spector_lab_test, and after starting local server `python3 scripts/lab02-smoke.py`. Browser fixture uses mocked HTTP responses only, not a substitute for actual Rust/DB end-to-end run.
5. Do not expose the private token UI on the public internet. Cloudflare/MacBook strategy unchanged; later Public Demo can serve pinned reproducible exports. No claim free-tier deployment or user concurrency supported by this stage.

## Acceptance boundaries
Real map graph and route matrix in LAB-04, mixed street-hail/digital behavior and vehicle lifecycle in LAB-03, real calibration / authorized replay requires approved partner arrangement and new parity validation. LAB-02 provides scenario data infrastructure, not proof of algorithm benefits or national coverage. Retain negative results and show synthetic provenance. 

> LAB-05 successor: current source requires Core-05, uses Lab schema v5
> (migration 005), and gives cross-branch integration instructions in
> LAB-05.md. Prior validation receipts remain historical evidence.
