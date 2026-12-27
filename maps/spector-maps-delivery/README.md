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

## MAPS-17.1 delivery and acceptance

- Legacy style URLs still work and return `Cache-Control: no-store`. On the first deployment evict any previous cached aliases or allow their former 300 s TTL to expire. The public map origin also publishes `pinned_styles[locale][day|night]` with a SHA-256 of the actual style bytes in the path. Changing the sprite, glyph stack, public origin, theme or layer recipe changes this pin. A stale pin yields HTTP 404, so a client can rediscover the release. Existing authenticated Maps V2 responses remain private. The legacy current-map alias is not exposed there.
- Newly built PMTiles carry optional `bridge`, `tunnel` and numeric `layer` fields on roads. The style draws all passes in each level before the next, ordered from low to high. The display policy recognizes signed integer levels −10 to 10. An explicit level including zero takes precedence. Without a supported level an observed bridge draws at +1, a tunnel at −1, conflicting or missing flags at 0. Unrecognized tags stay absent. Tunnels have reduced opacity. This is a rendering convention only. Legacy packs without road levels retain their original geometry and require a new independently pinned export to display road levels.
- Rebuild glyph assets in a **new** directory with licensed local fonts and bind their new digest before promotion. Do not replace a pinned file in place. A full source scan is conservative. The optional `--display-labels` narrows the check to candidate labels per locale using style zoom and name fallback. Neither mode proves Arabic or Bengali shaping, readable labels or correct drawing on the phone.

From the repository root set `BIN` to the delivery executable and use actual archive, digest and approved font paths. For the December Riyadh release the approved fallback used for the local test was Noto Sans Bengali Regular (OFL 1.1, SHA-256 `9bb35b3547829ecc42041b6017e87fd4c5f1da1edcd00f59171777050f346018`). Keep font licenses alongside each region release. These scripts do not download fonts.

```sh
"$BIN" audit --archive "$ARCHIVE" --sha256 "$MAP_SHA" > audit.json
"$BIN" audit --archive "$ARCHIVE" --sha256 "$MAP_SHA" --display-labels > labels.json
python3 maps/scripts/maps-cartography-assets.py --font "$LATIN" --font "$ARABIC" \
  --font "$BENGALI" --audit audit.json --output "$NEW_ASSETS" > assets-report.json
python3 maps/scripts/maps-cartography-verify.py --assets-only --assets "$NEW_ASSETS" \
  --audit labels.json --output "$REPORT"
python3 maps/scripts/maps-cartography-coverage-test.py
```

The offline gate rejects missing drawable glyphs. Variation selectors and format controls are reported separately. Combining marks must have ink. The existing HTTP comparison mode still records historical missing characters for regression. Include `--strict-glyphs` to enforce the coverage gate during a new Riyadh HTTP release check. Test day and night styles at the interchange, label shaping, fallback and cache rotation on a physical device before field use.
