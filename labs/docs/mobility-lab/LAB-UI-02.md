# Spector Mobility Lab UI-02 · Scenario Studio

28 December 2026 · Private development build · Synthetic experiments only

## Purpose

An operator can define a fleet and a workload, see exactly what will be compared, keep the inputs, and open a finished experiment as the starting point for a controlled change. For a first airport demonstration, hold demand, costs, seed and dispatch constraints fixed. Move some of the same vehicles from one zone to the airport and repeat the comparison. Inspect pickup P95, completion, empty kilometres and modeled costs together. Include the losses in other zones when assessing a change. This example is a proposed experiment. A business recommendation would require calibrated inputs, operator data and a pilot.

## Provenance and integration

- Upstream main at verification time was `281a6ea05232b16d3269fa6ef27c45df68eb9f98`. It did not yet contain UI-01.
- UI-01 prerequisite SHA-256 is `c462d6d64ffa63b4f5a7f5dcd4c8e1e30e488712ddcecc493d8a6b5752f66cf2`. The exact local baseline after applying it was `41ab5da0453b1050daac178c1f02289987f789f2`. This is the UI-02 manifest source revision, local only.
- Apply UI-01 first if absent. Use the trusted Modular 2.0 preflight against the target before each application. UI-02 includes only changed Lab files and the required overlay manifest. A checkout with conflicting file hashes needs a rebase. The Lab service embeds all frontend modules at compile time.
- No integration request. Only the Lab static asset allowlist and tests changed in Rust. No shared API, schema, dependency, root configuration, domain, workflow or other owner changes. No remote upload or deployment. The project decision is to defer deployment until after UI-06.

## Operating the Studio

1. **Scenario** opens the three existing synthetic presets. The two additional Riyadh presets require an exact pinned network. The day model is available with a compatible Rust catalog. It supports four regions, four common profiles, and an extra pilgrimage profile for Jeddah–Makkah and Madinah. The diagram uses actual per-period counts or percentages of base travel time. Each bar is a distinct period. The duration is shown separately, so a four-hour period must not be treated as a one-hour rate. Select a column or use Left, Right, Home and End. For generated days, the origin and destination table gives the sampling weights for the selected hour.
2. **Distribution** edits zone counts, period counts and travel-time factors. Totals follow the rows. The preview follows valid edits, while review and export wait for Apply or Discard. The editor preserves sparse directed origin and destination weights and the route source. Changing a generated day manually detaches its reference. Adjusting aggregate totals later uses the existing stable integer allocator over the applied distribution.
3. **Run settings** exposes only options supported by the connected Lab. This includes the existing hybrid fleet, paired benchmark, illustrative SAR cost plan and pinned-network corridor perturbation. The editor does not implement dispatch, routing or pricing.
4. **Review & run** displays the experiment and the work per policy including stress variants and seed repetitions. Review alone never queues a job. Confirmation compares the reviewed snapshot to the current validated plan. A new submission gets one UUID. An ambiguous network result can be retried with that exact body while the session remains open.
5. **Save setup** downloads the input recipe in `spector.lab.studio.v1` format. **Open setup** validates the input and all optional plans. **Reuse setup** in an eligible completed report asks before replacing the draft and follows the same validation path. The server regenerates a referenced day and the browser compares the entire scenario before adopting it. A rejected import keeps the prior draft. No run is started by opening a recipe. Keep the report and engine revision alongside the setup for reproducibility.
6. The separate offline HTML supports preset and distribution editing, assumption changes, file round trips and review. It has no server connection. Generated days require the live generator, and simulations and run history require the private service.

Recipes contain a scenario and optional generation reference, twin, benchmark, spatial and commercial plans. The envelope excludes access credentials, previous run IDs and reports. Avoid private text in scenario names and treat exported settings as potentially sensitive. The file limit is 512 KiB including whitespace, the compact scenario limit is 128 KiB and the submit limit is 136 KiB. The editor rejects duplicate keys, unexpected fields and incompatible options. No external font, tile or script requests are required. The local map depicts zone centres for initial allocation. It falls back to a list outside the Riyadh image or when labels would overlap. See [map provenance](RIYADH-MAP.md).

## Verification

Rust 1.100.1, Node 24.24.0, PostgreSQL 17.12, Chromium 143 and WebKit 26.5 on Linux. The service ran on loopback in sandbox mode, schema 6, using temporary databases. The Rust service binary was checked for the exact final HTML, CSS and script bytes before live testing.

| Check | Result |
| --- | --- |
| Rust format, locked build and Clippy with warnings denied | Passed |
| Lab and simulation all-targets suite | 43 passed, including 2 marketplace ablation tests |
| Separate ablation command | Same 2 tests passed again |
| Disposable PostgreSQL lifecycle | 1 passed |
| Node suite with retained benchmark, commercial and route evidence enabled | 39 passed, 0 skipped |
| Mock Chromium fixture | Rejected invalid drafts and duplicate keys, recovered a failed preset load, retried a lost response with the same UUID, cancelled a queued run and cleared the locked session |
| Real service through Chromium and WebKit | Five completed synthetic jobs per browser. Checked settings, stored records, evidence and reuse. No real users involved |
| Chromium catalog | 18 allowed region/profile pairs regenerated and compared to the editor, all passed. No jobs submitted |
| Chromium Studio layout | 28 combinations of screen, locale, theme and editor state. No page or review overflow detected |
| Automated accessibility sampling | 16 connected and 16 offline axe-core 4.14.1 scans, WCAG 2.0/2.1 A and AA tags. No violations reported in sampled states. Manual assistive-technology review is still needed |

| Sandbox case | Logical workload per policy | Checked behaviour |
| --- | ---: | --- |
| Jeddah–Makkah | 4,500 | Fast comparison, out-of-coverage list, evidence download |
| Riyadh paired comparison | 8,106 | Base 1,200 and demand variant 1,502, repeated over three seeds. Per-period upward rounding preserved |
| Riyadh airport and city | 19,000 | Hybrid run, allocation and metric details |
| Generated Riyadh airport wave | 1,200 | 120 vehicles, seed 571, 107% scale, hybrid rejection 7%, busy time 18.75 SAR/h. A modified travel flow was rejected on reopen. Restoring the report matched all inputs |
| Edited airport day | 1,203 | 122 vehicles and first-period time factor 117.25%. Verified reference removal, unique run identity, changed scenario hash and stored report |

The final two jobs exercise input integrity. They alter more than one assumption, so their difference cannot identify a causal effect. No throughput, market performance or production claim is made. The one-million-request preset was validated as an input and in review only. The pinned graph was unavailable for a live run. Pinned inputs and adjustments were checked against retained evidence. No physical iPhone, MacBook performance or external operator trial was involved.

## Reproduction

Use the build and schema preparation in [UI-01](LAB-UI-01.md) with the UI-02 source. Run the following in the backend checkout. Use an empty, disposable database named `spector_lab_test` for the opt-in lifecycle test. Keep its credentials in the environment.

~~~bash
cargo fmt -p spector-lab -p spector-simulation -- --check
cargo build --locked -p spector-lab
cargo clippy --locked -p spector-lab -p spector-simulation --all-targets -- -D warnings
cargo test --locked -p spector-lab -p spector-simulation --all-targets
cargo test --locked -p spector-simulation --example marketplace_price_ablation
cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle -- --ignored --test-threads=1
cd labs/spector-mobility-lab
export SPECTOR_LAB_TEST_BENCHMARKS=$(printf '%s\n' ../docs/mobility-lab/lab-05-evidence/{coarse,twin,contention,generated}.json | paste -sd, -)
export SPECTOR_LAB_TEST_COMMERCIAL=$(printf '%s\n' ../docs/mobility-lab/lab-06-evidence/{assumed,pinned}/{benchmark,benchmark-revalue,coarse,twin,all-rejected}.json | paste -sd, -)
export SPECTOR_LAB_TEST_REPORTS="$SPECTOR_LAB_TEST_COMMERCIAL,$SPECTOR_LAB_TEST_BENCHMARKS"
npm run check
node tests/browser-fixture.cjs
~~~

For the following checks use a new disposable schema-6 Lab on loopback per browser, with an empty registry before the Command Center test. Supply `LAB_QA_DISPOSABLE=yes`, `LAB_QA_ORIGIN`, `SPECTOR_LAB_DATABASE_URL`, `SPECTOR_LAB_TOKEN`, `SPECTOR_LAB_MODE=sandbox`, Playwright and browser paths as in the UI-01 verification notes. Setting `AXE_PATH` to a local axe-core script enables the additional Chromium scans. `LAB_WEBKIT=1` with `WEBKIT_PATH` selects WebKit for the first two scripts. The catalog test runs in Chromium.

~~~bash
node tests/command-center-live.cjs
node tests/studio-live.cjs
node tests/studio-catalog-live.cjs
~~~
