# Local Spector Sandbox on a MacBook

For an Intel MacBook with 8 GB RAM, prefer native Rust and native PostgreSQL;
Docker Compose is an optional alternative. See HYBRID_INFRASTRUCTURE.md. Use
the same native Rust engine and a local PostgreSQL 17, not a rewrite for
D1 or Supabase. Hardware, energy and network costs are not included.

## Preferred native macOS approach
Install a compatible PostgreSQL 17 server and Rust toolchain locally using
your supported macOS package/install method. Create a **dedicated** local
sandbox database and a restricted database credential with schema migration
rights; bind PostgreSQL to loopback, never to a public address. Build within
available RAM:
```sh
CARGO_BUILD_JOBS=2 CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8 cargo build --release --locked -p spector-server
# Set DATABASE_URL and SPECTOR_API_KEYS_JSON in the private shell environment.
# Set SPECTOR_TRAFFIC_GRAPH_PATH to a verified regional graph for dispatch.
bash scripts/run-native-sandbox.sh
```
The helper validates the local DB URL, sets sandbox mode and loopback
listeners. Native setup and real hardware benchmark have not been performed.
Never use a production database here.

## Optional Docker Compose
Start with Docker Engine/Compose v2 installed on the Mac. Open the source
repository in Terminal (the archive is an update to the repo). Generate
local secrets once; the helper refuses to overwrite an existing .env.
```sh
python3 scripts/dev-env.py
docker compose -p spector-sandbox up --build -d
curl --fail http://127.0.0.1:8080/health/ready
docker compose -p spector-sandbox logs --tail=50 backend
```
The Compose file fixes SPECTOR_RUNTIME_MODE=sandbox, uses a named local
PostgreSQL volume, binds HTTP/gRPC only to loopback and uses a local DB
service hostname reachable only on the Compose network. It intentionally
does not publish PostgreSQL to the Mac's physical network. Credentials
in .env are private; retrieve the development token locally and do not
commit it. Stop with `docker compose -p spector-sandbox down` (without -v
to retain data). Build may take several minutes and CPU/disk depending
on architecture. A native cargo run with locally managed PostgreSQL is
also possible, but requires separately installing pinned Rust and the
database tooling.

For a public demo, use Cloudflare Static Assets for the interface and
publish only deliberately exported synthetic analytics. The private
operator API must not be exposed directly using the public tunnel or
embedded shared token. The dedicated authenticated mobile sandbox origin is now available on loopback 8081; see MOBILE_INTEGRATION.md. If remote interactive access is required, consider a
separate secured Cloudflare Tunnel / Access configuration after testing,
including owner authorization and request budgets. Do not expose port
5432 or put Mac-local DATABASE_URL into a Cloudflare Container's runtime.

The Mac must be powered, have adequate free RAM/disk, and remain awake
when serving remote sessions. No continuous server uptime and no one-
million-event result is promised. Benchmark the actual Mac hardware,
CPU, memory, graph size, concurrency, p95/p99 latency, invariants and
error rates before marketing. Treat synthetic results separately from
live GPS or real-world performance. Real production can use the same
Rust package on a customer's Linux servers and distinct PostgreSQL
database (production marker), credentials and authenticated partner
adapters. Cloudflare Containers remain optional; no cloud deployment is
required for this local development.

Existing GitHub Apply/Deploy workflows are protected paths in the
user's ZIP unpacker. The archived CI workflow is a reference for full
verification; the unpacker will not replace it or the Cloudflare deploy
workflow. The user's previously configured automatic Cloudflare deployment
may still trigger after applying an update and fail if DATABASE_URL is
not set. For local-only work, use the repository checkout on the Mac
and keep cloud deployment manual/disabled. No GitHub secret or cloud
database is required for the local Compose path.

## Simulation & Sandbox (18)

Run Block 18 simulations natively via spector-simulation CLI or private Sandbox API. Only one job per origin computes concurrently; bounded fleet inventory and summaries instead of a million retained requests. See [Simulation](SIMULATION.md).
