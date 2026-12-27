# CORE-02 — Spector Hybrid Fleet Intelligence 2.0

Cumulative delivery: native Rust mobility core on the original Block 20 ZIP and verified CORE-01. Single canonical registry/session, no separate allocation engine; existing candidate, dispatch, trip, demand, mobile, airport and regional code remain authoritative.

## Operating model for a green-taxi fleet

The existing session lease (120 s) and GPS freshness (30 s, accuracy, capacity, class and Saudi envelope) remain intact. An explicitly enrolled external vehicle must also have a fresh 30-second channel observation for its **exact canonical tenant, vehicle, driver and session**. The lease is measured from observation time, not arrival time. GPS qualification cannot resurrect expired external availability. No dependency additions.

The authenticated operator adapter submits versioned commands to an actual private operator API. No real Saudi meter, operator or government endpoint was assumed. A simulated meter uses precisely this API and the same transaction checks.

| Channel | Actual authority |
|---|---|
| Digital request/dispatch/app booking | Existing trips and dispatch, PostgreSQL active-trip unique indexes |
| Airport queue | Existing FIFO airport tickets/policy and claim transaction |
| Digital regional reservation | Existing directed route/regional policy and active trip |
| Street hail / partner dispatch / external intercity reservation | New durable external channel claim with unique ID and exact release |
| Offline/unknown/expired signal | Blocks managed supply, not a claim of availability |

An external event cannot allocate a vehicle when a digital trip or active airport ticket owns the driver or vehicle. Conversely, both ordinary and airport assignments use the same new SQL eligibility predicate when checking the final candidate under existing shared locks. The shortlist uses that identical predicate before rank; demand census shares it. Legacy traffic and routing data are not changed. A claim persists after shift closure, lost connection and process restart; release alone sets unknown until an explicit new available observation. Never expire a physical claim automatically.

Availability view prioritizes disabled/expired session, active digital trip/airport ticket, external claim/unknown/unavailable/expired/binding mismatch and GPS qualification. It is a coherent repeatable-read view, not a claim or a guarantee that a later concurrent request will succeed. The actual assignment still rechecks locks. The channel snapshot preserves source ID, observed/received times, revision and exact claim ID; the append-only committed event journal records original request/result. The production serving role can read/insert, but cannot update/delete journal rows.

Lock order: existing provider → driver → vehicle → session. Channel writes take exclusive driver/vehicle registry locks; assignments/airport joins already take shared parents and lock the session until commit. No reverse trip/policy/ticket row locks by channel writer. Historical command replay returns exact recorded receipt even when current snapshot has advanced. Reused event ID with changed payload, duplicate claim ID, stale CAS or non-increasing observation, mismatched source and unsafe binding change fail closed; a failed write cannot leave a successful journal entry or change current state. A new session cannot bypass a held claim on the same driver or vehicle.

## REST contract (authenticated private operator origin only)

Discover `hybrid_fleet_channels_rest_v1` in `GET /v1/info`.
- `GET /v1/fleet/sessions/{id}/availability` — read or write operator scope, reason + eligible_for_digital + active platform claim identifiers and external snapshot (null for legacy unmanaged). No public passenger route.
- `POST /v1/fleet/sessions/{id}/channel-events` — write scope, strict JSON, 201 new persisted event, 200 exact replay, 400 invalid schema/source/time, 409 conflict, tenant isolation, no-store. The operator must inspect the current view/revision after conflicts, not invent success. No direct meter write or driver app action is implied.

Example enrollment as unknown (synthetic fixture, replace event ID and timestamp with real values):
```json
{
  "schema_version": 1,
  "event_id": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
  "expected_revision": 0,
  "source": "synthetic",
  "source_id": "riyadh-meter-fixture",
  "observed_at_ms": 1800000000000,
  "action": { "kind": "unknown" }
}
```
After verifying actual free status, send `{"kind":"available"}` with the next revision, new event ID and strictly newer observed time. To allocate street supply send `{"kind":"claim","claim_id":"<uuid>","channel":"street_hail"}`; other enum channels are `partner_dispatch` and `intercity_reservation`. To end the external claim, use `{"kind":"release","claim_id":"<same uuid>"}`, then reconcile available. `unknown` and `unavailable` keep an outstanding claim. A closed prior shift may be reconciled/released on its exact persisted binding; only a live shift can enroll, rebind or acquire. An old unresolved state must be reconciled before rebinding that vehicle. Refresh available observations regularly before expiry (recommended cadence <=10 s; actual connector cadence to validate), with server-UTC clocks and an increasing timestamp. The old event ID is the retry key, not the claim ID. Source identity is immutable per enrolled vehicle; changing the trusted integration requires a coordinated migration, not a hidden overwrite.

Sandbox accepts only `synthetic`; Production rejects synthetic and accepts only `operator_attested` on authorized operator write routes, enforced both at API and storage runtime marker. These labels are declarations from the authorized adapter, not evidence of external certification. Do not expose operator API via the public Cloudflare passenger Tunnel. Keep auth and environment controls of the existing repo.

## Deployment gates and important limits

- Existing fleets remain backward-compatible and are **unmanaged** until enrolled with an explicit channel observation. Legacy eligibility continues for them (snapshot null). Before giving real street supply to digital dispatch, the operator must enroll every relevant vehicle and verify that all external events are reported. There is not yet automatic fleet-wide mandatory enrollment. The technology cannot observe unreported physical pickups or force a third-party meter to honor a rejected claim. External operators must call/reserve before accepting the physical pickup; for unexpected already-occupied reports conflicting with a digital/airport hold, the adapter must quarantine it using unknown/unavailable, reconcile the existing platform trip/ticket explicitly, and only then re-establish the physical claim. No silent release or second claim. The new view explains the competing state, but does not automatically cancel a rider's trip.
- This is a tenant-local contract. No assertion of cross-tenant shared physical identity or third-party exactly-once transport. Canonical operator IDs and ownership must be verified at pilot onboarding.
- No new map-matching algorithm, region permissions or Saudi regulatory determinations: existing GPS/region envelope/radius/class/accessibility checks are reused; the Maps branch supplies verified regional routing/map confidence at the integration gate. No new external integration credential or actual taxi-meter data.
- 30 seconds is a conservative engineering default, not measured Saudi fleet SLA. No national map or scale benchmark, live customer deployment or iOS changes.
- Committed events have durable audit evidence; each accepted heartbeat also creates a journal row. Retention/archival, rate limits and measured write volume must be designed and load-tested before mass fleet rollout; rejected commands return errors and the current view must be queried, not recorded as successful state transitions. Adapter authentication remains existing tenant-scoped operator credentials; partner-specific certification, audit export/retention/least-privilege credential scoping and operational recovery of unreported external changes belong to later partner integration/operational stages.

Migration `0013_core02_hybrid_channels.sql` adds only its own state/journal/indexes and shared SQL predicate. The 12 original migrations are byte-for-byte unchanged. The production grant script adds state read/insert/update and journal read/insert; apply the migration and rerun the restricted-role grants as approved DBA before production service. Existing deployment workflow remains unchanged; do not downgrade an already migrated DB or run old binaries against new schema. Migration number 0013 is reserved only on this branch; if Maps/Hub already chose 0013 or later migration versions, stop and coordinate a single integrated version before uploading. Never renumber a deployed migration.

## Cumulative archive use

This ZIP includes CORE-01 and CORE-02; the historical CORE-01 manifest remains for audit and is **superseded for preflight/post-application by CORE-02**. It is not a second standalone source tree. Guard checks original and CORE-01 content hashes or exact result, plus original migration digests and new version collision. It does not merge branch changes or detect all semantic conflicts. Do not upload both old and new cumulative archives simultaneously.

Before uploading, on a clean current backend checkout:
```bash
unzip -p /path/to/spector-backend-update-core-02-cumulative.zip scripts/core02-overlay-guard.py > /tmp/core02-overlay-guard.py
python3 /tmp/core02-overlay-guard.py --root . --archive /path/to/spector-backend-update-core-02-cumulative.zip
```
Stop on any conflict. Upload only the latest ZIP at repo root (existing GitHub Apply workflow format). After applying and pulling, repeat the checker with `--applied`. The existing Apply workflow does **not** run the guard itself. Shared API and production grants must be consciously merged with other branch changes. No modified workflow, map data, Cargo.lock/Toml or native iOS files.

Verification: use pinned Rust 1.100.1. Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`; use isolated disposable PostgreSQL 17 for `cargo test --workspace --locked -- --ignored`, all existing CI smoke scripts and `scripts/core02-restart-smoke.py` (requires built backend and TEST_DATABASE_URL). To reproduce actual 12→13 migration check, build the original trusted Block 20 binary separately, use a **new empty** disposable DB and run `python3 scripts/core02-restart-smoke.py --previous-binary /path/to/trusted/block20-backend`. The smoke seeds an active trip using the old binary, stops it, boots the new one, verifies the 13 migration versions and confirms external exclusivity. Do not use any live DB. See CORE-02-VALIDATION.md.
