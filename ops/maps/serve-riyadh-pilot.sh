#!/usr/bin/env bash
# MAPS04: use existing native Rust server, no database or Container requirement.
set -euo pipefail
if [ "$#" -ne 2 ]; then echo "Usage: $0 /absolute/extracted/map04-package https://your-map-origin.example" >&2; exit 2; fi
root="$(cd "$1" && pwd)"
origin="$2"
readarray_compat() { python3 - "$root" <<'PY'
import json, pathlib, sys
p=pathlib.Path(sys.argv[1])
a=json.loads((p/"build-report.json").read_text()); b=json.loads((p/"assets-report.json").read_text())
print(a["sha256"]); print(b["assets_sha256"])
PY
}
pins="$(readarray_compat)"
map_sha="$(printf '%s\n' "$pins" | sed -n '1p')"
asset_sha="$(printf '%s\n' "$pins" | sed -n '2p')"
exec "${SPECTOR_MAPS_BINARY:-spector-maps-delivery}" serve \
 --archive "$root/riyadh.pmtiles" --sha256 "$map_sha" \
 --assets "$root/assets" --assets-sha256 "$asset_sha" \
 --listen "${SPECTOR_MAPS_LISTEN:-127.0.0.1:8081}" --base-url "$origin" \
 --concurrent-reads "${SPECTOR_MAPS_READERS:-8}"
