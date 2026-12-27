# CORE-08.2 · Ride Rescue · protected replacement review

An operator can ask whether an alternative driver might materially shorten a stalled pickup while preserving ordinary dispatch for the same group of passengers. This Rust module computes a recommendation and can rehearse an offer in memory. There is no rescue worker, HTTP endpoint, supply reservation, payment, live transfer or measured operating gain in this release.

## Historical release chain for the separate 08.2 archive

When installing the unified 08.3 release, follow CORE-08.3.md instead. That archive includes both predecessors.

- GitHub main at inspection was `564b32c1d2845407cd1aa4b40b9b0696b75eba70`.
- Required predecessor is `spector-backend-update-core-08.1.zip`, SHA-256 `0c3c32cfa4db33e409995bffd910ceea042e4aa792e5f8ff10fd837bc077dbfc`.
- Packer base `bd8b29ce27b14b89c87cc2330299ae0a33008384` is the local commit for that exact overlay on the main archive. Do not look it up as a published commit.
- Only core files changed. No dependency changes. Run the standard preflight on each current checkout before applying each ZIP, one at a time. Wait for Apply and Deploy/CI before refreshing the checkout for the next update.

## What is already available

`eta_decisions` can already report a delay more than two minutes beyond a promised arrival. The twenty-minute review in the lifecycle scheduler is a separate mechanism. CORE-08.1 evaluates a sustained stall on a consistent approach. CORE-08.2 uses that result and the current dispatch policy to compare competing alternatives. It does not override an existing lifecycle review.

## Using the library

1. Prepare one immutable, trusted snapshot per tenant, mode, region, graph and traffic generation. Give it a new Stamp. The caller owns authorization, clock, identity binding, regional eligibility, street and airport exclusions, traffic provenance and completeness. A Stamp identifies a snapshot. The server must authenticate its source separately. Never deserialize operator-supplied time or status as trusted server evidence.
2. Use the exact ordinary digital queue cohort that would run now, preserving its configured limit (default 8, maximum 16). Include only eligible pending Requested rows. Add accepted delayed pickups up to 32 total rows. Use the full union of available supply for this cohort, at most 384 vehicles. Pass complete=false or skip the run if any relevant row or vehicle is missing. Block comparison if the normal queue can draw from unverified legacy supply. There is no guarantee for passengers outside the cohort, new arrivals or subsequent route changes.
3. Supply the ordered journal of every earlier driver offer, including the incumbent, with one item per attempt. Provide the accepted upfront SAR quote and attestation of unchanged transferable terms. Metered fares and payment reconciliation are outside this pilot. Pricing does not enter the assignment objective.
4. Call `spector_dispatch::rescue::RowInput::route` for each row with the same supply pool. It uses Fleet census, removes earlier drivers, then limits the list to at most twelve. It computes paired approach and passenger road legs using EtaEngine and the operator's snap guard. Use one immutable traffic slice. Equal metadata alone cannot establish equal underlying observations. Build every row again on material changes. No public entry accepts arbitrary arrays of road costs.
5. Call `evaluate(&snapshot, now_ms)`. The batch is valid for at most ten seconds. It may expire earlier. A missing or stale external channel, an airport or digital claim, repeated identity, unverified cohort or conflict invalidates the comparison. Skip incomplete groups rather than quietly removing competition. A refused snap or absent road path is a recorded infeasible edge.
6. Keep decisions carry a reason. Review is only a prompt to check with the driver. Supplied evidence of a clear road must come from a consistent and reliable approach. The existing ETA basis Mixed can include partial probe coverage, so it alone cannot establish that the entire approach is clear.
7. For an offline rehearsal, call `preview` with every recommended row and its own Attestation. Recompute the original recommendation, then evaluate at the new clock. Check the same protected waiting rows, winning pairs, passenger status, assignment revision, current session, evidence, quoted fare and unique command IDs. Rehearse Release and Assign on copies. Only the projected offer is returned. It remains unaccepted. The rehearsal cannot obtain locks, verify authority, detect a change outside the supplied snapshot, prevent replay across calls or reserve anything. Never implement a transfer as two independent API calls.

## Selection and boundaries

The baseline uses the existing cardinality-first minimum pickup solver, ordinary vehicle columns, and queue order by enqueue time and trip ID. The solver maximizes matches, minimizes total pickup seconds and then uses row age to break ties. The second pass freezes who was served and sets each served passenger's own ETA ceiling. A waiting rider may get a different car only within that ceiling. Unserved riders stay unserved in this comparison. Each accepted rider can keep the current driver without consuming free supply. Eligible alternatives compete for unique cars. The objective maximizes total estimated seconds saved across the delayed orders. This objective does not model acceptance rates, future demand, fairness across multiple batches or operator profit.

A candidate requires a compatible car, a valid channel, a GPS fix no older than 15 seconds and fresh observed traffic on at least part of its approach. The incumbent must have two minutes of reliable observations with gaps at most 30 seconds. Recent proximity within 100 metres plus reported accuracy or an ETA at most 60 seconds suppresses a switch. The lowest ETA over the last 30 seconds caps the benefit of an upward spike. A jump of at least one minute from that minimum defers review. Missing data, uncertain matching, congestion, movement or approaching pickup also suppress a switch.

The current ETA must be within 1,800 seconds. The original assignment budget must allow a further offer and more than 60 seconds must remain. Estimated gain deducts the elapsed incumbent time rounded up, the alternative road ETA and a 60-second handover allowance. The minimum gain is 120 seconds. These are pilot assumptions. A handover allowance is separate from the existing 45-second offer expiry.

**Existing behavior change.** Voluntary OperatorReassign now fails in TripControl::guard and RecoveryCommand::resolve if the assignment budget is exhausted or expired, the clock precedes the last update, or the assignment or attempt history is missing. Involuntary release is unaffected. The shared storage path for generic Release still omits this guard. The separate Integration Request contains a proposed change for that path. No production switch should depend on the rehearsal.

## Interpreting the examples

- In a synthetic two-passenger test, the first free car has a 90-second pickup for a waiting passenger. Giving it to the delayed passenger would cost the waiting passenger their only match. The module keeps the 90-second plan and suggests the other car. The estimate is 420 − 150 − 60 = 210 seconds saved. A one-second penalty to a protected passenger blocks a replacement in a separate test.
- `break_even_uplift_bp` rounds the extra unconditional cost divided by contribution margin per completed trip up to a whole basis point. At 25 halalas per intervention and 500 halalas margin, the minimum absolute improvement in the probability of completion is 5 percentage points. If the baseline is already above 95%, an improvement of that size is infeasible. Zero margin is rejected. None means even a 100-point improvement is insufficient. This sensitivity calculation assumes unchanged margin and all incremental costs included. No conversion of minutes to money is attempted.
- Compare against the actual queue and existing warnings on identical inputs. Measure eligibility, false alarms, and ordinary-plan agreement first. Only an operator pilot with a control group can estimate additional completions, cancellations, passenger waiting, empty kilometres, driver impact and incremental net margin.

## Reproduce

Use Rust 1.100.1 at the workspace root. The public example builds on the repository's synthetic road graph and three synthetic probe pairs. Only the backup and ordinary approach costs come from Maps. The stalled driver, fixed price and accessibility policy are constructed inputs.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -j 1 -- -D warnings
cargo test --workspace --locked -j 1
cargo test --locked -p spector-trip -p spector-dispatch
cargo test --locked -p spector-dispatch ordinary_rider_keeps -- --nocapture
work="$(mktemp -d)"
cargo run --locked -p spector-map-data -- --root "$work/maps" sync maps/examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root "$work/maps" --region saudi-synthetic --release v1 --dataset osm --output "$work/graph.json"
cargo run --locked -p spector-dispatch --example ride_rescue -- "$work/graph.json"
```

A separate parity test compares waiting assignments with the existing evaluate_batch function for all 512 reachability patterns of three waiting orders and three cars, alongside one delayed pickup.

The example checks four paths. With traffic, the replacement took 21 projected seconds in this run, with 339 seconds projected net advantage. Without traffic the car is kept. The same is true when the snap is rejected or the sole backup is needed by a waiting passenger.

The separate exhaustive oracle enumerates feasible alternatives in 1,541 small allocation cases and checks baseline quality, uniqueness, the per-rider guarantee and the maximum attainable saving. A separate bounded case uses 32 rows and 384 vehicle columns. This checks solver bounds only. Production capacity requires separate load tests.

## Validation record

Local Linux, Rust 1.100.1. Formatting and locked workspace Clippy with warnings denied passed. The initial parallel workspace build was killed by the environment. The final single-job workspace run passed 343 tests, with 20 PostgreSQL tests reserved for a separate run. The 65 Trip and Dispatch tests are part of the 343. External Lab graph and database feature suites were outside this run.

The disposable PostgreSQL 17.12 suite ran via `cargo test --workspace --locked -j 1 -- --ignored --test-threads=1`. It passed 19 of 20 initially, then all 20 on a fresh database. The recovery test at `crates/spector-storage/tests/trip_postgres.rs` line 1008 intermittently observed zero rows on the first recovery tick after a rejected late assignment. Repeating that case separately produced the same failure once in twelve runs on the 08.1 baseline and once in twelve on 08.2. This remains unresolved. The Integration Request describes a lock-release experiment and proposed central changes. No shared source was changed. The existing database suite does not exercise a live Ride Rescue transfer.
