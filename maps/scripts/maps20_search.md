# Regional search acceptance

Run from the backend root with Python 3.11+, Python package `osmium` 4.x,
OpenSSL, a Rust release build and the completed MAPS-18/19 city directories
(including original inputs). Choose an empty output directory. The server uses
ephemeral credentials on loopback. Neither a network service nor user queries
are needed.

```sh
cargo build --release --locked -p spector-server --bin spector-backend
export CITIES=/path/to/cities
export OUT=/path/to/empty-results
for city in uz-tashkent sa-riyadh-ruh
do
  python3 -B maps/scripts/maps20_search.py --city "$CITIES/$city" \
    --output "$OUT/$city.json" || exit 1
done
```

For synthetic scorer tests, run `python3 -B maps/scripts/maps20_search_test.py`.
The numbered-street regression runs with
`cargo test --locked -p spector-geocoding --test uzbek_recall`.

## What the scores mean

- The generator checks the raw OSM PBF against the local input manifest. It
  samples nodes and ways whose first coordinate is inside the city, in a fixed
  hash order. It never reads the compiled index or drops failed queries.
  Query identities and normalized query texts are unique in each city. The
  JSON includes a corpus checksum and ordinal result rows, without raw search
  strings, addresses or result contents.
- 112 full names and 48 truncated names use localized tags with matching
  alphabets. The other 96 probes cover 48 text addresses, 32 structured
  addresses and 16 suffixes in Tashkent or Arabic-Indic numbers in Riyadh.
  There is no location bias. The expected object is the original OSM ID.
  Shared names or addresses may legitimately return another object. A
  localized label is checked only when the expected object was found. The
  first number is checked only for nonempty address results.
- The frozen MAPS-18 label controls use a separate, looser token check.
  The first ten also warm the server. Eight deliberately absent names must
  return no hits. Six malformed requests must be rejected without data.
  These controls are separate from the 256 source-based probes.
- Source records also supply data to the index. These tests measure recovery,
  including ingestion gaps. Neither group is independent field evidence or
  a model of real user traffic. No conclusion on countrywide completeness,
  official addresses or driving suitability follows from these scores.
- Latency is nearest rank for serialized requests through loopback HTTP,
  including authorization and decoding. The largest child peak is the
  operating system's child-process maximum RSS for one city run. It includes
  the full server and may include signing tools. Compare equivalent builds
  and hosts. It is not a search-only allocation or a mobile memory budget.
- Missing inputs, bad scope, stale hashes, out-of-bounds hits, unsupported
  verification claims and failed negative controls stop the run. Quality
  metrics are observational and do not certify a release.

For a paired rerun, pass `--baseline "$PREVIOUS/$city.json"` and choose a
different output directory. The script checks pin, inputs, corpus, reference
hash and row order, then counts both gained and lost top-1 and top-5 matches.
Availability in the original gazetteer and the subset of free-text addresses
with digits in street names are diagnostic only. No cases are removed.

## Optional Swift host check

Use a checkout of the companion iOS project containing its SpectorAtlas
resources. Swift with Foundation and SQLite3 is required. On Linux provide
lld and, where necessary, `SWIFT_SQLITE_FLAGS` as in the app's atlas test.
This runs an optimized headless Swift binary against the actual AtlasCatalog
and AtlasIndex. No Xcode project, MBTiles or app source is modified.

```sh
export IOS=/path/to/ios-project
for city in uz-tashkent sa-riyadh-ruh
do
  python3 -B maps/scripts/maps20_search_atlas.py --ios "$IOS" \
    --city "$CITIES/$city" --output "$OUT/atlas-$city.json" || exit 1
done
```

The app accepts only text. The 32 structured probes are replayed as
street and number, and the input language is descriptive only. Timings
cover the actor call through SQLite, excluding compilation, corpus generation
and output serialization. The driver records its own process peak RSS.
The same eight absent names are checked. The API's malformed-request controls
do not apply to this text-only path.
After measurement a read-only query checks how many expected IDs are present
in cards and how many have a prefix key in terms, using the pack writer's
normalizer. This describes a coverage ceiling before runtime filters. Source
probes with missing cards or keys remain in every headline denominator.
