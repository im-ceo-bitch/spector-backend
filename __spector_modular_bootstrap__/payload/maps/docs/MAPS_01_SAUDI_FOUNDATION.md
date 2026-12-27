# Spector Maps / MAPS-01 — Saudi Geospatial Foundation
Date: 2026-12-25. Extends the original spector-map-data crate in the existing
Rust workspace. No new backend, runtime platform, database, API key, or iOS
changes. MAPS-02 owns cross-source conflation; MAPS-03 owns routing validation.
This stage publishes an **operator-side source candidate**, not a navigation SLA.

## What to install (one-time, not in the runtime)
- Existing Rust 1.100.1 toolchain and locked Cargo dependencies.
- Python 3.11+ (the operator orchestration is standard library only).
- Osmium Tool (e.g. Homebrew `brew install osmium-tool`); tested 1.18.0.
  Only required for fresh OSM preparation, not prebuilt bundle import.
  Use an available package from its official distribution. The default sparse
  packer requires pyosmium 4.4.0 in the operator environment. No C++ road engine
  is linked into Spector: Osmium/pyosmium are offline data preparation tools.
- For fresh Overture extraction, Python virtualenv with DuckDB 2.0.1 and its
  signed, platform-matching httpfs/spatial extensions (prepare extensions once
  from the official DuckDB repository). No requirements for DuckDB on the
  server or phone. If a signed extension cannot be installed, do not disable
  TLS verification; provide an authorized regional GeoParquet extract instead.

```sh
cargo build --locked --release -p spector-map-data
cargo test --locked -p spector-map-data
cargo clippy --locked -p spector-map-data --all-targets -- -D warnings
python3 scripts/maps-region-test.py
```

## First option — use the prebuilt regional source bundle
The supplied source-data bundle is spector-maps-riyadh-ruh-data-2026-12-24.zip (separate ZIP).
Extract it **under data/** or another private local directory, never into Git
source root. A regional bundle contains manifest.json, provenance.json,
sources/{region.osm.pbf,overture-*.parquet}, preparation logs and notices.
Verify every source with the Rust catalog; retain the raw bundle for rebuild.
The candidate catalog is immutable, local and is not activated by default.

```sh
python3 scripts/maps-region.py build \
  --bundle data/maps-source/riyadh-ruh \
  --root data/maps --report-dir data/maps-reports/riyadh-build-1
```

Repeat with a new report directory for idempotency. To activate a validated map
catalog version, explicitly add --activate. This does **not** switch graph,
search, tiles, server runtime, mobile config or production traffic; those need
separate artifact gates in the next blocks. OSM-only activation requires
--allow-osm-only as well. Existing catalog rollback command is unchanged.

## Second option — reproduce source extraction
The example profile pins actual public Geofabrik GCC source bytes from
2026-12-24 (not a moving latest URL), snapshot timestamp, SHA-256 and regional
bounding rectangle W 46.45 S 24.45 E 47.05 N 25.05. This is an engineering
envelope around Riyadh and RUH, not a municipal boundary and not a promise of
complete coverage. For each new date create a new profile and use independently
verified exact source bytes, metadata, checksum and attribution. Never edit a
published manifest to point at new bytes. Download on Mac only if desired.

```sh
python3 scripts/maps-region.py fetch-osm \
  --profile examples/maps-foundation/riyadh-ruh.json \
  --output data/maps-source/gcc-261224.osm.pbf

# Optional Overture extractor: install locked tool in virtual environment.
python3 -m venv data/maps-tools
data/maps-tools/bin/python -m pip install duckdb==2.0.1 osmium==4.4.0
data/maps-tools/bin/python -c "import duckdb; c=duckdb.connect(); c.execute('INSTALL httpfs; INSTALL spatial')"
data/maps-tools/bin/python scripts/maps-region.py extract-overture \
  --profile examples/maps-foundation/riyadh-ruh.json \
  --release 2026-12-16.0 --output-dir data/maps-source/places-cdla

data/maps-tools/bin/python scripts/maps-region.py prepare \
  --profile examples/maps-foundation/riyadh-ruh.json \
  --release 2026-12-24-map01 \
  --osm-file data/maps-source/gcc-261224.osm.pbf \
  --overture-spec data/maps-source/places-cdla/spec.json \
  --bundle data/maps-source/riyadh-ruh
```

Source extractor uses exact Overture release (not latest), bbox filter, source
license filter, two DuckDB threads, 1 GB engine memory limit, 2 GB spill limit,
GeoParquet WKB and TLS certificate verification. It includes only records whose
every listed source explicitly declares CDLA-Permissive-2.0. Apache-2.0, CC0
and unknown/mixed records are deliberately excluded rather than mislabeled.
The Overture original catalog is still multi-licensed and not all POIs are
included. Preserve per-record source metadata. For other Overture themes the
existing Rust importer continues to accept reviewed local GeoParquet shards.
A manually supplied spec is an array of entries with dataset, theme,
upstream_release, license, attribution, source_url, file, bytes, sha256, plus
optional extraction provenance. Same transport dataset ID for connector and
segment shards; preserve exact source semantics. Do not assert record license
rights solely from the manifest. Only places was automatically extracted and
tested here, not buildings/addresses/transportation.

## Sparse selection and resource control
Standard Osmium complete_ways and smart extraction use bitsets indexed by high
global OSM IDs. Both exceeded the 3 GiB process-group sampled RSS budget in the
Linux test with the GCC input. Default **sparse** strategy uses the existing
osmpbf Rust decoder, bounded sets of upstream IDs, ordered node/way/relation
scan, a second pass to finish selected restriction ways and node references,
then streaming pyosmium IdFilter/SimpleWriter solely to encode selected objects
into PBF. Osmium getid also exceeded the RSS budget in this test and is not the
default packer. No ID renumbering.
A selected way retains all its node references; directly relevant restriction
way/node references are included. Nonrestriction relations may be incomplete,
including multipolygon and administrative relations at region boundaries.
Ways crossing the rectangle without a vertex inside are not guaranteed to be
selected. The next graph block must check coverage and unresolved restrictions.
Do not silently treat the extract as a complete topology or clip coordinates.
Optional --strategy complete_ways/smart are kept for better-provisioned hosts.

Default operator budget: 3 GiB sampled child group RSS, 12 GiB minimum free disk,
2-hour step deadline, one job per output/catalog directory, up to 4 million IDs
per set, 2 decoder-related worker threads where supported. RSS sampling with ps
works on Linux and macOS but is a watchdog, not a hard kernel RSS cap. Short
spikes can be missed; default Mac memory behavior must still be measured.
Disk reserve is monitored, not a quota. Choose one region per build; do not run
parallel extraction alongside iOS builds and production services on an 8 GB Mac.
Resource limits, nonempty data, exact selection/encoding counts and Rust catalog
way/restriction reference checks fail closed.

## Evidence, integrity and acceptance
- Rust catalog manifest validates exact local input bytes, SHA-256, provider and
  source licenses. Atomic publication of immutable release, explicit activation.
- `spector-map-data --root data/maps audit sa-riyadh-ruh --release 2026-12-24-map01 --bbox 46.45,24.45,47.05,25.05`
  inventories normalized records in sorted key order. Digest is SHA-256 over
  domain tag and length-framed serialized records, excludes release creation
  wall clock and database page layout. Different input bytes/builds may have
  different manifests even if normalized content matches.
- Report distinguishes raw input counts, unique normalized records, OSM node/
  way/relation counts, highway ways, selected restrictions, unresolved selected
  restriction references, entrance nodes, explicit AR/EN names, address-tagged
  features, and geometry envelope intersection per dataset. Ways lack direct
  geometry in the catalog by design; OSM node coords only. No POI truth check,
  road legality, navigability or completeness asserted from these counts.
- The wrapper refuses activation when expected selection counts differ, way
  node refs or selected restriction refs are unresolved, a dataset has no
  intersecting geometry, or OSM contains no highway ways. General relation
  gaps and Overture connector gaps are separately reported. Report files retain
  manifest fingerprint, normalized content digest, elapsed/RSS measurements,
  and scope; activation receipt accompanies successful explicit activation.
- Raw legacy map-data CLI remains available for operator use. Do not bypass
  the MAPS-01 gate for pilot decisions. Integrating tiles, graph, and iOS will
  require the same pinned catalog release and separate artifact validation.
- Per-source namespaces retained; no cross-source conflation done. Data
  subject to upstream terms: OpenStreetMap © contributors (ODbL 1.0);
  Overture Maps Foundation and each retained CDLA source (CDLA-Permissive-2.0).
  Review actual attribution/NOTICE obligations before partner redistribution.
  No copying of proprietary map service data, no GPS or passenger PII from
  operator. No Cloudflare deployment, credential change or billing change.

## References
- https://download.geofabrik.de/asia/gcc-states/
- https://docs.osmcode.org/osmium/latest/osmium-extract.html
- https://docs.osmcode.org/osmium/latest/osmium-getid.html
- https://docs.overturemaps.org/getting-data/cloud-sources/
- https://docs.overturemaps.org/attribution/
- https://www.openstreetmap.org/copyright
