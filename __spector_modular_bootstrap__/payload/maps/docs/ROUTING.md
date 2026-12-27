# Spector Maps — Block 04: Routing Engine

## Scope
`spector-routing` 0.4.0 is a native Rust library and trusted-operator CLI
for the immutable Block 03 Saudi taxi graph. It outputs an actual path through
the loaded OSM graph, not a straight-line route or a call to Google, OSRM,
Mapbox or any third-party routing service. It uses the existing Rust
`pathfinding` crate's A* implementation, GeoRust WGS84 distances, and the
Block 03 petgraph adjacency and R*-tree spatial lookup. Our code adapts
road/taxi policy and partial edges to those algorithms. No custom heap,
spatial index or shortest-path solver.

The engine is deliberately separate from authenticated HTTP/gRPC core
endpoints: an operator loads a trusted graph and passes typed requests.
Block 10 adds traffic-overlay route planning through the ETA REST surface (see ETA.md); this document describes the unchanged static routing CLI. Road closure overlays, general route gRPC and full map-matching remain later work. Do not expose the operator CLI or arbitrary
graph files on a public interface.

## Quick start (invented, repeatable offline road fixture)
From the repository root:
```sh
cargo run --locked -p spector-map-data -- --root data/maps sync examples/road-graph/manifest.json --activate
cargo run --locked -p spector-road-graph -- build --map-root data/maps --region saudi-synthetic --release v1 --dataset osm --output data/graphs/saudi-v1.json
cargo run --locked -p spector-routing -- route data/graphs/saudi-v1.json --request examples/routing/request.json
cargo run --locked -p spector-routing -- compare data/graphs/saudi-v1.json --request examples/routing/request.json
```
The graph publish is no-clobber; choose a new filename for a new build.
The CLI reads at most 64 KiB of request JSON, validates the graph checksum
and topology, and prints successful structured JSON to stdout. Errors
return nonzero and a diagnostic on stderr rather than a partial/straight-line
fallback. `compare` returns both static objectives and `same_road_path`.
The release Docker image contains all four operator/server binaries; use
a read-only mounted graph and request, override entrypoint to run the CLI.
This delivery configures CI and Docker but does not deploy to a server.

## Request contract
```json
{
  "origin":{"lon":46.6702,"lat":24.700},
  "destination":{"lon":46.6718,"lat":24.700},
  "options":{
    "objective":"fastest",
    "snap_radius_m":10.0,
    "snap_candidates":16,
    "avoid_tolls":false,
    "allow_immediate_u_turns":false
  }
}
```
Fields are WGS84 longitude/latitude, not (lat,lon) tuples. Default options:
fastest, 80 m snap radius, up to 16 retained directed candidates, tolls
permitted, immediate reversal disabled. Allowed bounds: radius (0, 500]
m, candidate limit 1..32. Reject nonfinite positions, invalid coordinates,
coordinates outside Block 03's Saudi operational envelope and unknown fields.

`Router::new(&RoadGraph)` computes the exact canonical graph fingerprint,
per-edge WGS84 cost metrics and maximum baseline speed once. Reuse this
immutable router across requests without rebuilding the graph. The graph
reference is immutable and its artifact is the single source of topology,
restrictions and speeds. `route(request)`, `compare(request)`, and operator
`route_with_limits(request, limits)` expose a transport-neutral Rust API.
This avoids copying the full graph per query. No network calls are made.
Each request has independent bounded state and does not mutate the graph.

## Search semantics
Ordinary node-state shortest paths can incorrectly allow a forbidden
turn after arriving on the wrong road. The search state is the incoming
directed edge (after traversing it), plus virtual start, selected origin
snap, destination snap and terminal states. Successors are generated lazily
through petgraph's outgoing adjacency and the graph's explicit
`turn_allowed(incoming,outgoing)`. The graph is not expanded into all
possible edge-pair transitions before routing. Destination candidates are
indexed by exact endpoint node, entering node, and directed edge to avoid
examining unrelated endpoints at every search state.

An origin in the interior of a directed road may traverse only the suffix
in that direction. A destination in the interior is reached by entering
its edge legally and traversing only the prefix. Direct traversal within
one segment requires increasing fraction. At an exact graph node,
a trip can start without a fictitious incoming edge or end without a
fictitious outbound turn. Zero-distance trips return a single snapped
coordinate and no segments. Same-coordinate grade-separated roads do not
become intersections. Snapping to a different existing road candidate
does not add invented connector geometry.

The conservative Saudi taxi profile of Block 03 remains in force:
one-way directions, imported taxi access, explicit mapped no/only
restrictions, barriers and quarantined roads. By default suppress exact
immediate reverse traversal of the same physical way/segment (not arbitrary
geometric turns). The operator can opt into mapped-turn-only reversal
semantics; explicit bans always take priority. This is a conservative
routing policy, not proof of statutory Saudi U-turn laws; it can exclude
legal reversals or a represented only-U-turn. Toll avoidance excludes
mapped toll edges from snap selection and traversal. Unmapped/incorrect
toll or legal restrictions are not detected by this mechanism.

## Optimisation and static time
- Shortest: integer millimetres of WGS84 segment length, rounded upwards.
- Fastest: integer milliseconds of length / Block 03 baseline speed,
  rounded upwards. Baseline speeds are conservative model values capped
  by supported explicitly mapped speed limits, not current traffic,
  statutory limits, or a calibrated arrival prediction.
- Endpoint selection penalty: 4 times offset distance for shortest;
  offset at a synthetic 5 km/h for fastest. This is a generalized
  non-driving preference penalty, NOT walking or driving ETA.
  This avoids preferring a remote snap simply because a graph route is
  shorter. The route result separately returns physical on-road length,
  baseline time, per-endpoint offsets and integer road/penalty/total score.

A* uses an admissible lower bound: WGS84 distance from the state position
to the requested destination minus maximum snap radius and a numerical
margin, floored at zero. The fastest heuristic divides by the maximum
baseline speed in the pinned graph. Each actual road cost rounds up and
the lower bound rounds down. Node heuristics are memoized within the query.
There are no negative costs. The reference Dijkstra algorithm in the same
library verifies objective scores on all ordered pairs of the synthetic
fixture's 18 nodes for both objectives (648 cases, including no-path cases).
This verifies search equivalence on that fixture, not legal or optimal
route quality on an incomplete real map.

Candidate discovery uses the existing R*-tree and local road projection
from Block 03. At most 100 candidates are requested from the graph;
toll filtering, exact-node deduplication and configurable 1..32 retention
follow. The result is optimal for the static objective **within the loaded
graph and retained snaps**, not globally optimal in the real road network.
If the nearest road is disconnected a nearby eligible candidate may be
selected; compare returned snapped positions/offsets before accepting a
pickup. The snap projection is local/approximate, not lane/heading-aware.
Full pickup-side map matching and geocoding belong to later blocks.

## Result contract
Schema 1: graph profile, exact graph canonical SHA-256, original map
release manifest fingerprint and ODbL attribution, cost model id,
requested coordinates, selected origin/destination snaps (directed
edge, fraction, WGS84 coordinate, offset), distance metres, static
baseline duration seconds, count of traversed segments without posted
speed, toll flag, directed segment list including original OSM way and
segment index/direction, fraction range, segment geometry and length,
baseline/posted speed, name/Arabic/English name, class/road ref,
bridge/tunnel/roundabout/toll flags; road-only ordered geometry of
WGS84 lon/lat objects, integer score units/road cost/snap penalty/total,
and search counters. Partial first/last distances are computed
ellipsoidally from actual snapped positions. Reconstruction validates
geometry continuity, total cost and all adjacent explicit turns.

Artifact-local edge IDs must never be used with a different graph SHA-256.
There are no fabricated maneuvers, phantom connectors, live traffic
predictions or turn-by-turn lane instructions. An objective comparison
may return the same road path; it does not fabricate K alternatives.
Multi-stop sequencing with preserved incoming-edge state, multiple
distinct K-shortest alternatives, map matching, and cross-graph
national routing have not been implemented in this block.

## Failures and budgets
Typed `RouteError`: invalid request, no snap (origin/destination),
spatial query failure, no route under retained candidates/policy,
search budget exhausted, output budget, graph fingerprint and internal
invariant failures. Do not interpret `NoRoute` as evidence that the
real world has no possible route; graph coverage and policies may exclude it.
No fallback to Google, direct line, unknown access, or fabricated costs.

Default per route: 250,000 expanded states, 2,000,000 examined candidate/
outgoing transitions (including rejected), 100,000 output segments.
Operator limits may be tightened or increased within hard caps of
1,000,000 states, 10,000,000 examinations and 100,000 segments. A*'s open
queue is bounded by generated successors; on a budget breach generation
stops and any eventual library result is discarded, not returned as an
apparently successful route. This is a deterministic work budget, not a
wall-time SLA or load-shedding policy. Spatial lookup also retains the
Block 03 spatial candidate examination cap. An HTTP service must add
separate deadline/cancellation, bounded concurrency, process memory
and request/output-size controls before production.

## Saudi data validation
See docs/ROAD_GRAPH_VALIDATION.md for four reproducible OSM input
bounding boxes, source digests and incomplete-data caveats. The operator
can rebuild each exact graph and use the corresponding requests in
examples/routing/real-requests/. These requests refer to actual nodes
of the tested source snapshots (OSM ways can extend beyond the query box).
They are not trip recommendations or nation-wide navigation. No raw
real-world map or derived real-world graph is included in the ZIP.
Respect OpenStreetMap attribution and ODbL obligations when distributing
maps, derived graph data and route products.
