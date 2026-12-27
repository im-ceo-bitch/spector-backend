# Block 18 validation

Native Linux, Rust 1.100.1, PostgreSQL 17.12 on isolated disposable databases.
All payloads, maps, routes and financial assumptions used were synthetic.
Do not run database tests on a live service.

| Verification | Result |
|---|---|
| Full workspace including actual PostgreSQL ignored tests | 135 passed, 0 failed |
| Simulation-specific domain/engine tests | 11 passed |
| Native HTTP smoke scripts: core, traffic/ETA, fleet, trip, dispatch, pricing, demand, mobility, enterprise, simulation | 10 passed |
| Simulation HTTP tests | auth/write scope/tenant isolation, retry and conflict, progress, capacity 429, cancellation, route-matrix graph pin, no actual trip writes: passed |
| Separate production-marked disposable database | sandbox capability hidden, GET/POST blocked; prior runtime marker safeguards passed |
| Three checked-in Saudi synthetic examples executed via native CLI | passed |
| One million demand events, same workload evaluated by both strategies | passed |
| Second million-request run compared byte-for-byte against checked-in report | identical |
| Rust formatting, Clippy workspace all targets with warnings denied | passed |
| cargo-deny offline (cached advisories), bans, licenses, sources | passed |
| External dependency identity (name/version/source/checksum) compared with Block 17 | all 485 unchanged |

## Million request run — functional scale check, not load benchmark

Executed `target/debug/spector-simulation --scenario examples/simulation/million-requests.json`
in the Linux execution environment (debug profile, assumed directed matrix,
no running HTTP process or national graph in this simulator process).

- 1,000,000 arrivals generated once and processed independently by both
  strategies over one virtual day; 42,500 virtual vehicles.
- Wall time 11.955 s in this one run; maximum resident memory reported by
  Linux resource accounting for the child process: 8,064 KiB (7.875 MiB).
  Compilation was not included; this is not a controlled release benchmark
  or MacBook measurement. Graph materialization, server, PostgreSQL and
  concurrent clients are excluded. Block 19 will perform controlled
  performance/load measurements.

| Metric | Greedy nearest ETA | Spector exact batch |
|---|---:|---:|
| Assigned | 832,593 | 832,605 |
| Completed by horizon | 823,194 | 823,221 |
| In flight at horizon | 9,399 | 9,384 |
| No eligible supply | 167,407 | 167,395 |
| p95 pickup wait (s) | 269 | 269 |
| Deadhead (m) | 918,193,000 | 917,111,500 |
| Projected gross fare delta (halalas) | reference | +3,086 |
| Projected supplier contribution delta (halalas) | reference | +113,179 |

Workload SHA256:
`76d3430573a96fa440060ced2ac37e9fd2d0aa8b6799cd32832c4c7856153588`.

The difference in this scenario is small. The corridor example has zero
difference, which is retained. These results do not validate any real
Saudi operator's process or establish a commercial advantage over Uber.
See the three complete JSON reports in examples/simulation/reports.
For accuracy, assignment percentage should be derived from exact counts:
bps fields are integer floors, so difference of displayed rates can
differ from the precise rate delta.

## Reproduce
```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked -- --include-ignored  # dedicated TEST_DATABASE_URL
cargo build --locked -p spector-server -p spector-map-data -p spector-road-graph -p spector-simulation
bash scripts/simulation-smoke.sh  # dedicated TEST_DATABASE_URL
target/debug/spector-simulation --scenario examples/simulation/million-requests.json > repeat.json
cmp repeat.json examples/simulation/reports/million-requests.report.json
```
For production mode use scripts/mobility-mode-smoke.sh with a new empty
disposable TEST_PRODUCTION_DATABASE_URL. Not actual production deployment.
