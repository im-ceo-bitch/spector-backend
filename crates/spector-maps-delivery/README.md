# MAPS-17 · Regional vector map delivery

The PMTiles builder requires the same source, graph SHA and regional policy as the gazetteer. The graph envelope bounds visual geometry. The service polygon separately limits search, snapping and taxi pickup. A visible feature on a border does not establish routability.

Legacy packs retain the original schema and four style links. A regional PMTiles pack has manifest schema 2, profile `regional-vector-basemap-v2` and an embedded `region_policy`. The current-map response contains a `styles` object keyed by declared locale. Each entry holds `day` and `night` URLs. Read these links from the serving origin. Its style paths include the immutable archive version and locale, for example `/maps/{version}/style-uz-Latn-dark.json`. Unknown styles return HTTP 404.

Vector tiles retain the source fields `name`, `name_ar` and `name_en`. Additional declared names use `name_<locale>`. Buildings omit private labels. Road membership is marked with either `taxi_graph_member` or `motorcar_graph_member`, selected by the access model. Neither field grants stopping permission. The archive audit checks the permitted property keys and counts label codepoints.

## Glyphs and sprites

The asset manifest retains `font_stack` and a `files` map of relative filenames to SHA-256 digests. Asset schema 1 retains mandatory Arabic ranges. Schema 2 requires the four sprite files and the 0–255 glyph range at open. When loading the router, additional file ranges are required according to the declared languages.

| Locale | Additional minimum glyph ranges |
| --- | --- |
| Arabic or legacy serving profile | 1536–1791 and 65024–65279 |
| Russian or an explicit Cyrl script | 1024–1279 |
| Uzbek Latin | 512–767 |

Range-file presence and hashes do not establish glyph coverage. Before publication, compare the archive audit codepoints against decoded glyphs and review labels on the target device. Supported glyph archives currently use BMP ranges. Without local assets or an explicitly configured external glyph URL the server advertises labels as unavailable.

Run `cargo test --locked -p spector-maps-delivery` at the workspace root. The tests verify actual MVT decoding, multilingual styles, access-profile field separation, asset requirements, mixed release rejection and legacy compatibility on isolated fixtures.
