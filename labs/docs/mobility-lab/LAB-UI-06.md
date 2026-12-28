# SPECTOR Labs UI-06 · Evidence Center and private release

28 December 2026 · Synthetic dispatch experiments · Local acceptance

## Decision for the operator

Should a limited-fleet trial proceed to validation with an operator? Test whether a higher combined contribution coexists with acceptable service. In the 425-car study, fewer passenger cancellations came with more requests that had no eligible vehicle. The results justify investigating dispatch eligibility. They do not establish savings, better service or a license valuation.

## Source and installation

- Backend main checked at `281a6ea05232b16d3269fa6ef27c45df68eb9f98`. The web overlays were separate from this revision.
- The exact local baseline after UI-01 through UI-05 is `38154d6b85be952714ee5c7d9219cc5b5253234e`. UI-05 ZIP SHA-256 is `109b1c7515950aec63c21c046ce80cc45c0d2a35286e68a0bdbce5933b2958e7`.
- Apply each outstanding prerequisite in order, following [Modular 2.0](../../../platform/docs/MODULAR-DEVELOPMENT-STANDARD-2.0.md). Preflight the UI-06 delta against the actual target. Resolve hash conflicts before application. Rebuild the Lab binary to embed eight new local assets and the updated shell.
- UI-06 changes only Lab files. The existing Lab server serves static JS, CSS and PNG resources. Private data endpoints, schema 6, dependencies, Core, Maps, simulation and price policies remain unchanged. No central Integration Request is needed for this local update.
- Read the [private installation, checks and rollback procedure](LAB-UI-06-OPERATIONS.md) before installing. No remote service was enabled. An eventual hostname, identity gateway or shared infrastructure change belongs to a separate deployment review.

## Present a study

1. Open Evidence Center or follow a completed experiment to its report. Select a condition, then a card or table row. The chart follows the selected measure. Arrow keys, Home and End navigate matched seeds. The readout retains the complete seed when axis space is limited. A single run shows two observed model levels and no sampling interval.
2. Read cancellations, requests without eligible vehicles, completions and empty distance together. A green or red number indicates the direction of an observed difference. Check the interval before drawing an inference. The cost case here uses the middle rates. Inspect the sensitivity cases in Experiment Lab.
3. Choose **Present** for a simplified view. Escape returns to the workbench. The technical report remains available for the connected source. **Print brief** always leads with the base case and retains all available stress conditions for the headline outcome even if a different condition was selected on screen.
4. **Evidence pack** saves 1–12 complete, versioned records, including every seed and condition for each selected run. The 12 MiB limit applies to the entire UTF-8 file. Select **Open pack** to inspect a saved file locally. **Print all** prints the opened pack in record order. Return to the registry, leave the view or lock the session to clear imported results from the view.
5. The separate HTML includes the same report logic, fonts, original images and five recorded studies for offline review. Use a modern browser with Web Crypto for interaction. A static summary is available with scripting disabled. The English and Arabic PDF exports each cover all five studies. The viewer cannot submit work. Use the private Rust service for fresh simulations.

The header uses the four original user-supplied SPECTOR PNGs unchanged. CSS frames the artwork without stretching it. The mark and word are selected independently for light and dark surfaces. The Labs label stays next to the wordmark in both writing directions. Printing uses the black artwork on white.

## How to interpret the evidence

The reference assigns the nearest feasible vehicle by estimated pickup time in arrival order. Spector uses the existing Core assignment contract. Both policies receive the same generated workload per seed. The unit of analysis is the paired difference per simulated period. Values are Spector minus reference. Monetary values are combined fleet and platform contribution after modeled costs, in SAR. Model cost inputs and demand assumptions are documented in [UI-04](LAB-UI-04.md). All five studies use assumed travel times.

| Study | Conditions × seeds | Logical requests | Base difference, SAR | 95% interval, SAR |
| --- | ---: | ---: | ---: | --- |
| Riyadh, 425 cars, 8 h | 1 × 10 | 190,000 | +91.07 | +52.67 to +129.46 |
| Riyadh airport, 112 cars, 8 h | 3 × 10 | 162,520 | +2.26 | −38.35 to +42.88 |
| Jeddah–Makkah pilgrimage, 300 cars, 24 h | 3 × 12 | 175,608 | 0.00 | 0.00 to 0.00 |
| Regional corridor, 1,030 cars, 6 h | 3 × 12 | 175,500 | No cost plan | Unavailable |
| Riyadh workload, 42,500 cars, 24 h | Single workload | 1,000,000 | −6.91 | Unavailable |

The four benchmarks cover 112 seed pairs across ten conditions and 703,628 logical requests. Conditions share seeds. Student t intervals use paired observations for each measure and condition separately. They are exploratory and unadjusted for multiple testing. Missing pairs remain absent. The fifth workload is a single comparison from [UI-05](LAB-UI-05.md). The total of 1,703,628 counts modeled requests including repeats. It measures neither distinct passengers nor concurrent connections.

- In the limited-fleet case, nine paired monetary differences were positive and one was negative. The modeled gain averaged about 0.10% of the reference contribution. Cancellations fell by 103.1 per eight hours while requests without eligible vehicles rose by 101.2. Completions changed by +8.9 with a 95% interval from −3.153 to +20.953. Empty distance changed by +7.616 km with an interval from −2.197 to +17.429. Pickup P95 for boarded riders remained 260 seconds.
- All three airport monetary intervals include zero. The pilgrimage and regional controls show ties on their displayed measures. The airport and limited-fleet studies have different demand and different fleet sizes. Their difference does not estimate the effect of adding vehicles.
- Next, establish the operator's actual reference policy, de-identified dispatch and GPS history, cancellation reasons, street-hail mix, curb constraints, timestamps and validated costs. Agree on a held-out period and thresholds for completed rides, unsuccessful requests, waiting time and contribution. Measure effects in shadow mode before a live pilot. The sandbox cannot establish ETA accuracy, driver earnings, incentive costs or price stability for an operator.

## Integrity and reproduction

The JSON format is `spector.lab.evidence.v1`. The viewer checks its declared scope, closed schemas, input fingerprints, report consistency, build lineage, unique keys and canonical payload SHA-256. Object keys are sorted, arrays keep their order and the payload excludes the outer checksum. The full file digest below therefore differs from the payload digest printed on each page. Neither digest authenticates authorship. Review raw routes, scenario names and results before sharing a pack. The file has no encryption.

| Local verification record | SHA-256 |
| --- | --- |
| Initial pack assembled from UI-04 and UI-05 results | `be6750903612d6f60328ab5b78dc0065334bc343a6484322cc3054e8640905bd` |
| Delivered Spector-Labs-Evidence.json after replay | `2644112fb4cf43ed715b94911b709e51ec73ad24743751e538c841540f0d233d` |
| Delivered payload shown in the viewer and briefs | `4f79ffa17e490cbdca542cefd8b7732df7e215738c8b600735ed2b960a1b4027` |
| Linux x86-64 release binary tested locally, ui-06-sandbox-release | `46c58cb36bed7febbad94fd280a154cb0e827e9a86b5ab15ce5195ec13ea56e3` |

To repeat, follow the operations procedure with an isolated **empty** schema-6 database named `spector_lab_test` on 127.0.0.1. Use only an expendable installation with the matching loopback service, dedicated credentials and disposable database URL. Supply SPECTOR_LAB_MODE, SPECTOR_LAB_BIND, SPECTOR_LAB_TOKEN, SPECTOR_LAB_BUILD_ID and SPECTOR_LAB_DATABASE_URL privately. Ensure the service is the process using that database. Run the following from the repository root with Node 24. Set LAB_EVIDENCE_FILE to the absolute path of the supplied JSON.

~~~sh
export LAB_QA_ORIGIN="http://$SPECTOR_LAB_BIND"
export LAB_QA_DISPOSABLE=yes
export LAB_STUDY_DIR="$(mktemp -d)"
export LAB_STUDY_DIR="$(cd "$LAB_STUDY_DIR" && pwd -P)"
checks=labs/spector-mobility-lab/tests
node "$checks/release-check.cjs"
node "$checks/evidence-replay.cjs"
~~~

The release check reads configuration and static assets. The replay command validates every input before submitting real serial sandbox jobs. It leaves records in the disposable database and writes `replayed-evidence.json` and `comparison.json` without overwriting prior evidence. New run IDs and execution times are expected. Use the per-run comparisons of scenario, plans and complete result objects. A difference fails the command. Inspect any partial work before restarting with a new empty instance.

For the supplied study set, run the following with Playwright and its Chromium and WebKit executables available. PLAYWRIGHT_MODULE, CHROMIUM_PATH and WEBKIT_PATH can point at an external test installation.

~~~sh
LAB_WEBKIT=0 node "$checks/evidence-live.cjs"
LAB_WEBKIT=1 node "$checks/evidence-live.cjs"
~~~

## Local acceptance

- Rust 1.100.1 passed formatting, locked Clippy with warnings denied and 55 tests across both Lab packages and all targets. The two marketplace example tests were also repeated. The isolated PostgreSQL 17.12 lifecycle test passed separately.
- Node 24.24.0 passed 93 tests with archived commercial and benchmark records enabled. The browser fixture passed. The release check matched all 31 served resources and verified authentication, response headers, build and sandbox configuration.
- Two clean-database replays matched all five inputs and complete reports. The second replay used the delivered JSON. Missing disposable opt-in, existing output and a nonempty registry were refused.
- Chromium and WebKit exercised connected and offline evidence flows in both languages, including a 320 px viewport. Checks covered original themed marks, monetary and service values, adverse conditions, presentation, pack round trips, invalid import, print preparation and session lock. Earlier workbench flows and performance interruption controls were retested. The standalone viewer made no external requests during the checks.
- The test host was a Linux sandbox. Target MacBook performance, private network access, restore on operator infrastructure, an operator baseline and field performance remain unverified.
