# MAPS-06 — Saudi Pickup & Access Intelligence
## Scope
An additive Rust access layer for existing versioned Riyadh/RUH map, street graph, gazetteer and authenticated mobile API. Reuses existing OSM PBF/catalog loader, rstar and pinned petgraph 0.7.1 Dijkstra. No replacement graph/search pipeline, new external service, secrets or Cloudflare paid resource. Overture remains search/cartographic evidence only, never a pickup authority.

- Ground-level mapped pedestrian topology; directed foot restrictions, access/conditional tags, barriers, locked gates, crossings, shared-node connectivity, level/indoor/bridge/tunnel controls. No connections inferred from crossing lines or merely nearby geometry. Unknown access is not certified permission; steps are allowed, not a wheelchair profile.
- Strict OSM building/way/relation membership ties mapped entrance to gazetteer site. No invented entrances, no universal site completeness. Separate mapped taxi stands and main/other entrances from approximate road suggestions.
- Existing directed car graph applies road class/access, no links/roundabouts/bridges/tunnels/tolls, explicit posted speeds above 50 km/h excluded; mapped restricted ways/nodes and junction screening. These are conservative candidate heuristics, not traffic law or true curb availability. Geometric left/right refers only to directed edge and mapped point; arrival edge and offset can be computed for authenticated operator CLI requests with driver_origin. Passenger endpoint does not accept a driver-origin approach claim.
- Local bounded pedestrian Dijkstra, 800 m network limit, 4096 local vertices, 256 output geometry points; endpoint gaps up to 12 m explicitly reported and excluded from modeled network length. Explicit missing/ambiguous anchors, missing shared road connector, no path and unavailable states. No straight-line walking fallback passed off as a route. Source-level evidence classification, not probability or verification. All responses retain confirmation requirement.
- Scope-aware synthetic airport policy can filter pickup areas and reject staging-only or ambiguous overlap at mobile picker/API suggestion level. Policies tied to graph, validity, session and sandbox. No live operator rules, airside authorization, dispatch enforcement or complete booking-path restrictions introduced here. Policies absent/mismatched do not establish legal pickup.

## Contract
Existing authenticated POST /v1/mobile/pickup, same endpoint and version; optional site_id identifies known gazetteer object; pickup_version=saudi-pickup-v2, access_sha256, site_status, fallback_required, confidence, entry_kind, linked_site_ids, walking, geometric_side and arrival evidence are additive. Existing clients ignore additional fields. Inputs bounded; nonmatching site ids report missing association, not guessed entrances. Policy status is additive. Stopping/pedestrian/curb verification remains false. iOS cumulative 04–06 update distinguishes evidence, modeled subpath length, manual confirmation and explicit airport restriction in the picker. Current iOS sends coordinates, not the optional site_id; backend/operator path supports it.

## Immutable data, deployment, rollback
Separate MAPS06 data pack depends on prior MAPS01–05 assets; no graph/gazetteer/PMTiles replacement. Pin exact raw access SHA and source/canonical graph/gazetteer and coverage. Server refuses startup on incompatible optional layer. On MacBook unpack data to existing local read-only data directory, retain prior private runtime.json fields and add both strings:
```json
{
  "SPECTOR_MOBILE_ACCESS_PATH": "/absolute/map06-package/riyadh-access.json",
  "SPECTOR_MOBILE_ACCESS_SHA256": "3c396df88a000a3b73bc786237e83bdc285fb49d0710a44c15c063a55dc35bde"
}
```
Apply cumulative backend ZIP at repo root. Existing Apply workflow protects .github/workflows; replace the deploy workflow manually with separately delivered deploy-spector-backend-maps06.yml, at .github/workflows/deploy-spector-backend.yml. Keep Cloudflare Tunnel, existing API authentication, CPU permits, private database and local asset settings. No credential changes. Do not edge-cache authenticated pickup. Maintain one region/process on 8 GB MacBook until full-stack resource profiling. Rollback by removing both optional settings and restarting; verify backward compatibility. Apply iOS cumulative zip separately to kepler-spector. Xcode build and live mobile smoke on real runtime remain release gates.

## Reproduce
```sh
cargo build --locked --release -p spector-geocoding --bin spector-geocoding
target/release/spector-geocoding build-access --map-root /path/to/catalog \
  --region sa-riyadh-ruh --release 2026-12-24-map01 \
  --gazetteer /data/riyadh-gazetteer.json --graph /data/riyadh-road-graph.zst \
  --bounds 46.45 24.45 47.05 25.05 --output /data/riyadh-access.json
cargo run --locked --release -p spector-geocoding --example maps06_eval -- \
  /data/riyadh-road-graph.zst /data/riyadh-gazetteer.json \
  /data/map06-package/cases.json /data/map06-package/riyadh-access.json \
  3c396df88a000a3b73bc786237e83bdc285fb49d0710a44c15c063a55dc35bde
```
Dataset and benchmark source © OpenStreetMap contributors; Geofabrik; ODbL-1.0. See MAPS_06_VALIDATION.md for observed results, limitations and release gates.

## MAPS-17.1 candidate evidence

After ranking and applying the result limit, at least one returned candidate must have a mapped walking path, a link to the requested site when one was supplied, and a matched road approach when a driver origin was supplied. Otherwise `fallback_required` stays true. Evidence from separate candidates cannot be combined. Passing this filter provides no legal or safety clearance.
