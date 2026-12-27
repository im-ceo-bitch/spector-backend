# LAB-01 delivery validation

Base: spector-backend-main 2.zip (SHA-256 73352153d642e7225645bcda0a6313cd82d1e1506de7af827d3a29a1fcc6668f).
Date: 26 December 2026 (Tashkent). No changes to live repositories, Cloudflare or MacBook.

| Gate | Result |
|---|---|
| Node 24.24.0 syntax check for app, contract and browser harness | PASS |
| Node contract suite | PASS: 4 suites/4 named tests; largest-remainder conservation across 999 totals, all 3 input fixtures, malformed input and original report provenance validation |
| HTML / static frontend links | PASS: 52 unique IDs, all static DOM references present, 58 markup translation keys in EN and AR |
| Python helper script AST | PASS |
| Rust embedded asset/preset paths | PASS (filesystem inspection) |
| Cargo.lock dependency names and versions | PASS (static TOML comparison only); existing registry packages unchanged, one new workspace package |
| Lock merge script on already-merged lock | PASS |
| Rust compile, Cargo metadata, rustfmt, clippy, unit/integration tests | NOT RUN: cargo/rustc absent in executor. Target must run commands in LAB-01.md. No compiled binary delivered. |
| PostgreSQL lifecycle test and live API (including browser → Rust → PG → report) | NOT RUN: PostgreSQL server/client and Rust toolchain absent. A disposable PG test and local smoke script are supplied. |
| Chromium fixture UI test | ATTEMPTED, BLOCKED: Chromium launcher exists but binary /usr/lib/chromium/chromium and Playwright-managed browser are absent. Harness supplied; no browser screenshot or successful browser execution claimed. |
| MacBook performance, free-tier Cloudflare deployment | NOT RUN / not requested in LAB-01. |

Source-code implementation is delivered; LAB-01 hardware/runtime acceptance remains OPEN until build, database integration, cancellation/recovery, real browser smoke and resource checks pass. The historical example report used by the frontend contract test is not a newly measured result. No production / enterprise readiness claim.

## Verify before exposure
1. Review combined branch Cargo.lock and migration separation.
2. Native `cargo build --locked --release -p spector-lab`, then Rust format/lint/test.
3. Run the ignored PostgreSQL integration suite on a dedicated empty test database and the real API smoke after starting the local server.
4. Open browser on Mac, run one 300–1000-request test, compare report with CLI for same scenario; test cancel and restart; test AR RTL and mobile widths. Check actual RAM, CPU and elapsed time.
5. Do not expose LAB-01 private token UI publicly. Add operator/tenant controls and reviewed Cloudflare deployment in later blocks.
