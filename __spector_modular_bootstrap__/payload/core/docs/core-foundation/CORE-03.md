# CORE-03 — Trip Orchestration & Recovery

Scope: Mobility Core only; cumulative CORE-01–03 on the supplied Block 20 checkout. Maps and Hub are independently owned. All mobility logic is Rust. Reuse existing trip domain, SQLx/PostgreSQL transactions, journal, enterprise outbox, Axum and Tokio; no new queue, solver, database or crate dependencies. Migration 0014 adds durable supervision metadata to the existing single source of trip truth.

## Policy v1 (pilot defaults, not Saudi regulatory limits)

| State (existing v1 wire DTO) | Deadline | Recovery behavior |
|---|---|---|
| requested | 15 minutes from creation; 3 offers maximum | expired/exhausted -> cancelled, no_supply; audit distinguishes expiry and exhaustion |
| assigned (offer outstanding) | earlier of 45 seconds after assignment and request deadline | release assignment to requested; exhausted/expired -> cancelled, no_supply |
| accepted | 20 minutes since acceptance | pickup_delay review; retain reservation |
| arrived | 5 minutes since arrival | no_show_review; retain reservation until authorized action |
| in_progress | 2 hours since start | long_ride_review; never automatically release car or passenger |
| completed/cancelled | none | no automation |

Times are policy defaults for synthetic/pilot use, not measured KSA SLAs. Reassignment retains the trip ID and original budget. Offer rejection uses existing release; the third decline leaves an immediately due requested trip. Late assign/accept is rejected even without the worker. Review state is metadata, not a second state machine; normal genuine progression clears it. The new recovery command requires revision, expected session, explicit passenger-not-onboard attestation and opaque evidence reference. It can resolve no-show, reassign or fail no-supply before pickup. It cannot release an in-progress ride. Existing operator routes and v1 states remain compatible; this is not proof of identity or independent attestation, and previously authorized generic lifecycle commands retain their existing semantics.

## Durability

The trigger captures every revision in the shared trips table, including dispatch, airport, enterprise and native-app routes. The worker wakes every 2 seconds, processes at most 16 trips per tick, one SQL transaction per trip. Indexed due rows and trip-row locks with SKIP LOCKED allow multiple replicas; the worker rechecks policy using database UTC after acquiring locks. Existing transition, claim release, journal, enterprise outbox and new recovery event commit together. Reviews commit separately from state revision, once per due event. Failed transactions leave durable due work for retry. A crash before commit leaves no partial operation; a crash after commit can be resolved through the command receipt. These guarantees are within the tested transactional DB, not exactly-once network side effects. Monitor backlog/errors and investigate malformed rows/clock drift; this stage does not include dead-letter or a cross-region failover service.

Migration 0014 backfills existing rows: pending requests receive a fresh 15-minute grace; previously active assignments receive legacy_active_review with no automatic release; terminal rides have no deadlines. Existing command journal, financial records, and claim ownership survive. Old DB migrations are immutable. Apply 0014 with migration role before deploying the new Rust executable and reapply production grants using authorized DBA. Do not run old binaries on the new schema. Backup before migration, rehearse restore; do not drop or renumber already applied migrations.

## API and actual integration

The existing authenticated tenant-scoped endpoints remain unchanged. New private no-store endpoints under /v1/trips/{id}:
- GET /recovery — versioned trip and control snapshot (consistent read).
- GET /recovery/events?after_sequence=0&limit=50 — ordered audit cursor, bounded page.
- POST /recovery/resolve — read-write authorization and operator attestation; exact command replay returns original audit event; reused command UUID with modified data conflicts.
- GET /receipts/{command_id} — exact persisted result of a trip state-changing command after lost response.

Capability: trip_recovery_rest_v1. For operator recovery use the full current revision/session and freshly generated command UUID; a retry of the same command uses the same UUID and payload. Example request:

```json
{
  "command_id": "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
  "expected_revision": 4,
  "resolution": "reassign",
  "expected_session_id": "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
  "passenger_not_onboard": true,
  "evidence_ref": "operator-case-001"
}
```

Never put passenger PII in evidence_ref. Tenant read-only keys cannot resolve; tenant checks apply on all new routes. The gateway is not a verified Saudi identity provider. Review events use the existing enterprise outbox with allowlisted non-PII metadata. Business side effects remain separate from fare/payment settlement.

Mobile demo advance supports committed command replay even after trip revision changed; it returns current passenger view, not an old snapshot. Existing booking retry after no supply or reopening requests a fresh dispatch/airport attempt UUID (original unique booking/trip ID preserved); strict idempotency of each lower-level dispatch command and trip CAS prevent duplicate active assignment. This is intentionally not a new automatic matcher: once the worker reopens a trip, an operator or existing digital booking flow can seek another car; continuous advanced queue matching belongs to CORE-04. iOS and Hub UI integration of the new endpoints is not included.

## Archive use

The cumulative ZIP is an overlay, not a complete standalone source tree. CORE-03 manifest supersedes the CORE-01/02 manifests for preflight; older manifests are retained for history. Apply on original Block 20, CORE-01, CORE-02 or exact CORE-03, including non-conflicting independent changes. Use the trusted copy before upload, as existing GitHub Apply does not run the guard:
```bash
unzip -p /path/to/spector-backend-update-core-03-cumulative.zip scripts/core03-overlay-guard.py > /tmp/core03-overlay-guard.py
python3 /tmp/core03-overlay-guard.py --root . --archive /path/to/spector-backend-update-core-03-cumulative.zip
```
Stop on conflict. Upload only latest CORE cumulative ZIP at repo root, do not upload preceding cumulative ZIPs. Pull applied commit and repeat with --applied. Do not overwrite branch-shared files or blindly renumber migrations. Guard verifies hashes and paths, not semantic compatibility. CORE does not modify Cargo.lock/Toml, workflow, Maps data, Hub or iOS source. The published Maps 01–02 overlay has no overlapping file paths; combined compilation is still necessary when integrating independently developed branches.
