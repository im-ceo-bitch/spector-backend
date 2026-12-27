# Spector Maps — Block 02: Map Data Engine

## Architecture
A new native Rust crate, spector-map-data, is both an import/catalog library and
an operator CLI. It is separate from the public passenger/enterprise REST API:
map downloads, imports and activations are privileged administrative operations,
not untrusted requests to the web backend. The core service from Block 01 remains
unchanged. Block 03 will consume a pinned immutable Snapshot through its Rust
API instead of reparsing raw downloads.

Dependencies: osmpbf (OpenStreetMap PBF blocks, dense nodes and references),
geojson (GeoJSON), Apache Parquet (columnar decoding), wkb and geo-traits
(WKB geometry decoding), redb (pure-Rust embedded ACID store), ureq/rustls
(HTTPS transfer), Clap (CLI), tempfile (staging/atomic publication), Serde,
SHA-2 and time (metadata). No custom PBF, Parquet or WKB parser is implemented.
Parquet compression may use native third-party zstd code, rustls uses ring;
all Spector map engine code is Rust. No Google APIs are required.

## Run a verified local demo
The example is an intentionally invented three-feature network near Riyadh,
not an actual road map. From repository root:
```sh
cargo build --locked -p spector-map-data
cargo run --locked -p spector-map-data -- --root data/maps validate examples/map-data/manifest.json
cargo run --locked -p spector-map-data -- --root data/maps sync examples/map-data/manifest.json --activate
cargo run --locked -p spector-map-data -- --root data/maps list riyadh-demo
cargo run --locked -p spector-map-data -- --root data/maps inspect riyadh-demo
cargo run --locked -p spector-map-data -- --root data/maps scan riyadh-demo --limit 10
cargo run --locked -p spector-map-data -- --root data/maps get riyadh-demo demo-transportation segment demo-segment
```
All successful CLI commands emit JSON. CLI exits nonzero on malformed manifests,
failed checks, parse errors, or publication conflicts. Docker image is configured
to include both executables; run map-data with an explicit entrypoint and a
writable data volume plus read-only trusted manifests/source mounts.

## Manifest contract
The trusted operator creates JSON using examples/map-data/manifest.json as a
schema example. Each input has stable dataset ID, upstream release, provider,
format, theme (for Overture), explicit license, attribution, HTTPS provenance
URL, byte length and lowercase SHA-256. Optional file is a relative local path
inside the manifest directory; without file, the engine streams the HTTPS URL
(no redirects; use the final object URL, no credentials or signed URL query).
All inputs of a single dataset must have consistent provider, upstream release,
theme, license and attribution. A complete release may include many shards and
multiple independently licensed datasets. Size/hash are mandatory; do not invent
them. For local files use sha256sum and wc -c (or an equivalent tool).
Manifest schema 1 uses serialized provider names open_street_map, overture,
regional and formats osm_pbf, geo_json, geo_jsonl, geo_parquet.

Source discovery:
- OpenStreetMap Geofabrik GCC States download:
  https://download.geofabrik.de/asia/gcc-states/
  This includes several countries; do not label a full GCC extract Saudi-only.
  Use a genuine Saudi regional extract or upstream region extraction before import.
- Overture release catalog: https://docs.overturemaps.org/getting-data/cloud-sources/
  Select regional GeoParquet shards/extracts before import. Do not download global
  transportation partitions indiscriminately. For each source release confirm
  the exact theme and attribution at https://docs.overturemaps.org/attribution/.
- OSM attribution: https://www.openstreetmap.org/copyright.
- Other regional sources are accepted only with explicitly supported open data
  licenses and source attribution.

Manifest URL is operator-trusted provenance, not a user-supplied fetch endpoint.
The map engine has no exposed remote import API. Protect manifests and restrict
outbound network access at the operator/container level. For upstream sources
requiring redirects, signed URLs or specialized authentication, stage the file
with the appropriate authorized tool first, then verify via a local-file manifest.

## Supported formats and limits
- PBF snapshot: OSM nodes (dense and ordinary), ways, ordered node references,
  relation members and roles, version, tags, geometry (node coordinates).
  Building/road ways remain references; way geometry and turn restriction graph
  construction belong to Block 03. Historical/diff/PBF unsupported required
  features are rejected. Contributor usernames/UIDs are not stored.
- GeoJSON: one Feature or FeatureCollection up to 128 MiB.
- GeoJSONL: bounded streaming individual feature lines, up to 8 MiB/record.
- GeoParquet 1.x: WKB, absent CRS (default CRS84) or explicit CRS84/EPSG:4326,
  2D only; Parquet row iterator, nested attributes retained as JSON. No silent
  reprojection, altitude removal, or unsupported native GeoArrow encodings.
  Use an upstream GIS tool to convert other CRSs/formats.
- GeoJSON geometries check valid coordinates, line cardinality, closed polygon
  rings and bounded collection nesting. This is not a topological polygon
  validity or route safety guarantee.
- Overture transportation enforces theme, segment LineString, connector Point,
  stable IDs, and records segment connector links. Detailed road properties,
  restrictions, source arrays, speed limits and flags remain in properties.
- Records have dataset/kind/id keys, version, optional geometry, properties and
  ordered references. ID-less regional features receive a deterministic hash ID.
  Identical duplicate key/content is skipped; conflicting duplicates fail import.
  OSM and Overture are not destructively merged, even at identical coordinates.
  Cross-source spatial matching and conflation require explicit policy in Block 03.
- Batch writes hold at most 4096 records or ~24 MiB serialized data (plus object/
  parser/cache overhead). Parquet row groups and PBF blocks have their own decoder
  allocations. Up to 500 GiB declared compressed input per release; ensure disk
  and memory capacity independently. No nationwide throughput claim.

## Release operations
Data path: root/region/versions/release/{records.redb,release.json};
root/region/active.json holds the active version ID. Each release is immutable
by engine contract; protect filesystem permissions from external modifications.
Source bytes are copied/downloaded into a temporary staging directory and verified
against size and SHA-256 before parsing. Records are written and checked there,
then published with same-filesystem rename. Activation uses atomic file
replacement under region writer lock. A failed import/activation does not alter
the previous active pointer. A same-version same-fingerprint retry is idempotent.
Same version/different manifest is an error; produce a new release ID.
There is no pruning of old versions yet; retention/garbage collection requires a
separate policy. Interrupted stages may require operator cleanup while no writer
runs. Use one local filesystem supporting advisory locks and atomic rename;
do not distribute across unverified network filesystems. Readers pin a snapshot
and do not observe mid-read activation.

Quality metrics: input/unique/identical duplicate counts per source and kind;
missing OSM way nodes, relation members, Overture connector references.
Regional or thematic extracts may intentionally have missing boundary relations.
strict_references=true rejects any unresolved reference; default false records
warnings as counts. Block 03 must reject incomplete graph edges/turn restrictions.

For rollback: spector-map-data --root data/maps activate REGION PREVIOUS_RELEASE.
For import without activation omit --activate. Use inspect/list for verification;
scan with --after returned cursor and --limit for bounded key-ordered pages.
Rust Snapshot::for_each streams a pinned dataset for the graph builder.

## Automatic updates
The provided ops/map-data systemd service/timer is an optional deployment
template. Provision a spector system user, writable map root and trusted
/etc/spector/maps/release.json from the operator's release pipeline. It repeats
sync daily, publishes only a fully checked release, and no-ops on the same
manifest. New upstream version selection and checksum preparation are deliberate
operator/feed responsibilities: this block does not automatically discover
Geofabrik/Overture release IDs or apply OSM replication diffs. Do not mutate
old manifests or trust unpinned moving URLs. Keep manifests and source snapshots
backed up externally as configured. Example timer is not installed on a server.

## License boundary
Open map data license is separate from source-code license. The manifest retains
dataset provenance and required attribution; consumers must display/propagate
attributions and comply with ODbL share-alike obligations when applicable.
Overture transportation retains ODbL and provenance arrays. The data validation
does not independently verify ownership of the operator's declared source or
resolve legal obligations of a mixed database. Review deployment/distribution
with the actual datasets used. Do not scrape Google Maps or public tiles.
