> Latest cumulative LAB-06 uses schema v6 and the optional pinned Riyadh/RUH road network. See LAB-06.md for compatibility, migration and commercial evidence.

# Spector Mobility Lab — LAB-01 Foundation
LAB-03 cumulative update note: current schema is v3; apply 003 after 002, see LAB-03.md.

LAB-02 cumulative update note: apply the additive db/002-scenario-provenance.sql after 001 before running the updated binary; see LAB-02.md. Historical LAB-01 notes below.

Date: 2026-12-26. Scope: first engineering block, not enterprise or production release.

## What is actually implemented

- Standalone native Rust binary `spector-lab` in `crates/spector-lab` (automatically covered by the existing workspace glob). No changes to Core/Maps/simulation algorithms or passenger routes.
- The worker invokes the existing `spector_simulation::run` directly (same baseline and Spector policy in one seeded execution). The old process-local Sandbox APIs remain unchanged. Do not run a heavy passenger Sandbox job and heavy Lab job simultaneously on the 8 GB MacBook; the new concurrency cap is **Lab-specific**.
- Dedicated PostgreSQL database and `spector_lab` schema, separate from existing application migrations. Persistent configuration, lifecycle, submitted and execution build identifiers, monotonic progress and the original Rust report. Queue limit 8 including running; 128 retained results; 900-second cooperative per-job wall-time budget (not a hard OS kill; the engine checks its control at ticks/chunks). One logical running job across Lab workers by PostgreSQL advisory session lock and partial unique index. Manual explicit deletion of terminal jobs to reclaim capacity; no silent eviction.
- UUID + validated canonical scenario fingerprint idempotency, conflict on changed input. Idempotency lasts while row is retained. A queued cancel is immediately terminal; running cancel is persisted and cooperative. Terminal update checks the attempt UUID and cancellation flag. Session loss cancels local control when detected; isolated duplicate processes may briefly overlap CPU on a connection failure before the old process observes it, but cannot publish a second successful result for the same job. Interrupted running record becomes failed (or cancelled if requested) after replacement acquires the lock; queued records remain queued. Retry is a new experiment UUID, not a false resume claim.
- Private loopback HTTP server, 64 hex operator token hash with constant-time comparison, token not in browser persistent storage or URL, no CORS, no production mode, CSP/no-store, size cap, restricted DB pool. LAB-01 is **single trusted local operator**, not multi-tenant or public-access hardened. Public API/Tunnel publication is deferred.
- Original dependency-free modular web UI embedded into Rust build: English/Arabic (RTL), responsive, configuration, JSON input, exact preview, lifecycle, run registry, comparison and provenance, JSON export. Deliberate choice over provisional Vite/React: browser ESM/HTML/CSS + JSDoc, no added JS dependency/build toolchain on Intel Mac; evaluate framework need at LAB-08, no second engine.
- Three existing illustrative scenario inputs from `examples/simulation`, editable seed, fleet, request count and raw JSON. Largest-remainder allocation conserves exact totals; domain validation and all KPI calculations remain in Rust. LAB-01 accepts assumed matrices only, explicitly rejects pinned graph until LAB-04. No street-hail behavior control, vehicle animations, map UI or simulated live GPS in LAB-01; those need later blocks.
- No infrastructure/credentials changed. No live operator data, no Cloudflare publication, no fake report rendered by production frontend.

## Installation (MacBook; repository root)

Prerequisites: the existing pinned workspace Rust toolchain and Cargo, local PostgreSQL, psql, Node >= 20 only for frontend checks. Do not lower the existing Rust version requirement to fit an environment. This change introduces **no new external Rust crates**; Cargo.lock adds one workspace package. Keep the native backend and Lab processes separate.

1. As an authorized local PostgreSQL administrator, create an unprivileged role and a separate logical database on the same PostgreSQL instance. Example via the local admin psql session:

```sql
CREATE ROLE spector_lab_user LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS;
\password spector_lab_user
CREATE DATABASE spector_lab OWNER spector_lab_user;
REVOKE CONNECT ON DATABASE spector_lab FROM PUBLIC;
GRANT CONNECT ON DATABASE spector_lab TO spector_lab_user;
```

Use an OS-local secret manager or private interactive shell. Do not commit these credentials or reuse the passenger DATABASE_URL. Export `SPECTOR_LAB_DATABASE_URL` with the dedicated role/password/database (URL-encode password as needed). Database name must be `spector_lab` or start with `spector_lab_`. Initialize schema explicitly as that role:

```sh
psql "$SPECTOR_LAB_DATABASE_URL" -v ON_ERROR_STOP=1 -f crates/spector-lab/db/001-foundation.sql
```

2. Generate 32 random bytes as the operator token (save it securely if persistence across restarts is desired). Source the database URL from your protected environment, not Git.

```sh
export SPECTOR_LAB_MODE=sandbox
export SPECTOR_LAB_BIND=127.0.0.1:8092
export SPECTOR_LAB_TOKEN="$(openssl rand -hex 32)"
# Capture the real source revision in the binary (do not mislabel dirty work).
SPECTOR_LAB_BUILD_ID="$(git rev-parse HEAD)$(test -z "$(git status --porcelain)" || printf '%s' '-dirty')" cargo build --locked --release -p spector-lab
./target/release/spector-lab
```

Open `http://127.0.0.1:8092/` on the MacBook and enter the token. Never use the local HTTP path over an untrusted network. To retrieve the token locally use your own secure shell/secret store. Existing passenger endpoints remain unchanged; do not expose this service via a public tunnel in LAB-01. When LAB-10 access control is complete, configure Cloudflare Access and private API routing as a separate verified step.

3. Check from another local shell with the same token:
```sh
python3 scripts/lab-smoke.py
```
The script creates, verifies and deletes only its own new synthetic run. It does not delete existing experiments.

## API v1
All API calls require `Authorization: Bearer <64-hex-token>`. HTTP serves exact embedded local assets only; no third-party scripts, no browser DB access.

| Method / route | Semantics |
|---|---|
| GET / | Local web client |
| GET /v1/lab/config | Sandbox configuration, engine build identifier and queue limits; connectivity, not worker-liveness SLA |
| GET /v1/lab/presets/{name} | Existing scenario JSON, exact whitelist |
| POST /v1/lab/runs | `{"run_id":"uuid","scenario":{...}}`; validated, 202 queued or 200 same request |
| GET /v1/lab/runs | Summary records, descending creation time (bounded to 128) |
| GET /v1/lab/runs/{id} | Summary + exact `scenario` and optional `report` |
| POST /v1/lab/runs/{id}/cancel | Cooperative/idempotent cancellation; terminal state stays terminal |
| DELETE /v1/lab/runs/{id} | Explicit terminal-only deletion; 204; 409 if active |

States: queued → running → completed/failed/cancelled. queued → cancelled allowed. Terminal immutable except delete. List/detail fields: run_id, scenario_name, scenario_sha256, seed, fleet_size, total_requests, processed_requests, status, cancellation_requested, created_at_ms, started_at_ms, finished_at_ms, submitted_build, execution_build, error_code. Timestamp milliseconds UTC; UI displays Asia/Riyadh. Error response machine code and user-safe message; Axum may return text for malformed UUID path or unknown route. API 429 when pending/retained cap reached, 409 duplicate-ID conflict, 400 invalid scenario, 413 oversized body, 401 auth, 503 database. The browser preserves ID + exact request on ambiguous response within session and retries it; explicit lock/reload discards browser pending state but stored runs reappear in history. Recovering after disconnect is not retrying blindly.

## Tests
```sh
cargo test --locked -p spector-lab
# Format check after installing the target toolchain; run fmt for new crate if needed.
cargo fmt -p spector-lab -- --check
cargo clippy --locked -p spector-lab --all-targets -- -D warnings
npm --prefix spector-mobility-lab run check
```

Database lifecycle test: use a dedicated empty database named **spector_lab_test**; test writes only to it and deletes its own records after success. The test asserts it is empty before starting; failed tests may leave synthetic test records. As a separate non-prod test role, set explicit `SPECTOR_LAB_TEST_DATABASE_URL` and run:
```sh
cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle -- --ignored --test-threads=1
```
Browser fixture test uses a local mock response server and previously checked-in example report, not a new Rust execution. Optional Playwright + Chromium installed on development machine:
```sh
cd spector-mobility-lab
PLAYWRIGHT_MODULE=/absolute/path/to/playwright CHROMIUM_PATH=/absolute/path/to/chromium node tests/browser-fixture.cjs
```
See VALIDATION.md for precisely what was run in the delivery environment.

## Cross-branch integration
ZIP is an overlay rooted at repository root. Original base: `spector-backend-main 2.zip`, SHA-256 73352153d642e7225645bcda0a6313cd82d1e1506de7af827d3a29a1fcc6668f. Only existing file touched is Cargo.lock (one package entry, no new registry versions). All other files are new. Existing GitHub ZIP extractor intentionally preserves workflow files; none are changed. If Maps/Core modify Cargo.lock, merge the single `spector-lab` package entry on the current combined branch, then validate with Cargo on the target toolchain; never overwrite a newer lockfile with the older base from this overlay. Use `scripts/lab-merge-lock.py` if the dependencies match, else regenerate and review the lockfile. Later cumulative integration must merge each lockfile change, not layer full overlapping lockfiles blindly.

> LAB-05 successor: current source requires Core-05, uses Lab schema v5
> (migration 005), and gives cross-branch integration instructions in
> LAB-05.md. Prior validation receipts remain historical evidence.
