# MAPS-06 validation — technical pilot, NOT operational acceptance
## Executed
24 targeted Rust tests passed (geocoding unit/integration and maps delivery unit/integration); Clippy on these packages passed; spector-server and API cargo check passed. Synthetic OSM PBF fixture validates importer topology, prohibited/conditional/gated/grade separated ways, direction, disconnected crossing, exact membership, route geometry, source pins, tampering and fallback. Mobile-smoke script syntax, YAML and its embedded Python validated; no running PostgreSQL here, so authenticated integration smoke not executed. iOS localization keys checked, native Xcode build and device tests not executed. Deployment not attempted.
## Actual source snapshot
OSM Riyadh/RUH bounds 46.45,24.45,47.05,25.05: 21,692 walk nodes, 43,292 directed arcs, 479 entrances plus four taxi stands, 44 associated sites (26 transport, 7 shopping, 6 hospital, 4 hotel, 1 airport terminal). 9,191 nodes tagged as restrictions or caution indicators (not 9,191 stop bans); 1,350 restricted road ways. This is regional source inventory; missing entrance association does not mean the actual facility has no entrance.
## Sequential source-derived evaluation
135 requests selected from actual source maps (5 RUH terminal centers, 44 linked sites, 4 stands, 35 unlinked entrances, 32 additional facility centers, 15 walk nodes). This selection is deliberately stratified, not representative traffic or independent surveys. Compared identical MAPS06 engine calls, optional layer off/on, not old MAPS05 binary. No real driver origins in this cohort; driver approach only synthetic validation.
| Quantity | off | on |
|---|---:|---:|
| Any candidates | 132 | 130 |
| Any mapped entrance/stand candidate | 61 | 57 |
| Any modeled pedestrian path | 0 | 30 |
| First candidate with modeled footpath | 0 | 14 |
| Any candidate with mapped entry and modeled path | 0 | 5 |
| Any requested-site-linked candidate | 0 | 16 |
| Fallback required | 135 | 131 |
| Candidate search truncated | 120 | 107 |
| Candidates | 1483 | 1340 |
| p50 engine latency | 4.570 ms | 7.914 ms |
| p95 engine latency | 8.326 ms | 32.153 ms |
| independently verified stopping, curb, walking | 0 | 0 |
57 modeled paths across returned candidates; mapped **subpath** length median 101.1m, p95 631.7m, excludes endpoint gaps. 100% candidates require local confirmation. Four cases did not have fallback_required, which denotes modeled evidence only, NOT authorization or safe/legal pickup. Running Linux debug process startup 169.949s, peak RSS 430188 KiB (~420 MiB); excludes PostgreSQL, server, tunnel and concurrent load. No throughput or Mac performance claims. Details metrics.json and raw data package.
## Release gates
Do not claim parity with commercial maps or ≥100 independently verified pickups. Current independently verified count is zero; wrong-side and real usable-pickup rates unknown. Field/operator validation at >100 diverse points, including all pilot RUH terminals, hotels, hospitals, malls, road sides and gates, authorized policy source with effective dates, wheelchair/level requirements, real arrival and walking traces, baseline/error rates and confidence calibration needed. Explicitly verify actual curb access and correct entrances. Extend site relations and pedestrian topology from authorized sources. Candidate truncation and sparse shared-node topology are major limitations. Run full mobile API smoke with PostgreSQL, Xcode/device integration tests, and end-to-end release mode latency/RSS under bounded MacBook workload before any external trial. Existing MAPS07 GPS/map matching remains independent next milestone.
