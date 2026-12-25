# Spector Backend — optional Cloudflare deployment handoff

**Block 20:** the historical auto-migrating Container workflow described below is Sandbox-only. Production requires explicit migration, digest-file credentials, restricted PostgreSQL role and loopback serving behind a trusted TLS ingress. See [Production release](PRODUCTION_RELEASE.md). Do not start the legacy paid deployment automatically.

**Updated Block 14 strategy:** use the local MacBook Sandbox first (see MACBOOK_SANDBOX.md). Use free Cloudflare ingress/static assets and bounded data services per HYBRID_INFRASTRUCTURE.md. Cloudflare Containers deployment remains optional and needs a real reachable PostgreSQL instance; the Mac-local database URL must not be used in GitHub Secrets for cloud deployment. The historical Block 11 handoff checks below describe the supplied repo workflows, not a new remote deployment.

The source-only cumulative update is applied over the user’s existing Block 12/13 repository. The local cumulative source tree contains blocks 01–14 and migrations 0001–0007. The current delivery is an overlay of additions/changes relative to Block 12, not a full repository; see UPDATE_FROM_BLOCK_12.md. It contains only new or changed source, Cargo workspace/lockfile and
validation documents. Unchanged Dockerfile, examples and earlier code
remain in the installed repository.

## Applying the archive

Upload the original ZIP, unchanged and unextracted, to the root of the
GitHub repository's main branch. Its filename matches the existing Apply
workflow's `spector-backend-update-*.zip` path filter. No outer folder
exists within the archive. The original Apply workflow unpacks the files
directly into the repository, removes the ZIP and commits the result.
Do not upload older overlapping update archives at the same time.

The existing Apply and Deploy workflows are not replaced. Because Apply
protects .github/workflows, the included standalone ci.yml is a reference;
install it explicitly if needed. This source update cannot install protected
workflows. Disable or make the existing Containers deploy manual before
applying this archive if using the hybrid free-tier path.

The existing Deploy workflow triggers after Apply completes successfully.
Its source-verification step checks Cargo.toml, Cargo.lock, Dockerfile,
crates/spector-server/src/main.rs and absence of unapplied update ZIPs.
In GitHub Settings > Secrets and variables > Actions, configure all four
repository secrets before the deployment:

- CLOUDFLARE_API_TOKEN
- CLOUDFLARE_ACCOUNT_ID
- DATABASE_URL
- SPECTOR_API_KEYS_JSON

The last two are required runtime secrets, not Cloudflare account credentials.
The current deployment explicitly validates a reachable PostgreSQL URI with
sslmode=require, verify-ca or verify-full. It cannot directly use a D1
database binding/URL instead of PostgreSQL: the native Rust repository uses
SQLx and PostgreSQL-native migrations and spatial/transaction primitives.
Do not place credentials inside Git, the ZIP or chat.

The current Deploy workflow creates a Cloudflare Container with a small
HTTP gateway, then starts Rust with SPECTOR_AUTO_MIGRATE=true. Persistent
data must live in PostgreSQL, not the container's local filesystem.
The deployed health check is /health/ready; authenticated /v1/info
reports enabled capabilities. Current gateway binds HTTP, not public gRPC.

Map import, regional data, generated graph, vector tile archives and
traffic publication are separate operational setup. The deployment
workflow currently does not configure SPECTOR_TRAFFIC_GRAPH_PATH,
so the traffic/ETA HTTP features remain disabled until a trusted
regional graph is provisioned and configured. Mapping and routing library
source and executable build targets are included; no live Saudi dataset,
production-size benchmarks, external fleet integration or ready-to-serve
nationwide map are implied by this ZIP.

## Verification

The original user-supplied Apply step was executed unchanged against
a disposable copy of the repository with this exact ZIP, then the
original Deploy 'Verify backend source and applied ZIP' step was run.
All source archive members were compared with the resulting extracted
files, and pre-existing workflow bytes were verified unchanged.
This is a packaging verification only. The original Block 11 source
passed 79 tests on local PostgreSQL before repackaging, as recorded in
docs/FLEET_VALIDATION.md. No actual cloud deployment, Docker release build,
GitHub push, remote database migration or Cloudflare readiness is claimed.
