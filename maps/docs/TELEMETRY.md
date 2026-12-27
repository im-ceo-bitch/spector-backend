# Spector Location & Telemetry Engine 0.8.0

Block 08 is the native Rust live-location data boundary for Spector Mobility.
It receives partner-authorized vehicle GPS samples and preserves their original
position/time, classifies the quality of new fixes, maintains the latest usable
reported position, and provides bounded history and nearby lookups. It does not
invoke Google Maps, Google Roads or any external tracking provider.

## Architecture

    authenticated fleet integration / server-side mobile gateway
       | HTTPS bearer credential (tenant-bound)
       v
    Axum REST / shared concurrency and deadline policy
       |
       v
    spector-telemetry (validation, quality, freshness and ranking)
       |
       v
    SQLx / PostgreSQL
       +-- vehicle guard and latest pointer (per-vehicle row lock)
       +-- immutable accepted/rejected-for-live-update sample ledger
       +-- native point/GiST + B-tree indexes
       |
       +-- current location / history / nearby query
       +-- Block 03 RoadLookup (library, pinned graph candidates)
       +-- later Block 09 traffic observations

No GPS sample is appended to the tenant-serialized business event journal.
Vehicle ID and sample ID are nonnil UUIDs. Tenant ID is exclusively derived
from the authenticated credential. Every database lookup and lock key includes
tenant ID. Multiple service replicas can use the same PostgreSQL database;
the transaction lock is on one vehicle, not the entire fleet. The pointer
update and sample writes commit together. The schema's FK rejects orphan
latest pointers. Default service binds remain loopback; TLS ingress required
for remote use.

## Ingest

```http
POST /v1/telemetry/fixes
Authorization: Bearer <integration-key>
Content-Type: application/json
```

```json
{
  "vehicle_id": "7a875748-a443-4f2e-bbc3-8bae325df26a",
  "fixes": [
    {
      "sample_id": "0012ab34-a486-4d2d-a135-76a7f82a7788",
      "recorded_at_ms": 1797940100000,
      "coordinate": {"lon": 46.67, "lat": 24.70},
      "accuracy_m": 8.0,
      "speed_mps": 12.0,
      "heading_deg": 90.0
    }
  ]
}
```

Example time is invented. Use the device's actual UTC Unix milliseconds and
generate a stable UUID for each fix, preserving exact content through retries.
Speed/heading are optional (null or absent); heading is degrees clockwise from
north in [0,360), speed is metres/second. Accuracy is reported horizontal
metres, not an independently verified confidence interval. Coordinates are
WGS84 lon/lat, Saudi operational envelope 33–57 E and 15–34 N (not borders).
Examples use invented Riyadh-area coordinates, not a real tracked vehicle.

1–64 fixes per vehicle per request, body limit 128 KiB, uniqueness within batch.
Batches are processed chronologically (timestamp, UUID) and receipt order is
restored to input order. New structurally valid samples must be no older than
24 h relative to receipt and no more than 10 s ahead. Out-of-window and invalid
requests roll back the entire batch. Authenticated write only.

Response includes vehicle_id, receipts (each record and created boolean) and
latest (Location, or null). 201 if at least one new sample commits, 200 for full
replay, 409 for reused ID with different typed content (entire batch rolls back).
Idempotency key scope: tenant, vehicle, sample ID. A replay of retained data
returns its original receipt/classification even after its time window elapsed.
The latest field reflects the latest pointer at the serialized operation,
not the historical pointer at original ingestion.

Sample record fields: vehicle_id, fix (original), received_at_ms,
disposition, inferred_speed_mps (nullable). New data may be retained without
changing the live position. Arrival classifications:

| Classification | Meaning |
|---|---|
| published | eligible for current location when processed |
| historical | device time <= last published time; retain but never roll back |
| low_accuracy | newer fix reports accuracy worse than 50 m |
| implausible_jump | new fix's displacement exceeds 70 m/s after allowing both accuracy radii |

A gap >10 min allows a quality-eligible fix to re-establish location without
a speed inference. The thresholds are conservative initial engineering
policy, not statutory speed limits or a claim of fraud detection. Geometry is
never silently adjusted or replaced by a road coordinate. Within plausible
motion, inferred speed uses GeoRust WGS84 distance divided by elapsed time;
it is null below 1 s, above 120 s, when accuracy radii cover the displacement,
or when raw inferred speed exceeds 70 m/s. Do not treat it as a traffic
observation until later map matching and aggregation. A published arrival is
not proof of GPS authenticity or a driver's availability.

## Read

All endpoints are tenant-scoped and accept read_only/read_write keys.

- GET /v1/telemetry/vehicles/{vehicle_id}/location
  returns {"location":null} when no eligible fix exists; otherwise location
  has record, age_ms and freshness. Age uses device recorded time relative
  to server clock, clamped at zero for allowed slight future skew.
  Fresh <=30s, delayed <=120s, stale >120s. An old fix never masquerades
  as fresh because it just arrived.
- GET /v1/telemetry/vehicles/{vehicle_id}/history?from_ms=...&to_ms=...&limit=50
  half-open date range [from,to), max 24 h, limit 1..100. Returns records,
  has_more, next_after {recorded_at_ms,sample_id} or null. Continue with
  after_recorded_at_ms and after_sample_id together, same range. Stable
  tuple order, late insertions behind cursor may be missed by live scans;
  history is not CDC or an immutable snapshot across requests. Requery a
  bounded overlap if synchronization requires late observations.
- GET /v1/telemetry/nearby?lon=46.67&lat=24.70&radius_m=1000&max_age_seconds=30&limit=50
  radius 1..10,000 m, age 1..120s (default 30), limit 1..100. Only latest
  eligible fixes are candidates. Native PostgreSQL point/GiST selection
  uses a conservative Saudi-area bounding rectangle and time index.
  GeoRust performs exact ellipsoidal distance and nearest-first deterministic
  ranking, with vehicle UUID as tie-breaker. If eligible rectangle exceeds
  4,096 candidates, HTTP 400 instructs reducing the radius, rather than
  silently returning wrong nearest vehicles. Empty is a successful response.
  Nearness does not imply availability, legal stopping or route reachability.

Responses containing locations use Cache-Control: private, no-store. Errors
use existing JSON codes where produced by the application. 401 without
credential, 403 on read-only ingest, 400 on invalid coordinates/time/query,
409 conflict, 503 temporary storage/concurrency failure, 408 infrastructure
deadline, 413 body cap. Retry transient failures with bounded backoff and the
same IDs/content. Core gRPC remains compatible; this telemetry version is REST.
A mobile or operator application can poll protected latest/nearby endpoints.
There is no WebSocket/SSE subscriber, Kafka broker, phone SDK, device enrollment
or passenger exposure in this block.

## Road candidate handoff

The library's RoadLookup accepts a validated immutable Block 03 RoadGraph.
Its constructor computes the exact graph SHA-256 once; candidates() reuses
the graph's R*-tree and closest-position logic. The plausible search radius
is 2x accuracy, clamped 15–100 m, at most 8 directed candidates. It returns
the sample UUID, graph hash and candidate positions/distances, NOT a committed
path match or a validated traffic speed. Unmapped areas return no candidates.
Block 09 can reuse this boundary in its map-matching/traffic pipeline. Graph
loading is not required for the HTTP telemetry service.

## Retention and privacy

Apply migration 0002 on a test database first. Old schema rows are not removed;
business journal contracts remain intact. No automatic destructive cleanup is
performed by request handling. A trusted operator can invoke:

```sh
spector-backend --prune-telemetry 7 10000
```

Days 2–90 and batch 1–10,000. Each invocation clears up to the limit of old
latest pointers and deletes up to the limit of old sample rows where both
device and receive times predate cutoff. SKIP LOCKED yields to other writers.
This applies all tenants in the configured DB, intentionally only through local
operator CLI. Empty results end an ordinary repeat loop; busy rows may require
another run. Vehicle guard IDs remain as small metadata rows. The operation
does not delete business events. A purged old sample cannot be reinserted
with its original timestamp because the 24 h ingestion window has expired.
An earlier ID can be reused after purge with a new timestamp; client UUIDs
must never be recycled. Production requires explicit operator retention,
backup/export/deletion plan, access auditing and per-device/user auth.
No actual Saudi taxi credentials or real driver location data are included.
This is not legal/privacy-compliance certification.

No tenant integration secret should be given directly to an individual
driver or a public app. Ingestion currently trusts a partner-controlled
gateway. Vehicle assignment/authorization, consent, data minimization,
recovery identity, antispam quotas, clock drift monitoring, GPS spoofing
detection and encryption key management are deployment requirements.
Do not publish GPS positions through the unauthenticated map tile origin.
No production throughput claim: database load, data partitioning, retention
throughput and real-time streaming need measurement and later integration.
