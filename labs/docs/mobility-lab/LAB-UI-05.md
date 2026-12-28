# Spector Mobility Lab UI-05 · Performance Center

28 December 2026 · Private development sandbox · Synthetic workload

## Decision this screen supports

Estimate the time and resources required to repeat a dispatch experiment on one machine. A transport operator can inspect what the simulation processes, where a job waited and whether the same input produces a repeatable result. A production rollout still needs a representative operator trace, a target machine, a service-level objective and a separate concurrency test. No operator revenue, savings or commercial value is inferred here.

## Version and ownership

- Backend main at verification was `281a6ea05232b16d3269fa6ef27c45df68eb9f98`.
- The baseline is main plus the four ordered Lab overlays UI-01 through UI-04. The UI-04 archive SHA-256 is `bda76242f6340c533cda89511f1231f1d568d84b286ae2e9857b0152f948c552`.
- Local exact baseline commit `9fac48e5f62feb49315be6e52b6ee40b174dccc7` is the source revision in this delta. It identifies the local assembly of the accepted code.
- Only Lab-owned paths change. Four static resources are embedded in the existing Lab server. All private data routes, public contracts, schema 6, dependencies, queue limits, simulation algorithms, Core, Maps and delivery configuration are unchanged. No central Integration Request is required. Deployment remains deferred through UI-06.

Use the Modular 2.0 packer preflight on the current checkout. If a prerequisite is missing, apply it in order before UI-05. Check each integration separately. Do not force an overwrite. Rebuild the private sandbox after integration.

## How to use the live view

1. Open Performance Center in the existing private Lab. The run picker and queue share the same registry as Studio. All runs may be inspected. The current run can also be opened from Studio.
2. When the queue is idle, choose Load test. Review the request count, vehicle count, seed, total across repeats and free registry slots before confirming. The four scales are 1,000, 10,000, 100,000 and 1,000,000 requests, with 43, 425, 4,250 and 42,500 vehicles respectively.
3. Select one, three or five serial repetitions of the existing million-request preset, resized through Studio's configuration logic. The recipe uses seed 42, default hybrid and cost plans, four synthetic zones, assumed routes and a virtual day. It leaves Studio drafts untouched. Use a versioned build for series.
4. Each new submission waits for a successful, matching, completed registry row. A missing acknowledgement can be retried with the same ID. The worker runs independently of the browser. Leaving this view, locking or stopping the series stops subsequent submissions. A POST already in transit may still be accepted. Use Cancel on the selected queued or running job to request its cancellation. Other sessions can also submit jobs. The server retains the final admission decision.
5. Select Progress, Memory or Repeats. Use the pointer or arrow keys to inspect individual samples. Browser observations are relative to the first successful running poll and only exist in this tab. Fast runs may complete between polls. Worker profiles are optional and take precedence. Unavailable measurements are shown explicitly. The line joins recorded points. In short runs only the start and finish may exist.
6. Switch workload bars between median run time and throughput. Select a group, then a specific repetition. The run summary shows that individual run. Matching groups use retained completed records for the same scenario digest, seed, fleet, total, plans and matching versioned submission and execution builds. Host identity is not in the registry. Use a fresh database for a controlled series and check the hardware and build configuration yourself. A build label alone does not attest to a binary.

## Opt-in resources and measurement boundaries

Follow [UI-01](LAB-UI-01.md) for schema, token and loopback setup. Use one build job on low-memory machines. The build ID is compiled into the binary. In an integrated checkout, give each binary configuration a distinct build ID. For example, starting at repository root with the existing private sandbox environment configured,

~~~sh
export SPECTOR_LAB_MODE=sandbox
export SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)-release"
cargo build --locked --release -p spector-lab -j 1
umask 077
export LAB_STUDY_DIR="$(mktemp -d "$HOME/spector-study.XXXXXXXX")"
export SPECTOR_LAB_PERF_DIR="$LAB_STUDY_DIR/profiles"
mkdir -m 700 "$SPECTOR_LAB_PERF_DIR"
cargo run --locked --release -p spector-lab -j 1
~~~

Use a canonical, absolute, owner-only directory on a local filesystem supporting hard links. A macOS path through a symlink must be resolved first. Keep it outside all web roots. Keep the folder private and empty for a fresh study. No token, URL or scenario text is stored in these profiles.

| Setting on the local service | Default | Meaning |
| --- | --- | --- |
| SPECTOR_LAB_TIME_LIMIT_S | 900 | Cooperative cancellation at 1–900 seconds per job |
| SPECTOR_LAB_RSS_LIMIT_MIB | unset | Optional process RSS guard, 1–1,048,576 MiB. A reading above the threshold or loss of measurement stops the job |
| SPECTOR_LAB_PERF_DIR | unset | Optional private JSON profiles after successful completion. Use mode 0700 |

A time or memory threshold requests cancellation at engine checkpoints. For hard resource isolation, use the host's process controls. The guard cannot catch every spike. RSS covers the whole Lab service including other work in the same process. PostgreSQL, browsers and other processes are excluded. RSS is sampled at endpoints and approximately every 250 ms while processing. Long traces retain at most 256 samples. The measured maximum also considers points dropped by thinning. Linux uses procfs and, where available, process CPU ticks converted via getconf. Zero CPU milliseconds can mean a run shorter than one clock tick. CPU time may exceed wall time. The macOS RSS path uses ps and remains untested on physical hardware. CPU time is unavailable on that path.

The archive never overwrites a profile and stops publishing at 128 existing JSON files. Archive full, permissions or filesystem failures can leave a completed run without a profile. Monitor the local service warnings. Registry deletion leaves local files intact. Move archived measurements to a new private location between studies. No profiles are served by the HTTP API.

In Worker profiles, import the matching native JSON files into the browser. The importer verifies fields, exact run ID, scenario digest, build, scale, sample ordering, progress, resource bounds and completion. A batch fails together if a file is invalid or its run has left the registry. Limits are 128 profiles, 64 KiB per native profile and 8 MiB per batch. An optional version 1 bundle has kind `lab_worker_profiles` and a profiles array. Import checks consistency only. Only trust measurements from a controlled local process. Export saves one profile. Lock clears imported data, charts and selections. The separate evidence file accompanies this release for inspection and contains two studies, full reference results and control outcomes. It is distinct from the native importer format.

## Repeated experiment

Two recorded series used isolated disposable PostgreSQL 17.12 databases on a shared Linux x86-64 sandbox with nine logical CPUs visible, one Lab worker and Rust 1.100.1 release optimization. Both used build label `ui-05-sandbox-release`, a 900 s ceiling, no RSS ceiling, and enabled measurement. Series 1 ran the instrumented worker before final static UI embedding. Series 2 used the final release executable. The release harness was also checked separately during development. Keep the two recorded series separate. Both begin with an excluded 10,000-request warm-up. The total is 36 measured runs and 7,110,000 logical requests. Each demand item counts once across both policies.

| Requests per run | Repeats per series | Series 1 median run ms | Series 2 median run ms | Series 2 range ms | Series 2 median wait ms | Series 2 highest sampled RSS MiB |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 5 | 8 | 8 | 6–19 | 327 | 10.46 |
| 10,000 | 5 | 44 | 18 | 15–44 | 328 | 11.81 |
| 100,000 | 5 | 123 | 119 | 104–177 | 207 | 13.80 |
| 1,000,000 | 3 | 1,720 | 2,057 | 1,978–2,066 | 198 | 24.18 |

The first series' million-request runs took 2,188, 1,720 and 1,656 ms. Series 2 took 2,057, 1,978 and 2,066 ms. The offline viewer defaults to the median run in series 2, where the 96 ms queue wait, 2,057 ms registry duration and 2,048,806 microseconds of worker time describe different intervals. The registry interval includes service work around the simulation. The measured rate is 1,000,000 divided by 2.057 seconds, about 486,145 logical requests per second. That is simulation throughput on a simple assumed matrix. Network throughput and concurrent client capacity remain unmeasured.

Queue wait is started minus created. Run time is finished minus started. Both use persisted millisecond timestamps. Invalid, inverted or same-millisecond execution intervals produce no rate. Only successful completed runs with usable timings enter the summary. Rate medians use unrounded individual rates. P95 uses the nearest rank across execution times. With three or five samples it is simply the observed maximum. Registry polling, service overhead, hardware scheduling and clock resolution matter, particularly for the 1,000- and 10,000-request runs. In series 1 the latter ranged from 16 to 243 ms. All measurements were retained. These series do not establish a stable tail distribution, causal speed change or service-level guarantee.

Each size produced identical complete simulation reports within and across the recorded series. The million-request result also equalled the saved UI-03 report. The scenario digest is `a8573614d8a8f15e8a86ebf67a3d86d2ef2de9afdf2bb08aa03fbce05e05cc03`. The workload digest is `927ff883d75ea3196c142a06f4cce28298e55c6b69c8f25c1cb65415f3993356`. The profile remains outside the deterministic report. Dispatch policy results, route realism and profit are separate questions.

## Checks and reproduction

Rust 1.100.1 passed format checks, locked Clippy with warnings denied and 55 tests across both Lab packages and all targets. The two marketplace example tests were rerun separately. The isolated PostgreSQL lifecycle test passed. Use the commands in UI-01. Node 24.24.0 passed 76 tests with the archived evidence inputs from UI-04 enabled, plus the browser fixture. The private real graph test was not run. There was no physical MacBook, iPhone, operator environment or external traffic test.

Follow [UI-02](LAB-UI-02.md) for the private browser test environment. Every invocation below needs its own newly launched disposable service with an empty schema-6 database named `spector_lab_test`, fresh profile and study directories, a loopback database host of `127.0.0.1`, LAB_QA_DISPOSABLE=yes and LAB_QA_ORIGIN matching SPECTOR_LAB_BIND. Pass the same local environment to the runner. Run from labs/spector-mobility-lab. Keep the server's local secrets out of logs and reports.

~~~sh
node tests/performance-study.cjs study
node tests/performance-study.cjs queue
node tests/performance-study.cjs capacity
node tests/performance-study.cjs rss
node tests/performance-study.cjs time
LAB_QA_INTERRUPTION=yes node tests/performance-live.cjs
LAB_WEBKIT=1 LAB_QA_INTERRUPTION=yes node tests/performance-live.cjs
~~~

Use release for the timed study, and a slower, versioned debug build for the four controls and interruption checks. For rss only, set SPECTOR_LAB_RSS_LIMIT_MIB=1 on both the server and test. For time only, set SPECTOR_LAB_TIME_LIMIT_S=1 on both. These deliberately low limits exercise failure paths. The time test needs a workload lasting longer than one second. The queue test launches three 100,000-request jobs together and checks non-overlapping worker execution. Capacity fills eight slots, verifies HTTP 429 and Retry-After 3 for a ninth submission, then cancels its own eight jobs. Both resource failures and all cancelled jobs produced no successful reports or profiles.

Chromium 143 and WebKit 26.5 exercised the real private service, three serial 10,000-request runs per browser, stop followed by explicit cancellation, local profile rejection and round trip, summary values, keyboard inspection, lock and five widths from 320 to 1440 px in English and Arabic. The earlier four browser suites were rerun as well. Offline playback has no service calls or submission controls. It keeps the original registry order inside each series and includes a static fallback.
