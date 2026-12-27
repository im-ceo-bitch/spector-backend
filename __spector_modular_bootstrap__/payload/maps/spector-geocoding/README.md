# MAPS-17 · Regional geocoding

The same builder consumes the selected catalog snapshot and road graph. It derives its regional policy from the graph. Do not choose a second policy when building a gazetteer.

* Legacy graph schema 1 produces the original Saudi schema 1 gazetteer. Empty localized dictionaries and the absent policy are omitted during serialization.
* Regional graph schema 2 produces a schema 2 gazetteer with profile `regional-geocoding-pickup-v2`. Standalone validation checks the policy, source region, service polygon, label keys, sizes and control characters. Engine startup additionally verifies exact policy equality, graph checksum and source provenance.
* The optional Overture search overlay and taxi access layer remain separate files pinned to the graph and gazetteer hashes. A graph or policy change requires rebuilding its dependent layers. Overture entries cannot supply pickup evidence.
* Taxi pickup and the access builder require a taxi graph. A motorcar graph supports reverse lookup and search without marking taxi-stand features as pickup evidence. A pickup suggestion never certifies permission to stop or street-side access.

## Signed service bounds

The V2 origin calls `Engine::with_service_bounds([west, south, east, north])` during activation. This restricts the serving rectangle in addition to the graph policy. Search filters both OSM and Overture records before ranking the shortlist. Nearby lookup, reverse geocoding and taxi pickup exclude points outside the rectangle. A nearby road can be absent if no in-bounds snap is available among the bounded candidates. The overlay, access and gazetteer source checksums remain intact. The legacy CLI does not apply this additional rectangle.

## Languages

The optional JSON field `language` in search and reverse requests selects a declared locale. When omitted, schema 1 uses English and schema 2 uses the first locale in the policy. The value `native` requests the original name. Unsupported languages fail validation. Additional canonical locale keys work without a new enum variant. The legacy aliases `uz`, `uz_latn`, `uz_cyrl` resolve to the Uzbek scripts.

OSM `name:<locale>` and Overture common names can supply `names_by_locale`. The existing `name`, `name_ar` and `name_en` fields remain available. For `uz-Latn` an unqualified `name:uz` is a secondary source. The engine indexes sourced strings and normalizes apostrophe variants for search. It does not invent translations. Generic category terms are currently available for Arabic, English, Russian and Uzbek. The weak Arabic/Latin matching heuristic is enabled only for a profile containing Arabic or the legacy profile.

Example input for a package declaring `uz-Latn` and `ru` follows.

```json
{"query":"аэропорт","language":"uz-Latn","limit":5}
```

## Checks

Run `cargo test --locked -p spector-geocoding` at the workspace root. The regional integration tests reuse test-only OSM fixtures. They check foreign coordinates, a service-coverage hole, policy mismatches, private-car exclusion, additional labels and legacy round trips. These tests provide no field-quality measurement.
