# LAB-04 validation receipt — 2026-12-26

## Tested execution

- Linux x86_64, Rust 1.100.1, PostgreSQL 17.12 (temporary isolated instance). Cargo tests executed with actual cached dependencies, OFFLINE and locked. The source integration baseline was the original backend plus MAPS-03 source and LAB-01–04.
- 28 ordinary Rust tests passed (10 Lab, 10 Simulation unit, 8 Simulation integration); two opt-in acceptance tests separately executed and passed: actual graph + spatial deterministic policy test, and PostgreSQL admission/recovery/execution lifecycle.
- The native actual graph test finished in 128.41 s in the debug Linux environment. This includes loading the compressed graph, calculating two matrices and executing small simulations; it is not a MacBook or production benchmark.
- Real local HTTP service and PostgreSQL: four completed experiments (coarse, duplicate coarse, detailed twin, coarse without corridor stress), 360 synthetic requests and 100 synthetic vehicles each. Verified identical repeated canonical reports, coarse/twin OD stream parity, phase and direction effects, mismatch rejection, and preserved reports after graph-disabled restart with new spatial admission rejected. Exact idempotent retry remains accepted.
- Independent Maps A* CLI on the same pinned graph matches two matrix legs after rounding: RUH → city passenger (39,840 m / 1,818 s) and RUH local pickup (9,526 m / 1,435 s).
- All 50 directed anchor matrix entries (25 pickup, 25 passenger) were reachable. Reachability is separate from dispatch eligibility: only five of 25 pickup cells were eligible during the tested stress phase under the selected pickup rule.
- During phase index 6 (zero-based), global multiplier 115%, RUH → center corridor extra multiplier 150%, effective 172.5%: passenger leg changes from 2,091 s to 3,137 s, reverse stays 3,677 s. These are modeled durations, not measured traffic speeds.
- 12/12 Node tests passed with actual HTTP report artifacts enabled (11 default + one optional actual-contract test); static interface audit: 111 unique IDs, 70 static JS references, 107 translated EN/AR markup labels. Syntax checked; no browser rendering was performed.
- Small fixture policies tied on tested aggregate outcomes. No claim of Spector superiority is supported by this sample.

## Reproduction evidence

- `lab-04-evidence/native-qa-summary.json`: actual runtime, source identity, SHA-256 digests, independent route checks, API counts and invariant results.
- `lab-04-evidence/road-network.json`: exact directed matrices, anchors, snap/coverage evidence and graph/network identities.
- `lab-04-evidence/qa-pinned-input.json`: pinned scenario and stress plan used by the HTTP smoke test.
- `scripts/lab04-smoke.py`: full actual API smoke suite.
- Use graph release `2026-12-24-map01`, graph archive from the separate Maps branch; do not commit the graph file or secrets.

## Acceptance boundaries

Synthetic demand, fleet, and traffic assumptions remain explicit. Real network geometry is used only in the five-zone Riyadh/RUH spatial preset; other catalog presets are still synthetic. Corridor stress operates on fixed OD travel-time matrices, not a microscopic congestion simulator, real-time traffic feed, or dynamic edge rerouter. No live data or verified production scalability is claimed. No browser visual testing, user MacBook execution, partner database migration, Cloudflare deployment, or production validation was performed. Full combined Mobility Core/Maps/Lab integration and release acceptance remain a subsequent gate. No registry dependencies or paid services added.

## Static cross-branch check

MAPS-04 became available during packaging. The MAPS-03 → MAPS-04 archive diff has 26 added/changed files (cartography/delivery, server integration and accompanying docs/scripts); it does not change the Maps lockfile, the road-graph/routing code, or any Lab-owned path. The optional repeat of native tests against the MAPS-04 overlay exhausted temporary build storage at native linking, so MAPS-04 runtime compatibility is not certified here. The demonstrated baseline remains MAPS-03. Clippy on that baseline completed successfully with one non-blocking `manual_is_multiple_of` lint from LAB-03 twin code (existing modulo expression preserved).
