# Spector Backend Master Plan 1.0

The approved sequence is:
01 Core Architecture — delivered
02 Map Data Engine — delivered (import, catalog, quality reporting)
03 Geospatial & Road Graph Engine — regional graph builder and spatial lookup delivered
04 Routing Engine — static turn-aware route search delivered
05 Route Matrix Engine — bounded directed rectangular matrices delivered
06 Geocoding & Pickup Intelligence — regional bilingual search, nearby lookup and conservative pickup candidates delivered
07 Maps Delivery Engine — regional vector tiles, immutable archive, read-only HTTP map origin delivered
08 Location & Telemetry Engine — durable GPS ingestion, quality classification, vehicle location/history and nearby search delivered
09 Traffic Intelligence Engine — conservative directional probe aggregation, graph-pinned rolling snapshots and authenticated edge-cost reads delivered
10 ETA Engine — directional traffic-aware route selection, bounded point-to-point and GPS-to-pickup plus passenger journey estimates delivered
11 Hybrid Fleet Engine — durable hybrid registry, exclusive expiring sessions and authenticated GPS-qualified supply candidates delivered
12 Trip Lifecycle Engine — deterministic state machine, atomic supply claims, idempotent commands and journal
13 Dispatch Engine — traffic-aware route-pair ranking, atomic idempotent dispatch, bounded fallback, pure optimal batch matching
14 Pricing & Fare Engine
15 Demand Intelligence Engine
16 Airport & Regional Mobility
17 Enterprise Integration
18 Simulation & Sandbox
19 Benchmark & Performance
20 Production, Security & Commercial Release

No future-block stubs are masquerading as completed functionality. New crates
are introduced when their real implementation begins. Maintain a single Cargo
workspace, versioned contracts and incremental integration tests. The console
is a separate repository. Maps data is versioned outside Git, with provenance.

Block 02 entry conditions: core builds, unit and real PostgreSQL tests pass,
both public transports run, CI is configured, archive is verified. Later map
imports will initially target Saudi Arabia and use open sources; actual map
quality, closures, traffic, pickup points and business gains require validation.

Commercial priority: complete 13 Dispatch and 14 Pricing, then prioritize 18 Sandbox and 19 Benchmark for the Saudi operator demonstration. Preserve other roadmap numbers; remaining functionality is not claimed delivered.
