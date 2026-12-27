# Block 06 validation record

Validation date: 2026-12-22. Rust/Cargo 1.100.1. The supplied synthetic map files
are invented OSM-format fixtures, not real landmarks or validated curb zones.

## Automated checks

- Workspace: 42 passing tests, zero failing tests (31 from earlier stages,
  11 new including the normalization unit test). Two prior PostgreSQL tests
  remain ignored locally because no disposable DB was available; the existing
  CI job provisions one.
- Arabic diacritics/tatweel/alef and Persian/Arabic digits, Latin accents,
  source labels preserved, English prefix and Damerau one-edit matching,
  numeric token exactness, disabling fuzzy, categories, hard geographic
  filter before text shortlist (including over 256 similar matches).
- Fragmented multipolygon with an interior hole, labeled relation, named
  graph-road anchor, rejection of incomplete geometry, reverse distance
  ordering, actual nearest road, empty/invalid input and unsnappable region.
- Pickup evidence priority, exclusion of mapped no-stopping/private roads,
  rejection of private entrances/aircraft gates, approximate fallback and
  no candidate when all nearby roads are excluded. Block 03 pre-excludes
  a mapped driveway; a separate taxi-drivable but private service way
  is excluded by Block 06. Driver approach checked with Block 05 matrices,
  including no-origin-snap result.
- Gazetteer checksum round trip, atomic no-clobber publication, wrong graph
  pairing rejected, tamper rejection, graph and gazetteer identity in results.
- Rustfmt, workspace Clippy with warnings denied, Cargo Deny (advisories,
  bans, licenses, sources). No advisory suppressions or new license allowances.
- Synthetic build/search/reverse/pickup operator CLI smoke: 17 indexed places,
  three mapped pickup evidence nodes, two excluded pickup graph ways, one
  incomplete geometry skipped; expected hotel search/reverse matched and
  mapped taxi stand approach matched the intended physical road segment.

## Actual regional OSM data

Opened the existing verified catalog/road-graph samples from Block 03;
used the same map release/manifest as the graph. Jeddah's old airport extract
lacked an inner member of terminal relation 20056128, so it was **not** given
an invented point. For the validation, fetched the complete relation from
the OpenStreetMap API (`https://api.openstreetmap.org/api/0.6/relation/20056128/full`),
converted the returned source to PBF, checksum-verified both PBF inputs as a
separate release (`osm-verification-complete`), and rebuilt its graph.
OpenStreetMap contributors, ODbL-1.0. The external extracts are not bundled
in the source archive.

| Region fragment | Indexed objects | Mapped pickup-evidence nodes | Missing/invalid geometry |
|---|---:|---:|---:|
| Riyadh | 286 | 0 | 0 |
| Makkah | 184 | 47 | 7 |
| Madinah | 299 | 0 | 7 |
| Jeddah airport (completed terminal relation) | 4 | 0 | 0 |
| Total | 773 | 47 | 14 |

Eight known source-object lookup scenarios (seven distinct OSM objects)
matched, then independently queried the returned point with the R*-tree
reverse API, and generated candidate pickup points. Exact IDs came from
the source extracts; all selected candidate offsets were within 200 m and
marked as requiring local confirmation.

| Region | Search query | Expected OSM ID | Geometry | Nearby results | Pickup suggestions |
|---|---|---|---|---:|---:|
| Riyadh | Al Thager Park | way:53193797 | area interior | 6 | 5 |
| Riyadh | مسجد إبراهيم الزيد | way:1300474444 | area interior | 20 | 5 |
| Makkah | Hotel Pullmann ZamZam Makkah | node:5077417300 | mapped point | 20 | 1 |
| Makkah | فندق إيلاف كندة | node:5434306441 | mapped point | 20 | 5 |
| Madinah | Huda Taiba Hotel | node:3808068056 | mapped point | 20 | 5 |
| Madinah | فندق نسك المدينة | node:3808072459 | mapped point | 20 | 5 |
| Jeddah | Terminal 1 | relation:20056128 | area interior | 1 | 4 |
| Jeddah | صالة ١ | relation:20056128 | area interior | 1 | 4 |

These are small fragments, **not** nationwide POI coverage, an independently
surveyed accuracy metric, legal pickup zones or approved airport curb stops.
All 47 mapped evidence nodes in Makkah include entrances, not necessarily taxi
ranks; the other samples lack suitable evidence nodes. Four Terminal 1 road
suggestions are inferred candidates, not four approved pickup zones. 14
incomplete/invalid geometries were deliberately excluded; other unsupported
source features were not counted as candidates.

Reproduce on separately acquired pinned catalog snapshots and graph artifacts:
```sh
cargo run --locked -p spector-geocoding --example verify_regions -- data/maps data/graphs
```
The graph directory must include `riyadh.json`, `makkah.json`,
`madinah.json` and `jeddah.json` for the specified regional samples.
The Jeddah graph must contain the completed terminal relation's map release.
The example retrieves the map release from each graph's source contract.

## Scope not validated

No independent field survey, national address register, real-time Hajj
restrictions, approved curb-side points, routing of passengers on foot,
municipal/airport/government integration, full national index build or
concurrent production load benchmark. No release/Docker build or production
deployment executed locally. CI runs the release build and configured
integration checks. Static driver approach time is not live ETA.
