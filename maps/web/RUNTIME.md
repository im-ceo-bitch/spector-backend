# MAPS-04.2 offline renderer

The single HTML file contains MapLibre GL JS 6.23.1, its CSS and module worker,
and @mapbox/mapbox-gl-rtl-text 1.0.0 with ICU WebAssembly. The HTML also includes
the packages' original license notices in `#maplibre-licenses`. The application's
style, data, glyphs, sprites, data notices and attribution are separate inputs.

## Prepare dependencies once

Run from the repository root, choosing a local cache outside the repository.

```sh
python3 maps/scripts/maps04b_web_runtime.py --fetch "$HOME/.cache/spector-maps04b"
```

This is the only step requiring network access for the renderer. The Python
standard library downloads both tarballs from the npm registry, checks their
SHA-512 integrity against `runtime.lock.json`, and extracts only the seven
listed files after verifying their SHA-256 hashes. No package hooks execute.
Keep the downloaded files out of source control. A copied cache works offline.
If an integrity check fails, restore the pinned files before rebuilding.

## Embed in the map

Call `build_runtime(deps_dir: Path) -> str` from `maps04b_web_runtime.py` and
insert the markup once after the document's UTF-8 declaration. Every build
checks all seven file hashes. The renderer starts asynchronously.

```js
const gl = await window.maplibreReady;
gl.addProtocol('localmap', readFromEmbeddedData);
const map = new gl.Map({container: 'map', style: embeddedStyle});
```

Run this code inside an async function and handle initialization errors. On
success `window.maplibregl` is the same namespace as `gl`. Register custom
protocols before creating a map. Return fresh buffers from handlers because
MapLibre can transfer their ownership to a worker. Use inline style objects
and local resource URLs for every source, tile, font and sprite.

MapLibre's module worker uses a blob URL. An opaque file origin can cause
MapLibre to convert it to a data URL. The worker imports the RTL module from
a data URL and receives its embedded WebAssembly bytes via a local Response.
The runtime requires WebGL 2, module workers, JavaScript modules, and streaming
WebAssembly. A restrictive embedding environment may block these features.

For a smoke check open the HTML via `file://` in a fresh offline browser
context. Wait for map idle and check that no network requests or errors
occurred. Verify `gl.getRTLTextPluginStatus() === 'loaded'` and a connected
Arabic label, then switch themes and verify that labels remain visible.
