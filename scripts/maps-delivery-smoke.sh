#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp="$(mktemp -d)"
pid=""
cleanup() { if [[ -n "$pid" ]]; then kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; fi; rm -rf "$tmp"; }
trap cleanup EXIT
if [[ "${SPECTOR_MAP_SMOKE_SKIP_BUILD:-0}" != 1 ]]; then cargo build --workspace --locked; fi
b=target/debug
region=saudi-maps-delivery-synthetic
"$b/spector-map-data" --root "$tmp/maps" sync maps/examples/maps-delivery/manifest.json --activate
"$b/spector-road-graph" build --map-root "$tmp/maps" --region "$region" --release v1 --dataset osm --output "$tmp/roads.json"
"$b/spector-geocoding" build --map-root "$tmp/maps" --region "$region" --release v1 --dataset osm --graph "$tmp/roads.json" --output "$tmp/gazetteer.json"
"$b/spector-maps-delivery" build --map-root "$tmp/maps" --region "$region" --release v1 --graph "$tmp/roads.json" --gazetteer "$tmp/gazetteer.json" --output "$tmp/region.pmtiles" > "$tmp/build.json"
sha="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["sha256"])' "$tmp/build.json")"
"$b/spector-maps-delivery" inspect --archive "$tmp/region.pmtiles" --sha256 "$sha"
port="${SPECTOR_MAP_SMOKE_PORT:-18081}"
origin="http://127.0.0.1:$port"
"$b/spector-maps-delivery" serve --archive "$tmp/region.pmtiles" --sha256 "$sha" --listen "127.0.0.1:$port" --base-url "$origin" > "$tmp/server.log" 2>&1 &
pid=$!
for _ in $(seq 1 50); do if curl -fsS "$origin/health/live" >/dev/null; then break; fi; sleep 0.2; done
kill -0 "$pid"
curl -fsS "$origin/maps/current.json" > "$tmp/current.json"
curl -fsS "$origin/maps/$sha/tilejson.json" > "$tmp/tilejson.json"
curl -fsS "$origin/maps/$sha/style-ar.json" > "$tmp/style.json"
# Known fixture location, independent XYZ calculation for smoke verification only.
tile="$(python3 - <<'PY'
import math
z=17;n=2**z;lon=46.671;lat=24.70005
print(f'{z}/{int((lon+180)/360*n)}/{int((1-math.asinh(math.tan(math.radians(lat)))/math.pi)/2*n)}.pbf')
PY
)"
curl --compressed -fsS -D "$tmp/headers" "$origin/maps/$sha/tiles/$tile" > "$tmp/tile.pbf"
test -s "$tmp/tile.pbf"
etag="$(awk 'tolower($1)=="etag:" {sub(/\r$/,"",$2); print $2}' "$tmp/headers")"
test "$(curl -fsS --compressed -H "If-None-Match: $etag" -o /dev/null -w '%{http_code}' "$origin/maps/$sha/tiles/$tile")" = 304
python3 - "$tmp" "$sha" <<'PY'
import json,pathlib,sys
d=pathlib.Path(sys.argv[1]);sha=sys.argv[2]
current=json.loads((d/'current.json').read_text());tilejson=json.loads((d/'tilejson.json').read_text());style=json.loads((d/'style.json').read_text())
assert current['version']==sha and sha in tilejson['tiles'][0] and style['version']==8
assert current['manifest']['stats']['written_tiles']>0
print('Maps Delivery smoke passed:', current['manifest']['stats'])
PY
