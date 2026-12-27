# Spector Mobility Lab — LAB-06 Commercial & Economic Intelligence

## Purpose and contract

Present modeled Saudi fleet economics to an operator or investor alongside
the actual Spector-vs-disclosed-greedy comparison. This is a sandbox decision
tool, not an accounting system, statutory fare determination, forecast,
production price quote, or proof of the operator's profitability. Operator
costs, actual meter data, fleet contracts, receipts, demand elasticity, live
traffic and current approved tariff schedules have not been supplied.

The previous architecture is unchanged: one Rust simulation worker, the
existing sandbox-only Lab API, dedicated unprivileged PostgreSQL database and
same-origin English/Arabic web interface in spector-mobility-lab. PostgreSQL
only stores Lab experiments; no production writes, new registry dependencies,
providers, Cloudflare services or recurring paid infrastructure. MacBook
continues to host compute/storage; a restricted Cloudflare ingress is a later
deployment gate. The existing pricing engine is the only source of fare
arithmetic. This module does not modify the original pricing engine or
re-price individual routes in the browser.

The optional request field `commercial` works with all four combinations
(coarse/hybrid, assumed/pinned) and paired multi-seed benchmarks. Example:
```json
{
  "version": 1,
  "distance_per_km_halalas": 65,
  "busy_per_hour_halalas": 1800,
  "fleet_per_hour_halalas": 400,
  "platform_per_completed_halalas": 50,
  "low_cost_bps": 8000,
  "high_cost_bps": 12000
}
```
These are illustrative cost assumptions, *not sourced Saudi taxi rates*.
All four rates are independent nonnegative integers ≤100,000 halalas; low
factor 5,000–10,000 bp, high 10,000–20,000 bp. Cost categories should not
overlap; e.g. do not include driver time in both per-km and busy time.
UI input in SAR and % supports exact two decimal places. 100 halalas = 1 SAR.
The original Scenario and attestation are unchanged by cost inputs.
The cost plan affects valuation only; matching, travel, fares, rejection,
cancellation, completion and demand are unaffected.

Each new policy report contains an additive horizon ledger. Old reports can
deserialize without this field. If a commercial plan exists, a single
report has `commercial.snapshot` plus `commercial.pair`; a benchmark
has one common `commercial` snapshot, plus `commercial` at every seed
pair. The snapshot contains the complete scenario tariff, cost plan, and
SHA-256 fingerprints of typed deterministic JSON serialization. Benchmark
experiment SHA incorporates the commercial plan and tariff fingerprints;
a pair's full underlying engine-report SHA excludes cost valuation. Same
request ID with changed cost plan => 409. A queued commercial job cannot
execute under a different build. No partial receipt on failure/cancellation.
Existing LAB-01–05 results remain historical and do not acquire commercial
values retroactively.

## Model and accounting

Horizon start/end are the exact scenario interval. Each scheduled pickup and
passenger leg records floor(metres × clipped seconds / leg seconds) at
departure. Each segment is weighted by the modeled travel duration, not by a
real vehicle trace. Scheduled travel beginning at horizon records zero
movement. In coarse mode the pickup starts at assignment. In twin mode
pickup starts only on driver acceptance, passenger travel starts only on
boarding, failed pickups count the full or clipped empty leg; rejected or
cancelled-before-departure requests have no movement. Offline recovery time is
counted in fleet time but any reposition/roaming/recovery mileage not
explicitly modeled is excluded. No positioning from imagined GPS or from
the destination centroid after a partial leg.

Completed journeys alone earn the already calculated synthetic AppUpfront
fare (including an illustrative same-tariff proxy for street hail, not real
meter or cash settlement). Incomplete or failed trips earn zero; no modeled
cancellation/penalty fees. Coarse ledger completed fare reconciles to the old
completed_money revenue fields; previous projected_money still represents
all assigned *full* trips even beyond the horizon. The two must not be
combined. Busy time in coarse = pickup + occupied; hybrid = offering +
pickup + occupied. Occupied time refers to passengers aboard; fleet seconds =
fleet count × entire horizon, including idle and offline vehicles.

Per-horizon integer halalas:
- gross = net + modeled VAT; net = indicative supplier + platform.
- distance = round-half-up((empty + occupied metres) × distance rate ×
  cost_bps / (1000 × 10000)).
- busy = round-half-up(busy seconds × busy rate × cost_bps / (3600 × 10000)).
- fleet = round-half-up(all fleet seconds × fleet rate × cost_bps /
  (3600 × 10000)).
- platform cost = round-half-up(completed × platform rate × cost_bps / 10000).
- supplier contribution = supplier share − distance − busy − fleet.
- platform contribution = platform share − platform cost.
- combined contribution = supplier contribution + platform contribution =
  net − all included costs. VAT is excluded from contribution.
- Empty share = floor(empty / total modeled distance × 10,000). Busy
  utilization and occupied share use fleet seconds as denominator.
- Gross per completed trip = floor(gross / completed); no completed trips
  means null, not zero. Other zero-denominator ratios are null.
- Low/base/high are deterministic *cost-only revaluations*, with the same
  realized model ledger and tariff snapshot. Cost scale applies uniformly to
  each included cost bucket before rounding. This is not a confidence
  interval, tariff elasticity, or a real-world forecast.
- All arithmetic in Rust uses integer bounds/checked operations, u128
  intermediate cost products and exact JSON-safe integer outputs. UI checks
  ledger conservation with BigInt and displays SAR; it does not calculate
  fares or run dispatch. Seed-range/min/max and mean deltas are descriptive
  display aggregates across separate modeled horizons; not total operator
  revenue or a claim of real uplift.

Costs excluded unless embodied in explicit rates: nonmodeled fleet travel,
real tolls, emissions, claims, refunds, fixed taxes, depreciation/financing
and all other absent costs. User-defined fleet rate may provision estimated
fixed capacity cost; no claim that it captures all actual expenses. Actual
Saudi approvals, VAT treatment and meter settlements need operator-provided
evidence and a separately reviewed configuration.

## Integration and installation

This is a **root-relative cumulative LAB-01–06 source overlay**, not a full
repository. Tested source combination: original backend archive + CORE-06
+ MAPS-05 + Lab. Preserve separate branch ownership. In the exact current
Core/Maps sources there are three overlapping upstream paths (mobile
intelligence, server main, and mobile smoke). The Lab ZIP never automatically
overwrites those paths: optional six reviewable patches + exact hash guard
in `scripts/lab06-merge-upstream.py` handle Core-side, Maps-side and mixed
states. Only use on the exact named releases, after review:
```sh
python3 scripts/lab06-merge-upstream.py
python3 scripts/lab06-merge-upstream.py --apply
```
A newer/custom source is refused without writes. Do not use the LAB-05
helper on these newer releases. If already merged, the helper is idempotent.
The included Cargo.lock is the exact tested MAPS-05 compatible lock plus the
Lab entry. A newer customized lock must be preserved and reconciled with
`scripts/lab-merge-lock.py` (known compatible only), then tested locked.

Stop the private Lab service. Apply backup/migration to the **dedicated Lab
database**, never the main backend database:
```sh
psql "$SPECTOR_LAB_DATABASE_URL" -v ON_ERROR_STOP=1 \
  -f crates/spector-lab/db/006-commercial.sql
```
That migration accepts v5 or v6; on a new install run all 001…006 in order.
Do not repeatedly apply older migrations to a v6 installation. Restart only
with a build tagged by the exact integrated Git SHA:
```sh
cargo check --locked -p spector-server
cargo test --locked -p spector-simulation -p spector-lab
SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)" cargo build --locked --release -p spector-lab
cd spector-mobility-lab && npm run check
```
For local acceptance use `scripts/lab06-smoke.py` with the private token and
pinned graph. The graph file is the existing MAPS-03 artifact, not bundled
again; the confirmed pinned region is Riyadh/RUH. Other Saudi scenarios are
synthetic assumptions unless the separate Maps branch supplies an explicitly
supported pinned network. The release does not add production routing or live
Cloudflare ingress. Actual MacBook/browser performance and million-request
stress evidence remain separate from this stage.

## Next
LAB-07 Scale, Reliability & Stress Laboratory: verify bounded native
resources, cancellation/backpressure, workload throughput and recovery on
the planned MacBook/Cloudflare architecture without interpreting logical
requests as concurrent live users.
