# CORE-08.3 · Ride Rescue · order outcomes and contribution

## Release and scope

Use the single owner archive `spector-backend-update-core-08.3.zip` on a checkout passing the Modular 2.0 preflight. The verified GitHub main is `f4654556bfc3c5ab62c9f7d39580713d075182cc`. Its local snapshot commit is `b5c637c5633808e32f662508fac80cde4d9e60a4`, recorded by the packer. The separate development baseline after checking both earlier overlays is `f301209e737c6485ebd72c8b819b4e8e71b751cf`. Only the first of these three IDs is a GitHub revision.

That main has neither 08.1 nor 08.2. The archive includes their missing Core changes and this revision in one overlay. The instructions for the older incremental releases are historical. Do not combine this archive with earlier ZIPs, particularly the alternative ride-rescue-v1 update that changes the dispatch entry point. Rebuild on any conflicting baseline. Run preflight on a fresh checkout immediately before upload.

```sh
python3 platform/tools/modular_update.py preflight --root . /path/to/spector-backend-update-core-08.3.zip
```

The earlier modules identify a sustained stalled pickup and review possible replacements while protecting the current digital queue. This module answers a separate operator question. After a review, did the proposed vehicle take the order, did the rider actually travel, and what did the operator retain after incremental expense? The existing ETA quality report and break-even calculation cannot reconstruct those outcomes. The report uses the existing dispatch evaluator and Trip state machine.

This is a Rust library and a replay example. The cumulative package retains the documented 08.2 voluntary release guard. 08.3 adds read-only reconciliation. No server routes, storage, background job, automatic transfer, change to a quote, driver incentive, Maps, Lab or mobile changes. The general storage path and the recovery lock race in the separate Integration Request remain open.

## Trusted inputs and output

All names below are in `spector_dispatch::rescue::impact`. See `core/spector-dispatch/examples/ride_rescue.rs` for a complete caller.

1. Define one `Study` per operator, runtime mode, region, graph fingerprint and study ID. Time is UTC milliseconds. Freeze eligibility, independent expected order count, selection of intervention blocks, comparison threshold and a common follow-up duration before inspecting outcomes. Register on [open, close). Assign interacting queues together. If blocks share supply or spill over in time, validate isolation or change the design before interpreting a difference.
2. Supply a complete `Enrollment` roster with one initial role and anchored journal revision per trip. `Accepted` and `Waiting` describe the initial state. A later state change never moves an order into a different denominator. Include orders that never received a signal. A count check cannot detect a deliberately substituted roster of equal size. The adapter must attest the identities.
3. Call `Observation::capture` for each immutable 08.2 snapshot in both arms. It invokes the real evaluator. Every row must be registered in the same block. Keep the opaque value in a protected process for bounded replay. The current API has no durable snapshot store. A caller must supply region binding, complete contemporaneous inputs, authorization and clocks. Do not log the object, GPS, booking details or raw receipts.
4. Supply one current `Record` per available order with every `JournalEntry` from creation. Replay revalidates each transition, revision, command, session binding and result. Tied timestamps use the anchored revision. Final financial statements must match operator, runtime mode, study, trip and terminal revision. Reject future information, reused receipts and conflicting versions. Exact duplicate inputs are idempotent within the input limits. The adapter remains responsible for database freshness, policy compliance, actor authorization and completeness across orders.
5. Run `report` at a fixed information cutoff. The study follows each order from enrolment through its own inclusive deadline. A completion after that deadline stays outside the window. A statement can arrive later, through the information cutoff, for an in-window terminal outcome. Regenerate the report from the source set when missing information arrives. Never add successive reports together.

One study allows 50,000 distinct registrations, at most 100,000 input rows each for enrolments and records, 100,000 snapshots, 500,000 unique-snapshot order observations and up to 64 journal rows per record. These are validation limits. They do not measure memory use or concurrent throughput. Size small batches to the host. If a complete study exceeds the limits, arrange a reviewed aggregation design first. Do not combine percentiles or discard difficult cases.

## Reading the result

- A recommendation counts once per order. The separate revision count allows repeat reviews after reassignment. Estimated seconds use the first recommendation per order. Actual wait starts at the original request. Arrival and boarding timings use only observed events, report sample counts and sums, and use the nearest-rank P95. Missing arrivals stay out of these conditional timings. Read them alongside cancellation and missing-outcome rates.
- A match needs the immediate sequence of operator release, offer to the exact recommended vehicle, driver and session, then acceptance. The offer must fit the original snapshot lifetime of 10 seconds and follow the review. Acceptance must precede the 45-second offer timeout. Other runtime restrictions, including dispatch deadlines, must still be enforced upstream. A match may also occur under standard operations. Completion after a match and completion by that same uninterrupted assignment have separate counters.
- The sum of completed, cancelled, aborted, still open and missing journal counts equals enrolment. Rider cancellations are a subset. Reasons for declining recommendations may overlap across snapshots. The output omits individual IDs. The caller must suppress small cells before external distribution.
- `Shadow` allows only standard operations and returns counts without a comparison. `Controlled` reports descriptive differences across **all** enrolled orders, assisted minus standard. The observation window must be over, each arm must have the specified minimum (at least five) and at least two blocks, and all outcomes must be terminal and known. At least one standard observation and one assisted recommendation are required. Absent comparisons carry a reason. Even when present, a difference cannot by itself establish causality.
- Inspect the difference in logging coverage, the difference in the initial proportion accepted, and both initial-role comparisons. Each stratum also needs the minimum sample and block counts. A 30-order regression has a pooled completion difference of 33⅓ percentage points and zero difference in each stratum. A missing waiting comparison gives no clearance for ordinary passengers. These thresholds are software checks. Plan adequate samples, block-level uncertainty analysis, spillover controls and stopping rules with the operator.
- `Settlement` records signed operator contribution before incremental expense, additional costs including those on cancelled attempts, driver net and empty metres. Monetary units are integer halalas in SAR only. Reconcile refunds and already included costs once. Passenger quote and predicted minutes are unsuitable substitutes. A group exposes money only with a final statement for every order in that group. Missing money does not erase verified operational counts. A pair of groups requires complete statement sets on both sides for financial differences.
- Rate differences use basis points (100 bp = 1 percentage point). Monetary and distance differences are per enrolled order. Numerators and denominators are exact. Round only for display. This is contribution after the supplied costs, excluding any investment or fixed costs absent from those statements.

## Reproduce locally

Run at the workspace root with Rust 1.100.1 and the locked dependencies.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -j 1 -- -D warnings
cargo test --workspace --locked -j 1
cargo test --locked -p spector-trip -p spector-dispatch
work="$(mktemp -d)"
cargo run --locked -p spector-map-data -- --root "$work/maps" sync maps/examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root "$work/maps" --region saudi-synthetic --release v1 --dataset osm --output "$work/graph.json"
cargo run --locked -p spector-dispatch --example ride_rescue -- "$work/graph.json"
```

The example preserves four routing and queue checks. A controlled fixture then constructs ten independent synthetic orders on this graph. Both groups receive recommendations. The standard group finishes three of five, the assisted group finishes four of five after five acceptances. Those outcomes and costs are prescribed test inputs. They provide no evidence about a real operator or the impact on the ordinary waiting queue.

| Per order | Standard | Assisted with higher cost | Assisted with lower cost |
| --- | ---: | ---: | ---: |
| Contribution before extra cost, SAR | 3.00 | 4.00 | 4.00 |
| Extra cost, SAR | 0.00 | 1.20 | 0.25 |
| Contribution after extra cost, SAR | 3.00 | 2.80 | 3.75 |
| Difference from standard, SAR | 0.00 | −0.20 | +0.75 |

At an assumed SAR 5 contribution per completion, one additional completion across five enrolled orders covers SAR 1 per assisted order. The example charges for the cancelled order as well. Change the costs and completion pattern together when evaluating a real pilot.

## Local validation on 27 December 2026

Linux, Rust 1.100.1. Formatting and workspace Clippy with all targets, locked dependencies and warnings denied passed. The 08.1 + 08.2 baseline had 65 passing Trip and Dispatch tests. The final workspace run passed 473 tests including 26 new reconciliation cases, with 20 PostgreSQL tests reserved for separate execution. An earlier workspace build overlapped the addition of settlement metadata and failed to compile the example. The final single-job run and the example on a newly built synthetic graph both succeeded on the same code.

On isolated PostgreSQL 17.12 with `TEST_DATABASE_URL` set to a disposable database, `cargo test --workspace --locked -j 1 -- --ignored --test-threads=1` passed 19 of 20 initially, then 20 of 20 on a fresh database. The first run reproduced the intermittent failure in `recovery_deadlines_races_reassign_review_and_outbox` at `crates/spector-storage/tests/trip_postgres.rs` line 1008. The first recovery scan returned zero instead of one after a late assignment was rejected. This remains open. That suite tests existing storage behavior, with no production Ride Rescue integration. External Lab feature suites, production traffic and field validation are outside these results.
