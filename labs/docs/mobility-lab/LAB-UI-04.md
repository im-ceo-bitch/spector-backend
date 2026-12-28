# Spector Mobility Lab UI-04 · Experiment Lab and market economics

28 December 2026 · Private development sandbox · Synthetic data

## Operator question

When both dispatch policies face the same demand, do changes in service outcomes translate into a consistent financial benefit? For the first demonstration, use the Riyadh airport comparison, switch between the three conditions and inspect both positive and negative seeds. Then examine the separate 425-car study. Review cancellations alongside unmatched requests and completed rides. A drop in cancellations alone can reflect fewer offers.

The reference is the existing arrival-ordered greedy nearest feasible pickup ETA policy. Spector uses the existing Core assignment contract that maximises cardinality and then minimises pickup ETA with the age tie-break. The operator's actual policy, operating records and contracts were unavailable. No competitor data or field results are represented.

## Scope and integration

The checked main revision was `281a6ea05232b16d3269fa6ef27c45df68eb9f98`. The earlier web stages were absent from that revision. The byte-verified local commit immediately after applying UI-03 was `bad77d0744cec1894792ae0baaa580f36911f287`. The UI-04 manifest uses this local baseline. The following prerequisite overlays apply in order, only when absent.

| Stage | ZIP SHA-256 |
| --- | --- |
| UI-01 | c462d6d64ffa63b4f5a7f5dcd4c8e1e30e488712ddcecc493d8a6b5752f66cf2 |
| UI-02 | 5ab50814dff1a5decb49c22739b8357fc48591cca2f6ea7530e4ff2412827c7a |
| UI-03 | baabf1fd72b90a55376d3edec4c2e56e794104465f63c8ecb45ea35d8822f30f |

Use the trusted Modular 2.0 preflight against the current target before applying each outstanding overlay. Resolve any conflicting hashes first. Rebuild the Lab binary after application. New assets are embedded at compile time. The root manifest describes only changed Lab paths. No integration request is needed. No shared API, database migration, dependency, Core, Maps, root configuration, workflow, domain or infrastructure changes. Deployment stays deferred until after UI-06.

## How to use it

- In Experiment Lab choose **Set up comparison**. The shortcut turns on paired testing and selects hybrid mode and modeled costs where supported. Review the draft in Scenario Studio, including the number of visits, before confirming. A new job requires explicit confirmation. Fast comparisons and runs without costs remain supported. Single-run vehicle playback stays in Digital Twin.
- Choose a completed benchmark, a condition and an outcome. Each bar shows Spector minus the reference for one seed. A taller positive bar can be undesirable for waiting, empty distance or cancellations. Bar direction encodes the sign. Colour encodes the preferred direction on those metrics with one. Offers and busy share are descriptive. Higher, equal and lower count numerical comparisons. Use the arrow keys or seed selector to inspect both values. Missing pickup values stay missing.
- The comparison across conditions uses one zero-centred scale. A point shows a paired mean difference. Its line is the two-sided 95% interval. Switching conditions preserves the seed and metric. Zero-width intervals reflect identical sampled differences. The intervals describe variability within the supplied model. They do not cover model bias, uncertainty in real fares or city data, or multiplicity across metrics.
- Commercial comparisons include a cost breakdown per seed. The 80%, 100% and 120% cases in the study change the four illustrative rates only. They reuse the same rides. No additional demand draws or tariff recalculation occur. Revenue excludes VAT. Combined contribution adds modeled fleet and platform contribution. It omits unmodeled costs and says nothing conclusive about driver take-home pay or net profit.
- Evidence exposes the full original detail, including scenario, plan, per-pair hashes and commercial ledgers. The separate local HTML is read-only and contains the four studies, English and Arabic, embedded licensed fonts and a static fallback. Loading that file does not start jobs or contact a server.

## Reproducible study

Four synthetic recipes were specified before comparing the new results. Each experiment starts at seed 42. The 112 comparisons include reused seeds across conditions. Do not pool them as independent observations. A request visit is counted once for the pair of policies. It can recur in other conditions. Counts imply no simultaneous-client or throughput guarantee.

| Study | Fleet | Hours | Seeds | Requests per seed, base / extra demand / slower travel | Paired request visits |
| --- | ---: | ---: | --- | --- | ---: |
| Riyadh airport pressure | 112 | 8 | 42–51 | 5,000 / 6,252 / 5,000 | 162,520 |
| Riyadh at 25% of the preset fleet | 425 | 8 | 42–51 | 19,000 / omitted / omitted | 190,000 |
| Jeddah–Makkah pilgrimage stress | 300 | 24 | 42–53 | 4,500 / 5,634 / 4,500 | 175,608 |
| Jeddah–Makkah corridor, fast control | 1,030 | 6 | 42–53 | 4,500 / 5,625 / 4,500 | 175,500 |

Total workload is 703,628 paired request visits across 10 conditions. The first study reduces the workload and fleet roughly proportionally to fit all three conditions under the existing 200,000-visit limit. Both fleet and demand differ from the 425-car study. Their difference cannot isolate a fleet-size effect. The pilgrimage profile is a generated catalog day. All four studies assume travel times. Demand increases by 25% with per-period upward rounding. Travel time increases by 15% separately. The corridor control uses no commercial plan.

The first three studies share the Lab defaults of 35% street hail, 5% driver rejection, 3% random passenger cancellation, 1% pickup failure, 8% initially offline, 15 s offer time, 600 s patience and 300 s recovery. Airport FIFO is enabled. Cost assumptions are 0.65 SAR/km, 18 SAR/busy hour, 4 SAR/fleet hour and 0.50 SAR/completion. These amounts are illustrative. Dispatch eligibility, pricing and case arithmetic remain in the existing engines.

### Selected outcomes

Figures are Spector minus greedy, per modeled horizon. Positive monetary values increase combined contribution. A negative cancellation count means fewer passenger cancellations. Monetary intervals use the base cost rates.

| Condition | Completed | Cancellations | No eligible vehicle | Contribution, SAR | 95% interval, SAR |
| --- | ---: | ---: | ---: | ---: | ---: |
| Airport, base | −3.5 | −42.3 | +48.2 | +2.26 | −38.35 to +42.88 |
| Airport, demand +25% | −2.5 | −95.9 | +104.3 | +34.14 | −3.27 to +71.54 |
| Airport, travel time +15% | +0.6 | −67.7 | +70.6 | +11.41 | −43.91 to +66.73 |
| 425 cars, base | +8.9 | −103.1 | +101.2 | +91.07 | +52.67 to +129.46 |
| Pilgrimage, all three conditions | 0 | 0 | 0 | 0 | 0 to 0 |
| Corridor, all three conditions | 0 | unavailable | 0 | unavailable | unavailable |

The 425-car comparison had nine positive and one negative paired contribution differences. At the original cost assumptions the mean was 73.881 SAR for the modeled fleet component plus 17.185 SAR for the platform. The combined means remained positive under lower and higher costs (+101.75 and +80.38 SAR). Completed rides had a 95% interval of −3.153 to +20.953 rides, and empty distance increased by 7.616 km on average. Pickup P95 was tied. The observed financial change is conditional on one synthetic design. The study does not establish an operator's return on investment. For the airport case all three financial intervals include zero. The two Jeddah–Makkah designs found no difference on the retained comparisons. Keep those results in any presentation.

## Evidence contract and verification

The Rust benchmark writer now retains passenger cancellations per hybrid policy and seed. Its optional per-condition `analysis` version 1 reuses the six-metric paired statistics implementation for hybrid cancellations, commercial empty metres and three combined contribution cases in halalas. The coarse control without costs retains the original layout. Stats are in thousandths of the native unit. Exact signed integer means precede display conversion. The worker rejects statistics outside the exact JSON integer range. Existing reports without the extension remain readable with their original six comparisons.

The browser validates the commercial ledger, arm and seed order, signed means, matched sample size, dispersion, Student t bounds, traffic-only workload identity and build lineage. Inconsistent records fail validation. Hashes aid repeatability and do not authenticate the source. P95 uses boarded passengers in hybrid mode and assignments in fast mode. If one side has no value the pair is excluded from that metric alone. A single valid pair has no interval. See [LAB-05](LAB-05.md) and [LAB-06](LAB-06.md) for model and accounting details.

The separate file `Spector-Lab-Experiments.json` has SHA-256 `40458aa3b392aaf4cca7af4a725f804ef911ae8c2fd154c657a10e4f9662f305`. Its runs object retains the four original worker details under airport, limited, pilgrimage and corridor. The counts object describes this suite. Timing, run IDs and execution labels are outside deterministic report comparison.

1. Follow the build and test environment in [UI-01](LAB-UI-01.md) and [UI-02](LAB-UI-02.md). Set `SPECTOR_LAB_BUILD_ID=ui-04-sandbox` before the local build. Use a private disposable loopback Lab and a clean schema-6 PostgreSQL database named `spector_lab_test`. Set the QA variables as documented in UI-02. The bind address must match LAB_QA_ORIGIN. Use a fresh output directory for each study.
2. From the frontend directory run the following on one disposable service. The first test checks setup without submission. The study script submits four jobs using the real API. The last two commands verify the results without modifying them.

~~~bash
export LAB_STUDY_DIR="$(mktemp -d)"
LAB_QA_EMPTY=yes node tests/experiment-live.cjs
node tests/experiment-study.cjs
node tests/experiment-live.cjs
LAB_WEBKIT=1 node tests/experiment-live.cjs
~~~

3. On a separate empty instance for each browser repeat the previous Command Center, Studio and Digital Twin tests in UI-03 order. Use the UI-02 archive variables for the Node suite. The external pinned-graph check requires a separately supplied graph.

### Development checks

- Rust 1.100.1 formatting, locked build, Clippy with warnings denied and 51 all-target tests passed. That count includes both marketplace example cases. The opt-in PostgreSQL 17.12 lifecycle test passed separately.
- All four reports matched on independent database resets with identical seeds. Ignoring only the new fields, they matched the UI-03 worker. The 425-car seed-42 commercial pair and service outcomes matched the prior single-run evidence. A separate decimal-arithmetic check reproduced all 95 signed means and both interval endpoints for this suite.
- All 59 Node tests passed with retained fixtures configured. The Chromium fixture passed.
- Chromium reproduced the airport report through the full Studio confirmation and Evidence export path. Both Chromium and WebKit verified the connected comparison, metric changes, seed selection, cost switching, polling, Arabic RTL, evidence navigation and session clearing. The offline player worked with network access disabled. A 3,610-state layout sweep and 32 sampled axe-core WCAG A/AA scans reported no issues in the checked states.
- The real pinned graph was unavailable. Archived pinned evidence was tested. No operator connection, physical iPhone, MacBook performance measurement, field trial, production benchmark, active pricing or incentive action was involved.
