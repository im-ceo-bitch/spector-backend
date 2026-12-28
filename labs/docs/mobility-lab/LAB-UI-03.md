# Spector Mobility Lab UI-03 · Digital Twin

28 December 2026 · Private sandbox · Synthetic experiments

## Purpose

An operator can review the same day under two dispatch policies, locate idle vehicles and unmet demand, then examine what happened around a specific time. The two policies are the existing greedy nearest-ETA baseline and Spector's maximum-cardinality, minimum-ETA assignment. The hybrid model reserves local stock for airport and street demand. It uses the existing Core assignment path for eligible app requests. Trip times in the five demonstration runs are scenario assumptions.

## Source and application

- Upstream main checked at `281a6ea05232b16d3269fa6ef27c45df68eb9f98`. The web stages were absent there.
- Prerequisites in order, if missing, are UI-01 (SHA-256 `c462d6d64ffa63b4f5a7f5dcd4c8e1e30e488712ddcecc493d8a6b5752f66cf2`) and UI-02 (`5ab50814dff1a5decb49c22739b8357fc48591cca2f6ea7530e4ff2412827c7a`).
- The overlay's source revision `9dfbbe5e71603b6a32f875e1d584f92aee16c076` identifies the local byte-verified UI-02 baseline. It is local to the build workspace. Use the Modular 2.0 preflight on the target. Resolve any conflicting paths before applying. Rebuild the Lab binary to embed the assets.
- UI-03 changes only Lab-owned code, tests and notes. The required root manifest describes the overlay. No integration request is needed. No root configuration, dependencies, shared API, SQL schema, Core, Maps, CI, DNS or remote deployment changes. Deployment remains deferred until after UI-06.

## Reading the screen

1. Choose a completed single hybrid run from Command Center, Evidence or Digital Twin. To create one, use the detailed hybrid mode in Scenario Studio with the multi-seed benchmark off. The setup shortcut changes the draft and never submits it. Fast comparisons and aggregate benchmarks have no vehicle replay.
2. Switch between Spector and Greedy nearest ETA at the same elapsed second. Select a period, drag the timeline, step between observations, play or pause. A jump to the largest absolute completion gap uses the first observed maximum. This descriptive extreme is sensitive to observation spacing. Use the final observation for horizon totals.
3. Inspect the five fleet states and the available cars in each zone. The timeline shows idle vehicles. Service counts combine app and street requests. The four displayed counters cover selected outcomes. Rejections, pickup failures, disconnected routes and work still active at the horizon are also in the report. Counts are measured at the labelled observation. Seeking never borrows a future value.
4. Select a zone or leg type to filter the movement sample. Totals stay fleet-wide. Select a visible moving car or replay a saved leg. The scheduled time span can extend past the horizon. Same-zone legs have no drawn path. An absent moving symbol says nothing about the number of vehicles on the road.
5. The local Riyadh background provides context. Outside its coverage, a projected zone diagram replaces it. Curves and animation interpolate between zone centres. Neither road-level tracks, lane positions, live GPS nor field-verified ETA are available. The offline file is a self-contained player for the five included runs. Editing, launching jobs and querying the service require the connected Lab.

## Recording and validation

- The Rust worker saves optional `report.{spector,baseline}.replay` version 1 on a single hybrid comparison. Canonical simulation serialization, transition hashes, benchmark output and random demand generation retain their existing semantics. There is no new public endpoint. A compact report over 400,000 bytes drops the optional pair together to allow for PostgreSQL JSON formatting under the existing 512 KiB bound.
- Each frame contains elapsed seconds, idle, offering, pickup, occupied, offline, cumulative requests, completions, no supply, passenger cancellations and idle counts by scenario zone. The cadence is every ceiling(total ticks / 240) ticks after dispatch, plus time zero and every period boundary including the horizon. Maximum 265 observations per policy. Phase audits reconcile vehicle identities against incremental counts.
- Each leg contains start, scheduled end, vehicle ID, request ID, kind (0 pickup or 1 occupied), origin and destination zone indices. Activity uses the half-open interval from start up to end. At most 512 legs per policy are retained. Each of 256 time windows reserves up to one leg per kind, prioritising movements across zones and then proximity to the window centre. A separate deterministic reservoir fills spare slots. The sample is biased by design. Never estimate fleet metrics or compare identical vehicles across policies from these symbols.
- The reader checks the report, grid, zone sums, phase snapshots, cumulative outcomes, leg timing, travel assumptions and observed request/vehicle relationships. An inconsistent or one-sided extension is rejected. If both sides lack playback, only recorded period snapshots appear. No intermediate states are inferred. Validation checks internal consistency, not source authenticity.

## Observations

All figures below come from the local Rust worker and PostgreSQL. Each row uses seed 42, the same request stream for both policies, one hybrid run, 241 observations and 512 sampled legs per policy. Each cell gives Spector first, followed by greedy. The figures refer to the end of the stated horizon.

| Synthetic day | Fleet | Requests per policy | Completed | No eligible vehicle | Passenger cancellations |
| --- | ---: | ---: | ---: | ---: | ---: |
| Riyadh airport and city, 8 h | 1,700 | 19,000 | 13,823 / 13,823 | 2,430 / 2,425 | 925 / 929 |
| Riyadh, same demand with 25% fleet, 8 h | 425 | 19,000 | 8,815 / 8,822 | 7,308 / 7,150 | 1,798 / 1,944 |
| Jeddah–Makkah, 6 h | 1,030 | 4,500 | 2,250 / 2,250 | 1,601 / 1,601 | 98 / 98 |
| Riyadh, 900 s pickup limit, 24 h | 42,500 | 1,000,000 | 753,642 / 753,640 | 155,511 / 155,482 | 31,875 / 31,903 |
| Riyadh, 960 s pickup limit, 24 h | 42,500 | 1,000,000 | 753,637 / 753,640 | 149,890 / 149,931 | 37,113 / 37,071 |

The million-request preset processed a simulated day in one job per comparison. Its two policies recorded 3,221,971 and 3,222,027 transitions respectively at 900 seconds. Running it again on a fresh database reproduced the entire report, including both replay samples. Run IDs, build labels and wall-clock metadata are outside the report. A same-seed repeat checks determinism. It provides no independent statistical replication or concurrent-client capacity measurement.

The 960-second sensitivity check changes only `scenario.max_pickup_seconds`. Both runs have workload SHA-256 `927ff883d75ea3196c142a06f4cce28298e55c6b69c8f25c1cb65415f3993356`. In the evening the assumed pickup from North to Central Riyadh is 660 × 1.45 = 957 seconds. The higher limit allows the offer. With patience fixed at 600 seconds, the existing model cancels an accepted offer of that duration before departure. An extra 15 seconds of offer time and dispatch delay also count toward patience. Evening destination weights favour the north and the model has no proactive repositioning in this experiment. At 24 hours, all 33,461 idle vehicles in the 900-second run are in the north under both policies. That is an outcome of these assumptions. It cannot be attributed to real Riyadh drivers.

For Spector, extending eligibility reduced no-supply counts by 5,621 while passenger cancellations rose by 5,238 and completions fell by five. These are aggregate changes. Individual requests may move between several outcomes. With 425 vehicles Spector also recorded 146 fewer cancellations than greedy alongside 158 more no-supply cases and seven fewer completions. A single favourable counter would be misleading. Before commercial use, compare multiple independent paired seeds, calibrate patience, repositioning and travel time against operator observations, and value completed rides and costs together. These tests establish no financial gain or superiority over a real operator.

## Reproduction and verification

Follow the build, disposable schema-6 database, archived fixture variables and browser environment in [UI-01](LAB-UI-01.md) and [UI-02](LAB-UI-02.md). For a labelled build set `SPECTOR_LAB_BUILD_ID=ui-03-sandbox` before compiling. Run the UI-02 Rust checks and `npm run check` on the updated sources. Start an empty disposable Lab on loopback for each browser. From the frontend directory run the following in order.

~~~bash
node tests/command-center-live.cjs
node tests/studio-live.cjs
node tests/twin-live.cjs
~~~

Use `LAB_WEBKIT=1` for the WebKit repetition. For scale testing run `node tests/twin-scale-live.cjs` on a disposable Chromium sandbox. It submits one real synthetic job per invocation. Set `LAB_SCREENSHOT_DIR` to an existing private directory to keep the resulting million.json. For the sensitivity check submit the same scenario, twin and commercial inputs with a fresh run ID and the single pickup-limit change to 960. In the small-fleet check use the existing Studio integer allocation over the airport preset, retaining its 19,000 requests and seed.

The separate evidence file `Spector-Lab-Twin-1000000.json` contains the complete run details under `pickup_limit_900s` and `pickup_limit_960s`. Its SHA-256 is `68cc6a407acd13317179ed8d01a11bfa16dc2eee2dd2a2405024ca091ef9b085`. The local HTML player labels these runs by pickup limit while preserving the original reports.

- Rust 1.100.1 formatting, locked build and Clippy with warnings denied passed. 48 all-target tests passed, including two marketplace example cases. The opt-in PostgreSQL lifecycle test passed separately on PostgreSQL 17.12.
- 51 Node tests passed with archived evidence configured. The 19,000-request report matched UI-02 after removing just the two optional replay fields. Browser fixtures exercised malformed reports, empty and running states, selection, failure recovery, export and lock.
- Chromium and WebKit on Linux completed the connected workflow, including five jobs per browser, comparison with stored values, policy switching, polling, keyboard interaction, Arabic layout and session clearing. The self-contained player was checked without network access. The 40 sampled axe-core WCAG 2.0 and 2.1 A/AA checks reported no violations. A sweep of 550 combinations of viewport, language, run and timestamp found no overlapping or hidden map labels. Browser emulation does not certify a physical iPhone, a specific MacBook or screen-reader usability.
- Archived pinned-network reports were checked. No live pinned graph, operator data or production infrastructure was used.
