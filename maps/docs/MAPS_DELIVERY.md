# Spector Maps Delivery Engine 0.7.0 — Saudi regional vector maps

Block 07 turns the **same pinned map release, road graph and gazetteer** into
a compact vector map suitable for a mobile MapLibre renderer, a web sandbox or
a partner's private deployment. This is a read-only map origin, not the trip API.
All server-side map compilation and serving logic is native Rust.

## Architecture

    OSM PBF -> Block 02 immutable catalog
       |          -> Block 03 road graph -> Block 06 gazetteer
       +------------------+------------------+
                          v
        Block 07 source visual feature adapter
        GeoRust geometry + tile-grid WebMercatorQuad + rstar
                          v
           GeoZero MVT v2 -> PMTiles v3 (gzip)
                          v
        checksummed local release -> Axum XYZ / TileJSON / MapLibre style
                          v
                   CDN / MapLibre client

Source OSM ways are separate from the taxi graph: a pedestrian footway,
private service road or restricted road can be visible without being
routable. `taxi_graph_member` indicates only that **some** segment of the way
exists in the pinned taxi graph, not that every segment/direction is legal.
Drivers use Block 04 routing; pickup suggestions use Block 06. No map marker
represents municipal stopping authorization.

## Build and inspect

Use an imported regional OSM snapshot with its exact graph and gazetteer.
For an explicitly fictional test fixture, run `bash scripts/maps-delivery-smoke.sh`.
For actual regional releases, replace all path and region values with your
operator-approved inputs. No remote map fetch happens during compilation.

```sh
cargo run --locked -p spector-maps-delivery -- build \
  --map-root /data/catalog --region riyadh --release 2026-12-01 \
  --graph /data/riyadh.graph.json --gazetteer /data/riyadh.gazetteer.json \
  --min-zoom 8 --max-zoom 17 --max-tiles 50000 \
  --output /data/releases/riyadh-2026-12-01.pmtiles
# Record the actual SHA-256 printed in the build output as release metadata.
cargo run --locked -p spector-maps-delivery -- inspect \
  --archive /data/releases/riyadh-2026-12-01.pmtiles --sha256 "$MAP_SHA"
```

The source contract includes OSM dataset ID, region, upstream release,
manifest hash, graph hash, gazetteer hash and source license/attribution.
The builder refuses mismatches, incomplete geometry is skipped and counted,
and regional work budgets fail explicitly instead of silently truncating
tile contents. Archive publication is no-clobber, checksummed, synced and
uses a temporary sibling file. Use a **read-only mounted, trusted** archive
path in serving; don't edit the underlying file in place. To roll back,
restart against a previous verified archive and configure the ingress to
retain older version routes for clients if required.

### Layers and rendering

| MVT layer | Content | Earliest zoom |
|---|---|---:|
| roads | selected OSM road/path classes, original names, graph membership | 8 |
| water | supported mapped water areas | 10 |
| landuse | selected land-use and natural polygons | 11 |
| waterways | selected mapped flowing-water lines | 12 |
| buildings | complete OSM building ways/multipolygons | 15 |
| places | sourced settlement, airport, transport, worship, hospital, hotel, shopping, mapped taxi/entrance anchors | 8 |

Class-specific thresholds: roads major 8–12, residential 13, service 14,
walking/cycling 15; taxi/entrance points 16. No inferred parcel, address or
private unit data in public tiles. Original Arabic and English names stay
separate. Unknown names are not translated or invented. Shared OSM geometry
assembly validates rings and holes; GeoRust clips to a buffered tile polygon.
Tile extent 4096, edge buffer 64 units, point labels owned by one XYZ tile.
Quantization can drop collapsed or invalid geometry at lower zooms. The
basemap profile deliberately omits global coastlines, administrative boundary
rendering, terrain, lanes, 3D buildings, aerial imagery and live closures.

## HTTP origin

```sh
cargo run --locked -p spector-maps-delivery -- serve \
  --archive /data/releases/riyadh-2026-12-01.pmtiles --sha256 "$MAP_SHA" \
  --listen 127.0.0.1:8081 --base-url http://127.0.0.1:8081
```

| GET / HEAD | Result |
|---|---|
| /health/live | liveness 204 |
| /maps/current.json | active archive SHA, provenance, style links; revalidate |
| /maps/{sha}/tilejson.json | standard TileJSON 3.0 with XYZ template and source attribution |
| /maps/{sha}/style-ar.json | MapLibre v8 style, Arabic label preference |
| /maps/{sha}/style-en.json | MapLibre v8 style, English label preference |
| /maps/{sha}/tiles/{z}/{x}/{y}.pbf | vector tile, representation-specific ETag, gzip or identity |

Valid missing tiles are 204. Unknown SHA or unpublished zoom: 404. Invalid XYZ
or file suffix: 400. Neither supported encoding accepted: 406. Saturated reader:
503, Retry-After 1. Read failures: 500. No internal paths exposed by these
handlers. Tile responses are immutable for one year; TileJSON/style 300 seconds
because the public origin/glyph configuration can change. Public map content
may be cached at a CDN. Preserve `Vary: Accept-Encoding`, ETag and cache headers;
use TLS at the ingress, enforce rate limits and timeouts there. No private
trip, driver or user data belongs at this origin. CORS read-only GET/HEAD.

Origin has no runtime map service calls; pinned file descriptor / positioned
PMTiles reads and bounded blocking workers protect the async runtime.
Default 16 concurrent reads, configurable 1–128; no claim about a specific
request-per-second or user count until Block 19. Trusted archive validation
does not make arbitrary attacker-supplied PMTiles safe to open.

### Integrating MapLibre (separate UI repository)

Use `style-ar.json` or `style-en.json` as the map style URL. Geometry draws
without fonts. **For text labels**, configure `--glyphs-url` or
`SPECTOR_MAP_GLYPHS_URL` to your own HTTPS endpoint template, e.g.
`https://maps.example.com/fonts/{fontstack}/{range}.pbf`, hosting legally
redistributable Arabic and Latin glyph PBFs under the configured
`Noto Sans Regular` font stack. The server activates symbol layers only
with that configuration; no font files or provider API are hardcoded. Web
clients also need MapLibre RTL text support; verify actual Arabic shaping,
font coverage and device rendering before shipping. Always display attribution.
Render routes, driver markers, pickup pins and dynamic overlays separately
from immutable base tiles, with separately authorized application APIs.

## Regional resource policy and limitations

One archive per regional extract and deployment process. Source budgets:
2M nodes, 300k ways, 100k relations, 6M refs, 150k visual source features,
4M visual vertices; geometry references max 4096. Tile budget default 50k,
hard max 100k, zoom cap 18; per tile 40k candidate, 10k encoded feature,
250k vertex, 2 MiB raw. Pack byte budget 8 GiB total raw/packed.
Large urban or country-wide sources must be partitioned and tuned against
measured data. Bounds are the actual supported feature extent, not proof
that all roads/addresses are mapped or a legal Saudi national boundary.

No OSM tile-server scraping; derive vector tiles from licensed input extracts.
OSM source attribution and ODbL obligations remain when distributing derived
databases or public produced works. Keep the original source and provenance
and publish the required notices/access under the applicable license. This
archive carries only the fictional development fixture, not a bundled
country-scale map or live traffic. No Google Maps license/API dependence.

Next: Block 08 Location & Telemetry Engine (live positions, freshness and
movement validation); it is intentionally not simulated here.

MAPS-04 extension: [regional cartography, pinned assets and native iOS](MAPS_04_VECTOR_CARTOGRAPHY.md).
