# MAPS-05 — Saudi Search & Address Intelligence

## Architecture and backward compatibility
Rust/Tantivy 0.27 + R*-tree (rstar 0.12), existing graph, gazetteer and map catalog. No new runtime crate, paid geocoder or cloud compute dependency. Existing MAPS-01–04 immutable graph/gazetteer hashes and PMTiles stay unchanged. The search schema is additive on the wire (schema_version 1, search_version saudi-search-v2); older passenger clients ignore new fields. Rust SearchRequest initializers in the repository include the new optional structured_address field.

- Normalize Arabic letters, diacritics, Persian/Arabic digits, English accents and case without rewriting source display labels.
- Separate Tantivy fields for observed names, aliases, address components and category synonyms, whole name exact/prefix, cross-script retrieval, and exact numeric fields. Exact term/prefix and bounded edit-distance fuzzy retrieval; fuzzy=false disables edit-distance and approximate cross-script matching, but retains bounded last-token prefix. Weak cross-script keys handle some Latin/Arabic spellings and split words; not a verified transliteration dictionary. Results may collide. No numeric fuzzy/prefix for numbers. Structured address components match exact normalized source fields; no arbitrary road-to-building interpolation.
- Category-only nearby: empty query only with category + near + bounded radius, sorted by distance. Radius and category filters apply before collection; optional near without radius is soft ranking. Limit 1..50, 256 text shortlist, bounded query length, token count, radius and spatial candidate budget. Returned count is a shortlist count, not an exact global hit count.
- Match kind, deterministic relevance rank, heuristic ambiguity, per-place provenance and address_verified=false. Rank is not a calibrated probability. Reverse is an ordered list of nearby mapped objects, not a certified postal address. Current mobile API projects nearest label as a nearby reference.
- Shared MAPS-04 Overture selection policy moved to geocoding and re-exported by map delivery. The independently licensed CDLA layer uses the same actual fusion SHA and pilot bounds as the visualization, excludes linked/review records and accepts only selected source classes, confidence threshold and license-qualified source data. No contacts, new address fields, entrance/curb claims or pickup evidence. Search and reverse can include overlay POIs; pickup sees only the original gazetteer. Overlay optional; refuses mismatched graph/gazetteer/catalog/fusion/coverage pins. The server also checks exact visual pack fusion and bounds. Rollback by removing both overlay settings; prior map release remains valid. No production runtime permission changes.

## Saudi address semantics
Official SPL describes six components: building number, street, secondary number, district, postcode, city, and a short address of four letters + four digits (https://splonline.com.sa/en/national-address-1/ and https://splonline.com.sa/en/door-step/). MAPS-05 indexes only observed OSM address tags; it intentionally does not reinterpret unit or postcode as a secondary number. Short-address format detection returns official_short_address_unavailable and no speculative point. Real official lookup requires a future authorized SPL adapter and data-sharing agreement; no credentials, endpoint authorization or official registry coverage was provided. Do not market this as official SPL validation.

Examples (authenticated POST /v1/mobile/search):
```json
{"query":"مطار الملك خالد الدولي","language":"ar","limit":10}
```
```json
{"query":"","category":"hospital","near":{"lon":46.70,"lat":24.72},"radius_m":2500,"limit":10}
```
Structured address example uses deliberately synthetic values (not an asserted real address):
```json
{"query":"","structured_address":{"building_number":"1234","street":"Synthetic Main","postcode":"12345"},"language":"en","limit":10}
```
A missing or nonmatching structured component produces no result. Unknown codes do not produce invented pins.

## Deployment (Cloudflare + local MacBook)
Apply the cumulative backend ZIP at repo root using the existing Apply workflow. It intentionally protects .github/workflows; the separately delivered deploy-spector-backend.yml must be replaced manually if using the new search overlay/assets with the existing launch agent. The new YAML permits both pairs of pinned local asset/overlay settings, checks paths/hashes, and uses a bounded 240s readiness wait for the mobile service. No new secrets, no new Cloudflare resources or paid services. The Cloudflare Tunnel remains the transport; never edge-cache authenticated search/reverse/pickup responses. The prepared regional data pack stays outside Git. Keep the prior map package, graph and gazetteer together.

Unpack the separate MAPS05 search package to a local read-only folder. Add these strings to the existing private runtime.json (retain all previously working settings):
```json
{
  "SPECTOR_MOBILE_SEARCH_OVERLAY_PATH": "/absolute/map05-package/riyadh-search-overlay.json",
  "SPECTOR_MOBILE_SEARCH_OVERLAY_SHA256": "16c12aa136fa2306990e70a5afa005ac27b4573a17975c6c92484659b5056e3a"
}
```
Map asset settings introduced in MAPS04 also need the existing matching paths and pins. Do not commit runtime.json or credentials. Start with one Riyadh region, one process and existing CPU permits. Current in-memory index builds once at startup. Linux debug startup and RSS are recorded in the validation report; physical MacBook under combined DB/ETA/server load still requires measurement. If the service is unavailable, remove both optional overlay settings and restart; do not change map/graph fingerprints. Apply iOS cumulative MAPS04–05 patch separately to kepler-spector. iOS requests up to 50 results and validates graph/gazetteer when supplied, then limits to its map release extent. It labels nearby/approximate references and handles short-code unavailability. This is a source update, not a verified TestFlight build.

## Reproduction
```sh
cargo build --locked --release -p spector-geocoding --bin spector-geocoding
target/release/spector-geocoding build-overlay --map-root /path/to/catalog \
  --region sa-riyadh-ruh --release 2026-12-24-map01 \
  --gazetteer /data/riyadh-gazetteer.json --fusion /data/fusion.json \
  --fusion-sha256 cdce9cb7752efeb97373d8479c70d1dcafdf1b0c4d22fd896d8ce73ed543c07d \
  --bounds 46.45 24.45 47.05 25.05 --output /data/new-search-overlay.json
cargo run --locked --release -p spector-geocoding --example maps05_eval -- \
  /data/riyadh-road-graph.zst /data/riyadh-gazetteer.json \
  /data/map05-package/cases.json /data/riyadh-search-overlay.json \
  16c12aa136fa2306990e70a5afa005ac27b4573a17975c6c92484659b5056e3a
```
The release-mode output latency will differ from the recorded debug-mode run. Benchmark source-derived cases may include multiple physically distinct results; no independent truth validation. No nationwide coverage assertion. See MAPS_05_VALIDATION.md.
