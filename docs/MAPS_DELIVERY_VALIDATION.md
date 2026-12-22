# Block 07 validation — Spector Maps Delivery 0.7.0

Run in the development workspace with the workspace-pinned Rust 1.100.1.
The prior Block 01–06 source and fixtures were retained. The Block 06 OSM
multipolygon assembler was exposed for reuse; existing geocoding behavior
was regression tested. The Cargo lockfile includes the new library packages.

## Automated tests

- `cargo check --workspace --locked`: passed.
- `cargo fmt --all -- --check`: passed.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: passed.
- `cargo test --workspace --locked`: 47 passed, 0 failed, 2 ignored.
  The 2 pre-existing journal tests require a disposable PostgreSQL.
- New tests cover buffered neighboring tiles, pre-allocation tile budget,
  complete import→graph→gazetteer→MVT→PMTiles pipeline, all six layers,
  original Arabic labels, graph-excluded visible paths, polygon holes,
  exactly one point owner per zoom, absent addresses, deterministic pack
  bytes, no-clobber, source mismatch, checksum mismatch, gzip/identity,
  ETags and conditional 304, invalid coordinates, missing tiles, unknown
  versions, HEAD, TileJSON/styles and URL validation.
- `scripts/maps-delivery-smoke.sh` with prebuilt binaries: passed real
  loopback HTTP smoke test; 22 source features, 13 nonempty tiles, 1 invalid
  source geometry deliberately skipped. Fixture is invented, not real places.
- Cargo Deny: advisories, bans, licenses and source checks passed; warnings
  for duplicate transitive versions and configured but unused licenses.
- CI has a release build, smoke test and disposable PostgreSQL service.
  Docker release build and deployment were not executed here.

## Actual OSM regional samples

Reused the small pinned Saudi OSM extracts and verified graph/gazetteer
artifacts already available from Blocks 03–06. These are **excerpts**, not
city-wide or national coverage. All four PMTiles files were generated and
reopened with the published SHA-256. Zooms 8–17. All 326 examined XYZ
coordinates were independently fetched through the local HTTP origin: 217
returned gzip MVT bytes that decompressed successfully and 109 returned 204.

| Extract | Source visual features | Examined tiles | Nonempty tiles | Skipped invalid source geometries | PMTiles bytes |
|---|---:|---:|---:|---:|---:|
| Riyadh | 314 | 85 | 48 | 0 | 74,933 |
| Makkah | 243 | 40 | 32 | 2 | 61,029 |
| Madinah | 420 | 51 | 45 | 0 | 110,836 |
| Jeddah (airport excerpt) | 12 | 150 | 92 | 0 | 40,510 |
| Total | 989 | 326 | 217 | 2 | 287,308 |

`source_features` counts unique compiled visual objects/layer instances
before tile duplication; per-tile feature counts are not unique objects.
Source releases: `osm-verification` for Riyadh, Makkah, Madinah;
`osm-verification-complete` for Jeddah. These were existing local test
artifacts; no new claim about OSM current completeness. Two incomplete
candidate geometries in Makkah were not fabricated. No real OSM extracts
or derived real regional archives are bundled in the source ZIP.

## Still required before commercial rollout

Full-country import, regional partition and multi-region orchestration;
live traffic/telemetry (later blocks); MapLibre rendering on real devices
with licensed Arabic/Latin glyph assets, RTL verification and final visual
style; external CDN, ingress TLS, abuse/rate-limit testing and operational
rollback; actual Saudi operator data and pickup-rule audit; measured
load/capacity testing for production (Block 19). No untested user-count,
nationwide map completeness or regulatory claims.
