# MAPS-04 — Vector Cartography & Map Delivery

## Runtime architecture
The original Rust delivery crate is extended rather than replaced: GeoRust + R-tree spatial indexing, WebMercator tile-grid, GeoZero MVT v2, PMTiles v3, Axum. MAPS01–03 catalog, graph and fusion fingerprints are preserved. Build tools generate offline resources; no paid map provider or API key is required. The pilot is the operator-selected region [46.45,24.45,47.05,25.05] (W,S,E,N) around Riyadh and RUH, **not** comprehensive Saudi coverage. Full-reference OSM ways can extend beyond that region; the observed source extent is recorded separately, and tile buffers may spill into adjacent coordinates.

- Road hierarchy, land-use, water/streams, buildings, railways, airport runways/taxiways, OSM landmarks, selected CDLA Overture POIs. No private contacts or addresses in public tile properties. OSM and Overture have separate MVT layers, source IDs and attribution. Overture input is checksum-pinned to MAPS02, excludes auto-linked and review candidates, accepts selected crosswalk categories, confidence >=0.70 and CDLA-only source records. This is visual evidence, not validated operating status, pickup approval or routing.
- Four original MapLibre v8 styles (Arabic/English × day/night), road hierarchy and zoom visibility, label priorities, six original pictograms and 1x/2x sprite atlases. Measured OSM height only; missing heights do not become fictional 3D.
- PBF glyph ranges generated from licensed Noto Sans / Noto Sans Arabic via FreeType/Pillow, SciPy EDT and FontTools. Directory manifest SHA-256 and every file hash verified before origin starts. No remote font fetching. Fonts are OFL 1.1; notice and original fonts accompany the package.
- Archive immutable SHA, separate immutable asset SHA, representation-aware ETags, bounded local read concurrency. Current/style JSON short/no-cache; immutable XYZ and asset content may be edge-cached. Public map endpoint never exposes session, route or driver data.

## Native iOS
Use **both** the MAPS04 backend and companion iOS patch. The previous client rejects a sprite-bearing style. Updated client discovers and validates all advertised styles; when pinned local assets are present, glyph and sprite URLs must be exact URLs on the paired HTTPS origin, with the asset fingerprint in the path; attributes both providers. The dark appearance follows the system and preserves last observed viewport on a style change. Legacy releases without dark URLs/assets remain supported. No change to the public passenger session/pickup contract. No Apple Maps/Google Maps fallback in connected mode. Device/Xcode rendering, cache behavior, Arabic shaping and visual quality remain acceptance gates; a source patch alone is not an iOS build.

## Map publication
The real data archive is a separate deployment asset, not a repository overlay. Unpack it into a read-only directory on the MacBook. Retain previous map packs for rollback; keep the matching MAPS03 graph and gazetteer in the mobility process. The standalone visual origin only loads the PMTiles and asset directory; it does not need the graph/gazetteer/catalog in memory.

Build on MacBook:
```sh
cargo build --locked --release -p spector-maps-delivery
SPECTOR_MAPS_BINARY="$PWD/target/release/spector-maps-delivery" \
  bash ops/maps/serve-riyadh-pilot.sh /absolute/map04-package https://YOUR-EXISTING-MAP-ORIGIN
```
For local anonymous testing use `http://127.0.0.1:8081`. iOS discovery requires HTTPS. Existing integrated mobile sandbox uses:
```sh
SPECTOR_MOBILE_MAP_ARCHIVE_PATH=/absolute/map04-package/riyadh.pmtiles
SPECTOR_MOBILE_MAP_SHA256=<actual archive SHA from build-report.json>
SPECTOR_MOBILE_MAP_ASSETS_PATH=/absolute/map04-package/assets
SPECTOR_MOBILE_MAP_ASSETS_SHA256=<actual asset SHA from assets-report.json>
SPECTOR_MOBILE_MAP_BASE_URL=https://YOUR-EXISTING-PASSENGER-ORIGIN
SPECTOR_MOBILE_GAZETTEER_PATH=/absolute/map04-package/riyadh-gazetteer.json
```
Also use the exact prior graph and existing traffic/graph pin settings. Do not set the old external glyph URL together with local assets. Current sandbox-only security policy is unchanged.

## Cloudflare + MacBook
Recommended first: existing named Cloudflare Tunnel to loopback Rust origin; TLS at Cloudflare; cache GET/HEAD under `/maps/{packSHA}/tiles/` and `/maps/assets/{assetSHA}/` honoring content encoding, Cache-Control, ETag and Vary. Never cache the private passenger APIs or /maps/current.json as immutable. Optional R2 **Standard** private distribution/backup for the PMTiles and static assets (no direct public development bucket); a MapLibre native XYZ request still needs an origin/adapter, so copying PMTiles to R2 alone is not a deployment. No paid Containers needed. Use existing free quotas only; verify account-wide usage and billing policy before enabling R2. Cloudflare R2 standard monthly free allowance currently 10 GB-month, 1M Class A and 10M Class B operations; exceeding allowances may incur costs (https://developers.cloudflare.com/r2/pricing/). No Cloudflare resource or repository has been deployed/modified from this task.

Keep MacBook online for uncached origin requests. Compile/report one regional pack at a time, not all of KSA; use bounded Rust jobs and test RSS on physical Mac. For actual offline iOS region downloads a separate cache-management and storage-budget implementation and device tests are required; PMTiles is not natively an offline MLNMapView package.

## Reproduce
```sh
spector-maps-delivery build --map-root /data/catalog --region sa-riyadh-ruh \
 --release 2026-12-24-map01 --graph /data/riyadh-road-graph.zst \
 --gazetteer /data/riyadh-gazetteer.json --fusion /data/fusion.json \
 --fusion-sha256 <exact-MAPS02-artifact-sha> --bounds 46.45,24.45,47.05,25.05 \
 --min-zoom 8 --max-zoom 16 --max-tiles 50000 --output /data/riyadh.pmtiles
spector-maps-delivery audit --archive /data/riyadh.pmtiles --sha256 <actual-sha>
```
User-provided real regional source catalog remains required to rebuild. Font tools optional for regenerating assets: Python 3, Pillow, NumPy, SciPy, FontTools. All Rust production map path is independent of Python. Full license notices are in actual data package; original sources remain in MAPS01 data package. ODbL derivative obligations are not removed by packaging.

## Verified measurements
See [MAPS_04_VALIDATION.md](MAPS_04_VALIDATION.md) and machine-readable evidence in docs/maps-04-evidence.

## Acceptance gates
Linux Rust tests and real pack audit provide evidence for schema/checksum/transport only. Test physical iPhone 11/13 mini/17: stable pan and zoom, truthful attribution, Arabic/English labels and RTL shaping, four style modes, first-map time, sustained frames, memory, cache and network-loss behavior. Do not claim parity with Yandex or national coverage from a single regional pack.
