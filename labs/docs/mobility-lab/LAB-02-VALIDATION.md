# LAB-02 validation receipt
Date: 2026-12-26 (Asia/Tashkent). Base: spector-backend-main 2.zip plus delivered LAB-01 overlay. No changes to actual repository, Cloudflare or MacBook.

| Gate | Actual result |
|---|---|
| Node syntax for app, contracts and mock browser harness | PASS |
| Node tests | PASS 7/7 named tests: LAB-01 retained (4), LAB-02 (3) checking catalog, conservation across all input profile weights, input bounds, mocked generated response/provenance and OD weight rendering math |
| Source catalog inventory | PASS: 4 regions, 18 zones, 5 profiles, 18 allowed combinations, 24-hour arrays |
| Reference formula numerical range | PASS static independent range check of approximate matrix distance/time over model anchors; not a Rust generator invocation or real road validation |
| Static UI and locale | PASS: 67 unique HTML IDs, referenced static IDs exist, all 69 markup translation keys present in English/Arabic |
| Embedded asset paths, Python AST, JSON files and lockfile dependencies | PASS |
| Overlay unchanged original shared sources, lock dependency entry | PASS (full overlay comparison against original and LAB-01); no registry dependencies added compared with LAB-01 |
| Rust compile / Cargo metadata / rustfmt / clippy / Rust unit tests | NOT RUN: cargo and rustc unavailable in executor. Rust tests include 36 extreme allowed configurations, deterministic generation/roundtrip, attest/tamper, actual small simulator comparison, replay validator and authenticated API fixtures. These tests are supplied, not passed. |
| PostgreSQL schema migration, preservation of legacy rows, lifecycle tests, actual HTTP smoke | NOT RUN: PostgreSQL CLI/server and Rust toolchain absent. Integration test and scripts/lab02-smoke.py supplied. |
| Browser fixture and actual browser → Rust → PostgreSQL end-to-end | NOT RUN: Chromium binary absent (same executor limitation as LAB-01). Mock harness updated for generator, OD view, regeneration/reset, historical checks; syntax only checked. |
| MacBook measured performance or Cloudflare deployment | NOT RUN; not deployed. |

No claim that this stage is fully runtime-accepted, actual Saudi traffic calibrated, graphs verified or commercially validated. Real acceptance requires the build, migration, integration, browser and resource checks on intended hardware. 
