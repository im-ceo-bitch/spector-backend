# Spector Mobility Lab UI-01 · Design Foundation and Command Center

Prepared on 27 December 2026. Development started on backend f4654556bfc3c5ab62c9f7d39580713d075182cc.
The release base is 281a6ea05232b16d3269fa6ef27c45df68eb9f98. The Lab sources and Cargo.lock matched between those revisions. The release uses the latter checkout, including its newer Core code.

## What is ready to inspect

Open the private Lab and choose a saved experiment. The four cards compare its Spector results with the greedy nearest-ETA policy. Select a card for precise numbers and the difference. Select **View evidence** for the complete report and JSON download. Use **New experiment** to open the existing studio.

- System appearance on entry, manual light/dark switch, keyboard and visible focus, reduced-motion handling. English and Arabic with mirrored layout and compact mobile navigation. Changing locale or theme does not create another experiment.
- The existing editor, registry and evidence pages share the shell. A full editor redesign and animated trip replay remain separate work.
- Empty, loading, in-progress, cancellation, failed, invalid and unavailable states are distinct. A degraded connection flags previously loaded figures as stale. Lock ends the browser session and clears the visible results. It does not delete server records or stop workers.
- The browser displays one experiment at a time. It checks the identity, configuration, policy and report contract before rendering. A missing observation stays missing. The server performs all dispatch and simulation work.
- **Initial fleet** places counts at scenario zone centres on a local Riyadh reference image. Choose **List** for exact counts. Out-of-coverage, unreadable or overlapping labels revert to the list. These counts are scenario assumptions. They are independent of the route matrix and provide no evidence of GPS accuracy, traffic, curb access or a live routing graph. See [RIYADH-MAP.md](RIYADH-MAP.md) for bounds, attribution and reproduction.

## How to interpret the cards

| Engine output | Scope of the four cards |
| --- | --- |
| Fast comparison | Completed by horizon, pickup P95 for assigned requests, empty kilometres, no eligible supply |
| Hybrid twin | Completed, pickup P95 among riders who boarded, passenger cancellations, no supply. App and street channels are combined for counts |
| Paired benchmark | Means for the base arm across paired seeds. Completed, mean of per-seed P95 values, completion rate and no supply. The dialog displays the available pair count and 95% interval for the difference when defined |

Differences are Spector minus baseline. Rate differences use percentage points. Fractional rides can occur in averages. A confidence interval applies only to the modeled seeds under these assumptions. Inspect the full report for stress arms and attribution. A synthetic improvement in one number cannot establish a financial return for an operator.

## Deployment within the Lab

No shared integration request. This update changes only Lab files. The separate Rust Lab service embeds the page, script modules, fonts, licenses and map images at build time. Its static routes use an allowlist. There are no new Cargo or browser runtime packages, schema changes, shared API changes or Cloudflare settings. Applying the ZIP alone does not start or update a running process.

Use the trusted overlay preflight on the actual checkout first. On an existing private Lab with database schema 6, rebuild and restart the dedicated service after applying the overlay. Use the existing private database configuration, a nonprivileged Lab role, and the 64-hex-character Lab token supplied through the local secret environment. The listener is loopback only. The default URL is http://127.0.0.1:8092/. Do not expose it publicly.

~~~sh
export SPECTOR_LAB_MODE=sandbox
export SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)"
cargo build --locked -p spector-lab -j 1
cargo run --locked -p spector-lab -j 1
~~~

Use the integrated commit for the build identifier. For a new disposable Lab database apply the six SQL files under `labs/spector-lab/db/` in numeric order as the dedicated Lab owner before launch. Never apply these to the passenger database. An existing v6 installation needs no SQL.

## Reproduction and checks

Rust 1.100.1, Node 24.24.0, Chromium 143 and Playwright 1.62.1 on Linux. PostgreSQL 17.12 was temporary. All live browser runs used the actual Lab worker with assumed route matrices. One worker processes the queue. The suite does not measure production concurrency, on-device Safari performance or operator outcomes.

~~~sh
cargo fmt -p spector-lab -p spector-simulation -- --check
cargo clippy --locked -p spector-lab -p spector-simulation --all-targets -- -D warnings
cargo test --locked -p spector-lab -p spector-simulation --all-targets
cargo test --locked -p spector-simulation --example marketplace_price_ablation
~~~

The all-targets suite passed 43 tests including the two example tests. A separate opt-in lifecycle test passed once on an empty disposable database named `spector_lab_test`. Set `SPECTOR_LAB_TEST_DATABASE_URL` to a separate fresh disposable test database for that check.

~~~sh
cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle -- --ignored --test-threads=1
~~~

The UI suite passed all 25 tests including 14 retained reports with assumed and pinned routes. The live external-graph test was not run. No matching pinned graph artifact was available. Static map images cannot replace that artifact.

~~~bash
cd labs/spector-mobility-lab
export SPECTOR_LAB_TEST_BENCHMARKS=$(printf '%s\n' ../docs/mobility-lab/lab-05-evidence/{coarse,twin,contention,generated}.json | paste -sd, -)
export SPECTOR_LAB_TEST_COMMERCIAL=$(printf '%s\n' ../docs/mobility-lab/lab-06-evidence/{assumed,pinned}/{benchmark,benchmark-revalue,coarse,twin,all-rejected}.json | paste -sd, -)
export SPECTOR_LAB_TEST_REPORTS="$SPECTOR_LAB_TEST_COMMERCIAL,$SPECTOR_LAB_TEST_BENCHMARKS"
npm run check
node tests/browser-fixture.cjs
~~~

The last command uses a mock HTTP server to exercise lost responses, idempotent retry, cancellation, redaction on lock, Arabic and mobile interaction. Browser tests require an externally installed Playwright and compatible Chromium. Set PLAYWRIGHT_MODULE and CHROMIUM_PATH for nondefault locations.

The separate live test creates three synthetic runs and expects a fresh, empty, disposable `spector_lab_test` with schema 6. Start the private service with that database and the test token in its environment. Share SPECTOR_LAB_MODE, SPECTOR_LAB_DATABASE_URL and SPECTOR_LAB_TOKEN with the test shell. Set LAB_QA_ORIGIN to its numeric loopback HTTP origin. Set LAB_QA_DISPOSABLE=yes only after confirming the server points to this test database. Optional LAB_SCREENSHOT_DIR must already exist and be private. It receives screenshots and run JSON.

~~~sh
node tests/command-center-live.cjs
~~~

Verified navigation, keyboard selection, metric values, benchmark interval, map fallback, JSON equivalence, lock, and no horizontal page overflow across four views at 320, 390, 768, 1024 and 1440 CSS pixels in both locales. An automated axe-core scan found no violations on the sampled states. This is partial coverage. The separate read-only archive was also checked in Playwright WebKit 26.5 on Linux at 390 and 1440 pixels in both directions, including map/list switching and metric details. It embeds only the three synthetic runs, permits no background network requests and includes a static fallback for viewers without script execution. The actual application additionally supports authenticated creation of new experiments.

| Synthetic run, seed 42 | Fleet | Input | Spector output checked against Rust |
| --- | ---: | --- | ---: |
| Jeddah to Makkah, fast | 1,030 | 4,500 requests | 2,385 completed |
| Riyadh sensitivity, fast paired | 1,700 | 3 seeds × (1,200 base + 1,502 demand) = 8,106 visits | 1,122 mean completed in the base arm |
| Riyadh airport and city, hybrid | 1,700 | 19,000 requests in 8 simulated hours | 13,823 completed |

The hybrid case produced 13,823 completions and 260 seconds P95 in both policies. Cancellations changed from 929 to 925 and no-supply outcomes from 2,425 to 2,430. It checks honest display of a mixed outcome. It provides no basis for a sales uplift claim.

## Asset provenance

The unmodified Cupertino Icons font comes from cupertino_icons 1.0.9, MIT. The package archive SHA-256 is 41e005c33bd814be4d3096aff55b1908d419fde52ca656c8c47719ec745873cd. Inter Latin variable 6.0.1 and Noto Sans Arabic variable 6.0.0 come from Fontsource packages, both SIL OFL 1.1. The original license texts are packaged alongside the fonts and served at /assets/licenses.txt. The map data credit is visible on both themes and links to OpenStreetMap. Rendering the supplied static maps requires no external requests.
