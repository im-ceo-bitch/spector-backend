# Spector Mobility 1.0 — Block 20 release and partner handoff

## What this release is

The cumulative 20-block Rust engine, API, map tooling, Saudi-oriented Sandbox,
and reliability layer are delivered as source. The project is an operator-side
technical pilot, not a licensed Saudi taxi operator or a public consumer service.
The iOS passenger origin belongs to the **sandbox only**; the real operator
uses its own interface and integrates via authenticated REST / gRPC and the
enterprise connector/feed contracts. Keep the existing API version and tenant
and idempotency semantics. Use actual operator-approved tariffs, validated
road graph and data provenance, not the simulated fixture as live evidence.

No paid Cloudflare resource, deployment, certificate, Apple build, real operator
data, contract or commercial/Saudi regulatory certification is created here.

## Deployment boundaries

| | Sandbox demonstration | Partner pilot (production mode) |
|---|---|---|
| Runtime mode | sandbox | production, explicit |
| DB | dedicated sandbox PostgreSQL | dedicated fresh production PostgreSQL |
| Operator credentials | existing env JSON OR private digest file | private digest file only |
| Migrations | auto allowed | explicit pre-service migration only |
| HTTP/gRPC | local loopback; existing sandbox-only container option | loopback, trusted TLS reverse proxy / private network gateway |
| Passenger origin/simulation | optional | prohibited |
| Maps | fixture or curated regional graph | externally reviewed graph hash, no fixture substitution |
| Billing | existing free Cloudflare resources if allowance remains | partner infrastructure and agreed capacity |
| Data | exclusively synthetic/approved demo data | operator-controlled real data after acceptance |

The production serving role checks privileges and refuses migration owners,
superusers, inherited roles, schema creation and protected marker/migration
table write permissions. This is defense in depth, not PostgreSQL RLS: business
queries are tenant-scoped in the application and network/DB access must remain
private. A compromised SQL account can access the granted tables across tenants;
for stronger isolation, deploy per operator/DB and do an independent security
review. Private metrics must never be forwarded publicly.

Public TLS termination is outside Rust; bind the service on the same trusted
host as the ingress or use a properly secured local proxy. No direct Internet
plaintext exposure. For a remote PostgreSQL database, supply SQLx
`sslmode=verify-full` with trusted CA and matching hostname. Local literal
loopback or absolute Unix socket is allowed. Use an explicit database name.
No custom PostgreSQL startup options in production. PostgreSQL must not be
internet exposed. Configure actual credential rotation, backup encryption,
access logging/alerts, incident response, and host supervision.

No automatic changes to account settings. The intended Cloudflare hybrid
model stays unchanged: Mac native heavy Rust/PostgreSQL, Cloudflare Tunnel/TLS
plus Access for restricted demonstration (if already configured and within
account allowances), static map content only where appropriate. Protect
operator endpoints and do not attach the observability port or PostgreSQL to
a public tunnel. Never bypass Cloudflare or partner ingress identity policy.
No claim that public gateway is configured in this release.

## A. Sandbox on the Intel MacBook (8 GiB)

Use the existing dedicated sandbox data, trusted graph/gazetteer/tiles, and
mobile pairing. Build locally with two compile jobs. This command retains
earlier behavior:

```bash
CARGO_BUILD_JOBS=2 cargo build --locked --release -p spector-server -p spector-simulation
bash scripts/run-native-sandbox.sh
```

Limits 32 business requests, 8 connections, 2 CPU workers, 1 simulation.
Existing operator JSON secrets still work. Do not set a digest file and the
legacy environment registry simultaneously. Export and protect synthetic results;
do not create live Saudi passenger trips on this laptop. The iOS app is
unchanged here and a TestFlight build is a separate step.

## B. Production initialization (authorized partner DBA)

1. Provision a fresh dedicated DB, a migration/maintenance owner, and an
   independent login `spector_runtime` with NO elevated role flags and
   no role memberships. The role owner must not be the runtime role.
   Use the partner's secret manager; create/set passwords outside source.
2. Create a private 0700 directory and generate a 256-bit random operator key.
   Keep the client secret separate; copy **only digest registry** to server.

```bash
python3 scripts/operator-credential.py --tenant YOUR_OPERATOR_UUID --scope read_write \
  --registry /PRIVATE/server-keys.json --client-secret /PRIVATE/client-token
```

Server file must be a regular per-service private file (0600/0400), not a
symlink. Digest itself cannot authenticate. Existing keys can be rotated by
adding another independent digest entry for the same tenant/scope to a new
private registry, restarting safely, moving the authorized client, removing the
old entry, and restarting again. No dynamic hot reload or per-key expiry is
claimed. Use separate scoped read-only credentials where possible.

3. Migration process: on **the dedicated production DB**, configure
   `DATABASE_URL` (migration owner's private DSN), explicit mode, and the
   digest file. Remove raw env secrets and all SPECTOR_MOBILE_* variables.
   Production marker/preflight checks occur before schema migration.

```bash
export SPECTOR_RUNTIME_MODE=production SPECTOR_AUTO_MIGRATE=false
export SPECTOR_API_KEYS_FILE=/PRIVATE/server-keys.json
unset SPECTOR_API_KEYS_JSON
# DATABASE_URL must be injected by partner secret management.
spector-backend --migrate-only
# DBA: configure only in the same marked DB, using psql's private service config
PGSERVICE=spector_migration psql -X -v ON_ERROR_STOP=1 -f ops/production/runtime-grants.sql
```

Script grants explicit business tables SELECT/INSERT/UPDATE and read-only access
to SQLx migration metadata and runtime marker. No DELETE/TRUNCATE granted;
retention and traffic publication use a separately authorized maintenance role;
no sandbox mobile tables are granted. Run this script only against the
dedicated marked DB with a fresh runtime login. Review privileges after each
future schema change, not blanket default grants.

4. Serving process: configure `DATABASE_URL` to the **runtime login**,
   `SPECTOR_RUNTIME_MODE=production`, `SPECTOR_AUTO_MIGRATE=false`,
   `SPECTOR_API_KEYS_FILE`, monitor and control plane on loopback.
   Configure `SPECTOR_TRAFFIC_GRAPH_PATH` and
   `SPECTOR_EXPECTED_GRAPH_SHA256` from an independently verified release.
   A supplied graph must exactly match its pinned hash. A graph-free control
   plane may start; it does NOT enable routing/ETA functionality. If a hash
   is set without a graph, startup refuses. Routing artifact validation is
   distinct from checking real Saudi roads, road legality and data licenses.
   Ensure no SPECTOR_MOBILE_* variables. Never use SPECTOR_ALLOW_INSECURE_BIND
   in production. Use system service supervision and the TLS ingress.
5. Verify /health/live, /health/ready, authenticated /v1/info and actual
   capabilities before enabling traffic. The server checks exact migration
   version/checksums and DB mode at startup. A production process refuses
   a sandbox-marked database; an unmarked db with earlier Spector tables
   requires DBA review, do not relabel it. The database marker is not a
   live attestation of customer data correctness.

## C. Backup, restore, rollout and rollback

Use existing PostgreSQL client tools matching the DB version, private PGSERVICE
and pgpass or other partner secret management. Store backups in 0700 directory
on encrypted storage, archive perms 0600, off-host encrypted copy per operator
policy. Never put backups or real telemetry in Cloudflare public R2 or Git.
Keep the separately trusted SHA-256 and metadata. Backup command is a logical
snapshot, not continuous point-in-time recovery or encrypted backup by itself.

```bash
PGSERVICE=spector_backup python3 scripts/database-backup.py backup \
  --database spector_prod --file /PRIVATE/backups/spector-001.dump
# Create a NEW isolated empty DB first. Use its own PGSERVICE, verify database name.
PGSERVICE=spector_restore python3 scripts/database-backup.py restore \
  --database spector_restore_001 --file /PRIVATE/backups/spector-001.dump \
  --sha256 TRUSTED_SHA256 --confirm-empty
```

Restore tool refuses an existing populated DB, does not run --clean/--create,
uses a single transaction, and checks archive integrity before restoring.
Use only backups from trusted producers; a database archive can contain SQL.
Archive excludes ACL/owners; DBA must separately reconfigure approved runtime
roles and grants. Verify marker/schema, row counts and representative routes,
fare and trip/event/connector operations. Measure actual RPO/RTO; establish
continuous WAL backups if the operator requires PITR. Do not overwrite a live
DB to "roll back". Restore into a separate environment, reconcile new writes,
then perform an operator-approved cutover. Because schema history is checked
exactly, binaries from another migration generation must not run against an
incompatible schema. Plan DB/binary upgrades as coordinated releases.

## D. Native binary-only package

Build on the destination OS/architecture with Rust 1.100.1 and the locked
workspace; no source files or real datasets in the binary ZIP.

```bash
CARGO_BUILD_JOBS=2 python3 scripts/package-native-release.py build \
  --output /PRIVATE/spector-native-release.zip
python3 scripts/package-native-release.py verify /PRIVATE/spector-native-release.zip
```

Produces a local native release of server, map tools, route/matrix, geocoding,
tiles and simulation CLI, with Cargo.lock, operation docs and SHA-256 per
member. Compare the archive digest via an authenticated channel; hashes alone
are not a signature. Do not use a Linux binary on macOS or vice versa. No
production image push or signed notarized binary implied.

## E. Operator acceptance gates (before commercial traffic)

- Agree the regional trial boundary and real licensed/approved policy sources;
  verify OSM data license, attribution and any derivative database obligations.
- Confirm customer integration credentials, REST/gRPC API cases and connector
  feed checkpoints, failure recovery, idempotency, audit and data minimization.
- Validate actual authorized pickup points, restrictions, ETA/dispatch/fare
  against representative partner logs; review Arabic addressing and airports.
- Verify real RPO/RTO, sustained regional throughput, multi-tenant/abuse
  controls and host monitoring/alerts; partner infrastructure sizing based on
  release measurements, not the offline million-request fixture.
- Commission independent security review and local regulatory/legal review
  with partner responsible for Saudi transport, privacy/data hosting and
  consumer matters. This source package does not establish compliance.
- Keep Sandbox and production service processes, DBs, keys, graph versions
  and reports separate. Contract, licensing, SLA and operator acceptance are
  not implied by completing this technical development block.
