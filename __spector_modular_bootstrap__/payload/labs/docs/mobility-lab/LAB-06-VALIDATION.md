# LAB-06 validation — 2026-12-26 (user-local date)

## Executed
- Cleanly combined original backend, exact CORE-06, MAPS-05 and Lab source.
  Rust 1.100.1 Linux x86-64; locked and offline. 40 normal Rust test cases
  passed (38 ordinary in final combined test suite, plus isolated max-36-pair
  report-budget test and controlled-contention test). Includes old simulation,
  conservation, workload/parity, cancellation and new ledger tests.
  Dedicated PostgreSQL opt-in test executed separately (passed); actual graph
  opt-in test was not rerun as a unit test, since native HTTP rebuilt the
  graph. Clippy Lab and Simulation all targets -D warnings passed on the
  executable source. cargo check --locked --offline -p spector-server passed.
- PostgreSQL 17 isolated databases, no production store. Migrations 001–006
  applied; lifecycle integration confirmed idempotent v6 migration, historical
  v1 row retention, exact duplicate, changed cost plan conflict, commercial
  execution and persistence, benchmark economics retained. Old benchmark
  changed-build refusal and cancellation tests also passed.
- Actual HTTP via private native Lab service and disposable PG, build
  lab06-qa-core06-maps05. Verified embedded current Lab HTML and JS served.
  Ten completed runs: pinned Riyadh/RUH coarse and twin, three-arm benchmark
  and its cost revaluation, Jeddah/Makkah all-rejected; separate no-graph
  suite ran the analogous assumed Riyadh coarse and twin, two three-arm
  benchmarks and all-rejected. 28,818 total logical visits, 36 seed pairs
  across four benchmark jobs (each pair evaluates both policies). The two
  suites keep complete receipts. Revalue only changed cost plan and
  experiment SHA; underlying full engine report hashes, workload digests and
  ledgers were unchanged. Wrong version/rate/unknown field rejected;
  idempotency conflict checked. Actual graph network hash matched LAB-04
  f7a68a6645c54d2c93b275c412b5bf5db75f182dd070699482f95e1b160980e4.
  No assumption substituted for any pinned cell. The compressed graph is
  the prior exact installed MAPS-03 artifact. Local debug graph startup took
  approximately three minutes under concurrent compilation in this
  environment; this is not a Mac or production benchmark.
- Node 17/17, no skips with exact LAB-04/05 history and ten LAB-06 receipts.
  Deliberately altered cost plan, tariff, revenue, completion count, ratio,
  case and missing snapshot rejected by browser contract. 155 unique HTML
  IDs, 118 static JS refs, all label targets, 141 bilingual markup keys.
  Embedded assets checked over HTTP. No actual browser rendering, mobile
  usability or accessibility evaluation; no installed native browser
  executable. Preview on target browsers remains an explicit next gate.
- Exact merge helper tested core-only, maps-only, mixed states, already merged
  and changed unknown input (refuses all writes). Three upstream files merged
  independently and shell syntax checked; actual combined server cargo check
  passed. No automatic deployment or modification to the user's GitHub repo.
- 36-pair retention test used a small assumed fixture at all rate maxima
  and three arms (not worst-case pinned evidence). Live report compact cap
  400 kB and PG JSONB limit hold; larger reports intentionally fail closed.
- No physical MacBook, Cloudflare public ingress, production operator data,
  actual tax/meter settlement, or million-request load benchmark performed.

## Observed outcomes

Native pinned synthetic 24-hour 40-vehicle detailed twin:
- 816 logical requests; 358 completed for each policy.
- gross fare 14,270.65 SAR; model combined contribution 758.43 SAR each.
- modeled cost sensitivity: low 80% = 3,088.59 SAR; base = 758.43 SAR;
  high 120% = −1,571.73 SAR. Only hypothetical costs changed.
- Coarse on same demand: 416 completed; combined contribution 1,267.91 SAR.
  Do not compare coarse against hybrid as an algorithm improvement: different
  lifecycle assumptions.

All nine base/demand/traffic seed pairs in each ordinary benchmark were tied
on combined contribution, as were revaluations. Assumed Jeddah/Makkah all
rejected (no completed trips) yielded 0 gross revenue yet −25,056.98 SAR
combined model contribution from busy/fleet capacity cost, for each policy.

Additional controlled-contention native unit test used the *previously
verified* pinned road matrix, fixed previous LAB-05 preset/seed 520–524, not
a separate new graph HTTP run. All 15 seed pairs retained. At default rates:
- Base: five negative deltas −9.02 to −2.39 SAR.
- Demand stress: five negative deltas −39.86 to −15.75 SAR.
- Traffic stress: four positive +0.74 to +2.00 SAR, one zero.
- Each seed completed 20 trips in both policies. Extra/longer modeled work
  can impose expense before completion; optimizing assignment alone does
  not guarantee higher horizon economic contribution. This is a diagnostic
  motivation for further scenario/optimizer work, not a representative
  assessment of Saudi taxi operations. No seed was discarded.

See `lab-06-evidence/native-qa-summary.json`, full HTTP receipts and
`controlled-contention.txt`. All data are synthetic and contain no token.
