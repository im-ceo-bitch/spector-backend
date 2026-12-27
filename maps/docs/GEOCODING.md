# Block 06 — Spector Geocoding & Pickup Intelligence Engine 0.6.0

A regional native Rust engine for Saudi Arabia. It provides:
- forward text search/autocomplete in Arabic and English;
- mapped place/address lookup with category, location bias and optional hard radius;
- nearby-place and nearest-road lookup for coordinates;
- candidate locations for passenger pickup, with evidence levels and optional
  driver-to-candidate static routing check.

This is not a public-facing transport service, official Saudi National Address
service, pedestrian router, real-time airport curb management or legal stopping
verification. It is infrastructure for future matching, mobility and pickup APIs.

## Data, reproducibility, provenance

The builder consumes the **same immutable OSM dataset and release** as the
Road Graph Engine (Block 03), using the verified Block 02 catalog.
It requires exact region, release, manifest SHA-256, dataset, upstream
release, source license and attribution. Every graph road way must be present
in the pinned snapshot. Publication is atomic, no-clobber, and SHA-256
checksummed. Loading rejects corruption and the engine rejects a valid but
different road graph. Results include the graph and gazetteer SHA-256 and
source provenance. Keep ODbL attribution on user-visible results and comply
with relevant data obligations. No external commercial map query is needed.

OSM features:
- named points (hotel, worship, hospital, shop/mall, station, airport terminal/gate,
  place, other landmarks), mapped address fields and taxi ranks/entrances;
- named **eligible graph roads** use a representative point on a real graph
  segment (not street-number interpolation);
- area-like closed ways, complete multipolygon/boundary relations (including
  non-branching fragmented rings and holes) and explicit relation label nodes.
  GeoRust validates polygon topology and supplies interior points; uncertain,
  oversized, incomplete or invalid geometry is skipped and counted. No
  guessed centroid for a missing polygon. Nested relation outlines,
  ambiguous ring topology, address interpolation ranges, and building levels
  are not implemented. Representative area points are not building entrances.
- exact mapped OSM address properties: house/building number, street,
  district/suburb, city, postcode, unit, full address. Missing components are
  null; no fabricated official National Address, short address or postal code.
  No guaranteed linkage to the official Saudi Post/SPL address register.
- names from name, name:ar, name:en, official/alternate/short names and ref
  tags, no invented transliteration. Source strings remain as mapped;
  display language preference falls back to available source names.
- source OSM IDs are stable across this dataset's versions where OSM preserves
  them; do not assume different IDs represent different physical buildings.
  Duplicate POI representations (nodes and polygons/relations) are not merged
  by speculative proximity.

Overture imports remain supported by Block 02; this first geocoding adapter
uses the OSM graph-pinned dataset only. Add Overture Places/Addresses and
authorized Saudi National Address adapters separately, with explicit data
licenses, source-level provenance, entity resolution and quality audits.

## Search implementation and limits

Tantivy 0.27 provides the inverted index, token search, BM25 relevance,
prefix search and one-edit fuzzy matching. Unicode normalization library
handles compatibility/decomposition and combining marks; Spector folds
Arabic alef/yaa/taa marbuta variants, tatweel, and Arabic/Persian digits
for search only. Accent marks are folded in Latin search keys. All query
tokens must match; final alphabetic tokens of at least two letters can be
prefixes. Alphabetic tokens of at least four letters can have one edit
when fuzzy is enabled. Numeric tokens are exact. No raw query grammar or
script evaluation is exposed.

- query <=256 UTF-8 bytes, 1–8 normalized tokens of <=64 characters,
  1–50 results, optional category and valid WGS84 Saudi envelope.
- optional near coordinate and hard radius (0, 50 km]; radius filtering
  uses the R*-tree and true geodesic distances **before** Tantivy collection.
- text shortlist at most 256 hits, soft proximity bias applied inside it;
  `shortlist_truncated` indicates more matches. BM25 score is not a
  calibrated confidence. Search is not a full national address resolver.
- reverse lookup radius (0, 5 km], 1–50 nearby representative points,
  nearest directed graph road when present; distance is WGS84 straight-line,
  `address_verified` is always false. No assertion that a coordinate
  belongs to the nearest feature or address.
- spatial query candidate cap 50,000; fail instead of misleading silent
  truncation. Build: 2M source nodes, 300k ways, 100k relations, 6M total
  refs, 150k candidate places, 256 MiB raw label text, 4,096 refs per area
  relation/ring resolution. File cap 512 MiB, label cap 512 bytes.
- Tantivy index and R*-tree are rebuilt once when a regional Engine is opened.
  The CLI is for operators; long-running hosts should reuse an Engine.
  Tantivy writer uses one worker and a 32 MB writer budget. This is not the
  total heap or whole-country memory guarantee. At production scale shard
  and measure startup, query concurrency, RAM and document coverage.

## Pickup intelligence

Pickup request takes a passenger coordinate, radius (0, 500 m], limit
1–12, and optionally the driver's coordinate. The request's region must be
within the Saudi operational envelope, not outside a precise national border.
For each prospective meeting point:
1. Inspect nearby explicitly mapped taxi stand nodes or eligible entrance
   nodes. Exclude mapped private/service/emergency/conditional access and
   barrier entrances; an aircraft gate or terminal label alone is not pickup
   evidence. The entrance is nearby, not declared to belong to the selected POI.
2. Snap evidence to an eligible taxi-drivable road within 30 m; fallback
   to eligible nearest road candidates within passenger radius. Exclude
   motorway/trunk/primary/secondary, link, bridge, tunnel, roundabout,
   toll, mapped private/conditional/no-stopping/no-parking/service-driveway
   restrictions. Conservative rules may omit legitimate pickup locations.
   Absence of prohibitions is **not** evidence of permission.
3. Deduplicate by physical OSM road segment (opposite directions are not
   separate curb positions); favor mapped taxi rank, then nearby mapped
   entrance, then approximate road. Within evidence priority favor smaller
   passenger geodesic offset. Limit to 32 source hints and up to 100 graph
   snap candidates at a time; 12 distinct road candidates can be evaluated.
   `candidate_search_truncated` flags search/approach caps when reached,
   not the caller's requested result count. Nearby-road results are
   approximate and can be missing across extract boundaries.
4. Optional driver check: lazy-initialize the Block 05 Route Matrix Engine
   on the pinned graph; one origin, up to 12 candidate destinations. The
   matched road must be the same physical segment and within 1 m of the
   selected point. A different snap is explicitly marked, not treated as
   successful arrival. Results distinguish `matched_road` (static baseline),
   `different_snap`, `no_origin_snap`, `no_destination_snap`,
   `unreachable` and `not_requested`. Mapped road approach matches rank
   above candidates without a match; then evidence and passenger offset.
   Any route-matrix error (including work budget) fails the request rather
   than disguising it as no route.

Every candidate requires local confirmation. The result always labels stopping
permission, pedestrian access and curb side as unverified. No straight-line
offset is described as walking distance; no taxi rank is marked approved by
the operator or Saudi authorities. No barrier-free, real-time traffic,
restricted Haram zone, Hajj closure, airport terminal curb or legal guarantee.
Before a field pilot add operator-approved pickup zones, verified vehicle and
pedestrian access, dynamic restrictions, curb direction, local airport rules
and data freshness. Driver time is static route baseline, not live ETA.

## Operator workflow

The bundled fixture is completely invented. It includes a bilingual address,
taxi rank, public/private entrances, restricted roads, terminal, fragmented
multipolygon with a hole and an incomplete feature.

```sh
cargo run --locked -p spector-map-data -- --root data/maps sync examples/geocoding/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-geocoding-synthetic --release v1 --dataset osm --output data/graphs/geo-roads.json
cargo run --locked -p spector-geocoding -- build --map-root data/maps --region saudi-geocoding-synthetic --release v1 --dataset osm --graph data/graphs/geo-roads.json --output data/graphs/gazetteer.json
cargo run --locked -p spector-geocoding -- inspect data/graphs/gazetteer.json
cargo run --locked -p spector-geocoding -- search data/graphs/gazetteer.json --graph data/graphs/geo-roads.json --request examples/geocoding/search.json
cargo run --locked -p spector-geocoding -- reverse data/graphs/gazetteer.json --graph data/graphs/geo-roads.json --request examples/geocoding/reverse.json
cargo run --locked -p spector-geocoding -- pickup data/graphs/gazetteer.json --graph data/graphs/geo-roads.json --request examples/geocoding/pickup.json
```

All successful command results are JSON; request files capped at 64 KiB.
Corrupt artifacts, invalid requests, mismatched releases, cap violations and
routing failures produce nonzero exit, not a fabricated success. Publish new
graph and gazetteer as a validated pair, atomically switch them in the caller,
and retain the old pair while requests complete.

Native Rust integration: `spector_geocoding::Engine::new(artifact, &graph)`
then `engine.search(SearchRequest)`, `engine.reverse(ReverseRequest)` or
`engine.pickup(PickupRequest)`. No anonymous network endpoint is added.
Future integration must use the existing tenant-authenticated API,
request admission, concurrency limits and observability. 
