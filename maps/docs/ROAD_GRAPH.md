# Spector Maps — Block 03: Geospatial & Road Graph Engine

## Purpose and dependency choices
The new `spector-road-graph` Rust crate consumes a pinned, immutable Block 02
map snapshot. It converts OSM road topology into directed edges, normalizes
mapped turn restrictions for the Saudi taxi profile, builds spatial indexes,
and publishes immutable, checksummed regional graph artifacts. Block 04
consumes this Rust API (see docs/ROUTING.md); no shortest-path or ETA implementation is shipped
in this graph crate. The public HTTP/gRPC backend remains unchanged.

Reusable Rust libraries: `petgraph` directed graph and union-find, `geo`
(GeoRust, WGS84 ellipsoidal distance via GeographicLib and closest-point
geometry), `rstar` R*-tree, Serde, SHA-256, tempfile and Clap. Do not build
our own spatial tree, geodesic solver or general graph algorithms.

## Offline repeatable example
The tiny Saudi-coordinate fixture is **invented**, not real road data. Its
editable OSM XML and equivalent PBF are included. The PBF was encoded with
pyosmium in test setup; Python is not a product dependency. All engine and
production tooling are Rust except existing shell/container/CI infrastructure.

From the repository root:
```sh
cargo run --locked -p spector-map-data -- --root data/maps sync examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-synthetic --release v1 --dataset osm --output data/graphs/saudi-v1.json
cargo run --locked -p spector-road-graph -- inspect data/graphs/saudi-v1.json
cargo run --locked -p spector-road-graph -- snap data/graphs/saudi-v1.json --lon 46.6705 --lat 24.70005 --radius-m 50 --limit 5
cargo run --locked -p spector-road-graph -- turn data/graphs/saudi-v1.json 0 1
```
A build names the map region, exact release, and dataset. Existing graph
files cannot be overwritten: publish a new filename for a new map release.
`turn` arguments are artifact-local directed-edge IDs, not OSM IDs. The
command reports whether the *represented explicit transition* is allowed;
it does not certify real-world driving legality. The CLI emits JSON on
success and returns nonzero on errors. Docker includes both map and graph
operator tools; mount input snapshots read-only and graph output writable.
Use these as privileged local operations, not arbitrary public file endpoints.

## Saudi-first data and regional preparation
Start with operator-prepared extracts for Riyadh, Jeddah, Makkah, Madinah,
Dammam, airports and corridors. The GCC OSM extract also covers neighboring
countries. Select actual regional/country boundaries upstream (existing GIS
tools, not a custom national clipping algorithm). The Saudi profile's
33–57 E, 15–34 N envelope is only a coarse safety check, **not** a Saudi
border polygon. A trusted manifest identifies source and region. OSM
attribution and ODbL provenance are retained in every artifact. Overture
transportation is preserved by Block 02 as a distinct snapshot; deliberately
do not merge by coordinate proximity or map unsupported access/transition
schema to invented OSM rules. Implement a separately verified connector-based
adapter and licensed conflation policy before using Overture for navigation.

Saudi driving side is right-hand; explicit OSM direction/turn relations take
priority. This block does not infer legal turns from geometry, infer lanes,
claim statutory speed limits, or certify traffic-law compliance. Airport
and pilgrimage access, temporary security closures, time windows, special
taxi permits, seasonal restrictions, routes through border crossings and
pickup legality require additional authoritative data and policy. Taxi
profile v1 is conservative for through-routing, not universal taxi access.

## Topology and road policy
- Nodes are shared by original OSM ID, never snapped together by location.
  Each consecutive pair of OSM way refs forms zero, one or two directed
  edges; all original shape nodes remain. Distinct overpass nodes at the
  same/crossing location stay disconnected. Missing refs exclude an entire
  road; no synthetic shortcuts. Zero-length/self segments are skipped.
- Eligible classes: motorway/trunk/primary/secondary/tertiary and links,
  unclassified, residential, living_street and service. Unknown highway
  classes, pedestrian/cycle paths, area polygons, construction/proposed,
  impassable, fords, emergency access, driveways, drive-throughs and
  parking aisles are excluded. This is not a lane-level graph.
- Mode precedence: taxi, motorcar, motor_vehicle, vehicle, access; directional
  tags at each level override the same-level general tag. PSV prohibitions
  are conservatively considered before motorcar if no exact taxi rule.
  A PSV permission alone is not treated as taxi authorization.
  Private/destination/customers/delivery/unknown access is excluded from
  through-routing unless a more specific allowed tag applies.
- MAPS-17.1 records `osm-directed-access-tolls-v2` in the build receipt.
  For taxis, check exact taxi access before directional or general PSV
  prohibitions. Private cars ignore taxi and PSV rules. For tolls, use
  taxi, PSV, motorcar, motor_vehicle, vehicle, then the general flag, with
  directional overrides within each mode. Treat applicable conditional
  charges conservatively for toll avoidance. Rebuild affected graphs
  from the pinned source before activation. Old graphs retain their flags.
- Explicit one-way yes/no/-1 and mode overrides, implicit motorway and
  motorway_link and roundabout directions; unknown/reversible/alternating
  and relevant conditional/lane access or speed tags exclude the way
  pending policy. Barriers have conservative node exclusions; current
  implementation removes both adjacent segments, not just through-traversal.
- Road length uses ellipsoidal WGS84 metres, not Euclidean degrees.
  Per-direction simple numeric posted speed in km/h or mph is recorded;
  missing/conditional/complex speeds are not fabricated. The separate
  baseline is a conservative synthetic simulation value capped by any
  parsed posted speed. It is not a legal limit, measured traffic speed,
  or ETA.
- Arabic and English names, original name/ref, explicit directional lane
  counts (or total on one-way), surface, toll, bridge, tunnel and roundabout
  flags are retained if present. Complex lane-level permissions, vehicle
  dimensions, toll prices, traffic-signal phases, and conditional restrictions
  are not modeled as dynamic constraints. Unknown metadata remains unknown.

## Mapped turn restrictions
Supported: standard OSM node-via no/only left/right/straight/U-turn,
multi-from no_entry, multi-to no_exit, motor vehicle/taxi overrides,
and exact mode exceptions. Convert a node-via restriction into forbidden
incoming/outgoing directed-edge pairs. A same-way no/only U-turn targets
the reverse of the incoming segment, not every continuation. For an only
restriction whose destination is unavailable, all represented non-target
continuations are forbidden. Both adjacency and restrictions must be used
by the future edge-state route search. Multiple only rules are intersected
(conservative).

Unsupported/ambiguous relevant conditional, via-way, malformed or unknown
restrictions quarantine **known involved ways**; malformed node junctions
also quarantine involved ways. If a relevant unsupported restriction has
no identifiable way to quarantine, the build fails. Boundary-excluded or
incomplete source data is not a complete road network. Exclusion may
disconnect legal paths; per-category counts are exposed. Full via-way and
conditional evaluation with arrival time, vehicle permissions and local
rules is intentionally a later routing-policy enhancement, not silently
ignored. A missing relation in the upstream data cannot be detected solely
from this graph.

## Runtime / persistence
`RoadGraph::new(artifact)` validates source provenance, unique node and
directed-segment keys, indexes, geodesic length, finite speed values,
adjacent forbidden turns, counts, component sizes, and no orphan nodes.
The runtime uses petgraph adjacency, explicit forbidden-turn set, original
node lookup and bulk-loaded rstar segment envelopes. Weak components are
computed with petgraph UnionFind; weak connectivity does not prove a
direction/turn-reachable route.

Rust access: `artifact()`, `node_index(osm_id)`, `edge(edge_id)`,
`outgoing(node)`, `turn_allowed(incoming, outgoing)`,
`snap(coordinate, radius_m, limit)`. A spatial query accepts WGS84 in the
Saudi envelope, radius (0, 5000] metres, limit 1..100. R*-tree selects
intersecting envelopes; GeoRust projects the nearest point in a local
latitude-scaled planar approximation and WGS84 geodesic distance filters
and ranks candidates. Both valid directions remain separate. Sort by
distance then edge index. At >100,000 candidates fail instead of silently
returning a partial answer. This is local nearby-road search, **not**
lane-level localization or trace/heading-aware map matching. Projection
error increases on long segments; validate geometry/accuracy before use
for navigation. No external geocoding service.

Schema 1 graph envelope: SHA-256 of deterministic serialized graph content
and payload (profile, pinned map fingerprint, provenance, nodes, edges,
explicit forbidden turns, counts). Exact float round-trip enabled. Local
publish writes a same-directory temporary file, fsyncs, and no-clobber
publishes it. Load validates the logical checksum and topology. SHA-256
detects accidental edits, not hostile tampering; trusted operator storage
and signatures are deployment responsibilities. Graph IDs are deterministic
for one source and implementation, not globally stable across releases;
use provenance + OSM way/segment/direction for traceability.
Switching graph versions is a separate deployment step. Map catalog active
pointer does not silently change loaded graph. Persisting graph data uses
JSON for inspectable regional artifacts; national compact binary/index
partitioning and cross-region stitching require later performance work.
Default limits: 2M source nodes, 300k eligible roads and restriction
relations, 6M retained references, 3M edges, 1M forbidden turns, 2 GiB
serialized artifact. Rust callers can set BuildLimits. CLI uses defaults.
Memory includes raw source nodes, adjacency and spatial tree; split into
smaller extracts if limits are exceeded. No million-user or full-country
capacity promise.

## Operational safety
Use a verified local map release. Keep both source and graph metadata,
attributions, checksums and old artifacts. Never route against a partially
written artifact. Monitor excluded/missing/quarantined counts, connected
components, and compare with authoritative ground truth before release.
Do not infer national coverage from a bounding-box sample. No deployment
or private partner integration is performed by this delivery.
