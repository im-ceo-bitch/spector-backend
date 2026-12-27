# MAPS-02 — Spector Saudi Geo Data Fusion Engine
2026-12-26 · cumulative over MAPS-01 · Riyadh/RUH pilot.

## Purpose
Private, offline operator-side identity and conflict layer in the existing Rust
spector-map-data crate. It never changes the redb catalog, the road graph,
existing APIs, deployment or iOS. Downstream search can consume the identity
mapping later; no claim of active geocoding or UI integration in this block.

## Reproduce from MAPS-01
Import the existing Riyadh/RUH source bundle following
MAPS_01_SAUDI_FOUNDATION.md if the pinned release does not exist. No activation
is required. Use a private local data folder, not Git.

    cargo test --locked -p spector-map-data
    cargo clippy --locked -p spector-map-data --all-targets -- -D warnings
    cargo build --locked --release -p spector-map-data
    mkdir -p data/fusion/sa-riyadh-ruh
    target/release/spector-map-data --root data/maps fuse sa-riyadh-ruh --release 2026-12-24-map01 --output data/fusion/sa-riyadh-ruh/fusion-v1.json > data/fusion/sa-riyadh-ruh/fusion-v1-report.json
    python3 scripts/maps-fusion-verify.py data/fusion/sa-riyadh-ruh/fusion-v1.json data/fusion/sa-riyadh-ruh/fusion-v1-report.json --audit docs/maps-01-evidence/audit.json

Python verifier requires 3.11+; Rust uses the existing repository toolchain.
Build standalone map-data for MAPS-01 digest comparison; serde_json feature
unification in broader builds may affect float parsing/digest. The receipt is
not a signature; compare artifact SHA-256 to trusted evidence. Output must not
exist. Temporary file is synced and published without replacement; source
catalog is read-only. If directory fsync fails after publication, inspect
outcome. Choose a fresh output path for a new computation.

## Algorithm v1
- Each candidate retains dataset/kind/native ID/version. Canonical source
  identity is SHA-256 of a framed JSON tuple (provider, kind, native ID),
  independent of regional dataset and upstream version. Duplicate candidate
  IDs across input namespaces fail closed.
- OSM semantic POI nodes and valid simple closed named POI/building ways:
  original node references resolved, geo validates rings and performs local
  point-in-polygon containment. Named areas generate review evidence only,
  never automatic pickup coordinates. Multipolygon relations, compound buildings
  and unnamed footprints are not spatially fused.
- Overture places points, including unnamed ones, remain independently
  addressable. Other themes stay separate. The prior bundle contains only the
  CDLA-filtered place subset.
- rstar spatial index: earth-centred 3D coordinates in metres, exact spherical
  distance within 100 m. Separate envelope index with checked area containment.
- Unicode NFKC, case, Arabic vowel marks, tatweel, selected alef forms and
  Arabic/Persian digits; explicit AR/EN aliases. Generic/short names are not
  positive evidence. Preserve distinct taa marbuta/haa, digits and Latin
  accents. No automatic transliteration or invented translations.
- Explicit taxi-relevant category crosswalk in fusion/category.rs. Unknown and
  conflicting categories cannot auto-link. strsim fuzzy comparison review-only
  for long names with equal digit sequences.
- Automatic linkage only with matching normalized name, compatible mapped
  category, point distance <=35 m, acceptable OSM lifecycle tags, Overture
  confidence >=0.70 and status open/operating/unspecified, and exactly one
  evidence edge on both sides. Fuzzy candidates <=50 m, exact candidates up to
  100 m and area candidates can all block a link. Thresholds are engineering
  heuristics, not calibrated confidence probabilities. OSM identity is the
  anchor; both source IDs/attributes retained. No attribute overwrite.
- Same-source duplicate review: exact normalized full house + street +
  five-digit postcode and optional unit/door/floor/other address fields;
  exact simple closed building node rings invariant to cyclic start/winding.
  Review-only. Shared addresses can legitimately have multiple occupants.
  No geometry, topology or address record deleted.
- Deterministic ordered source scan and decisions. Fusion version ID pins
  algorithm, region, release, manifest and normalized digest; receipt records
  exact artifact bytes and SHA-256.

## Integration contract
Artifact fields: report, entities, decisions, duplicate_reviews.
Entities: one row per eligible place source, canonical_id, source, optional
mapped category, resolution (linked_anchor, linked_alias, unlinked,
unlinked_review). Preserve source keys for durable external references.
Previously unlinked Overture aliases may change canonical ID on linking, or
split on later source corrections; cross-release lineage reconciliation is
future MAPS-11 work. Decisions retain candidate pairs, name/category evidence,
rounded point distance (if applicable), containment, decision/reason.
Duplicate reviews contain same-source address/building groups only. No raw
business names, contacts, addresses or coordinates duplicated into this
overlay: readers resolve them from the pinned source with attribution.

Layer policies:
- Roads: OSM node/way/relation topology untouched. Future Overture
  transportation remains independent and never overrides access law or
  connectors without validation. No actual transportation diff was possible.
- Search: alias relations, unlinked sources and conflict evidence; MAPS-05
  consumes these and measures accuracy against independent AR/EN corpus.
- Display: original geometry and source-specific attribution; MAPS-04 owns
  tiles/styles. Do not derive ride pickup coordinates from containment.

## Resource safeguards
200,000 candidate features per provider; 512 spatial envelope candidates per
query; 200,000 evidence pairs; 5 million spatial comparisons; 2 million
candidate polygon vertices; 4,096 nodes per polygon; 64 MiB normalized name
bytes; 350,000 duplicate index entries. Data-structure/work limits are not
a hard RSS cap. Fail closed on limits; partition using pinned regional shards
and reconcile cross-boundary candidate neighborhoods before national release.
Avoid heavy parallel workloads on the 8 GB Mac.

## License and production boundary
Private combined identity overlay, no assertion of unrestricted redistribution.
OSM source remains ODbL 1.0; Overture pilot is explicitly CDLA-Permissive-2.0
filtered. Retain provenance and upstream notices, review derivative/collective
database and distribution obligations before external publication. No third-
party APIs, new services, paid Cloudflare products or credentials. Actual Mac
performance unmeasured. Production activation is not part of this block.

## Remaining acceptance gaps
No Overture buildings, addresses or transportation were present in the input:
cross-provider building/address conflation, transportation candidate diff,
multipolygon matching and full national coverage remain unverified/not
implemented. Duplicate review covers only exact structured addresses and
exact node-ring signatures, not exhaustive geometric/address deduplication.
No manually labelled independent identity corpus, so precision/recall are not
asserted. Working audited regional fusion baseline, not complete national
fusion acceptance or Yandex-quality certification. MAPS-03 owns actual routing
graph/legality validation.
