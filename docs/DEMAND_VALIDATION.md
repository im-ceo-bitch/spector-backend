# Block 15 validation

Native Linux validation, Rust 1.100.1 and disposable PostgreSQL 17.12.
All fixture orders, coordinates and vehicle identities are synthetic.

| Verification | Result |
|---|---|
| All workspace tests, including real PostgreSQL ignored tests | 108 passed |
| Demand domain: Saudi slot alignment, zone validation, null vs zero, exact weights, supply censorship, reserve and transfer cap, coverage guards | 6 passed |
| Real DB: creation/replay/cancellation, mode/tenant/class isolation, weekly history, actual qualified live supply and advisory transfer | passed |
| Shared fleet census beyond public paging limit and overflow guard | passed |
| REST core, telemetry, traffic/ETA, fleet, trip, dispatch, pricing and demand smoke scripts | 7 passed (pricing rerun separately after an initial readiness timeout while compiler jobs were running) |
| Rust formatting and Clippy warnings denied | passed |
| cargo-deny cached advisory/ban/license/source checks | passed |
| External dependency names/versions/sources/checksums vs Block 13 | 485 unchanged |

The test scenario confirms read-only preview, no mutation/reservation and
exclusion of already allocated supply via real HTTP. No actual Saudi operator
data, MacBook deployment, Cloudflare deployment, regulator approval, measured
commercial lift, real peak load or model calibration was performed.
