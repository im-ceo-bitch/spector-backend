#!/usr/bin/env python3
"""Build a private iOS resource folder from reproducible MAPS-18/04/05 snapshots.

The immutable map package is a display and search resource. It does not change
the backend's active graph, route, passenger session or signing credentials.
Requires Python 3.12, pmtiles, mapbox-vector-tile and spector-maps-delivery.
"""
import argparse
import base64
from contextlib import closing
from copy import deepcopy
import gzip
import json
from pathlib import Path
import re
import shutil
import sqlite3
import tempfile

from mapbox_vector_tile.Mapbox import vector_tile_pb2 as pb
from maps04b_web_data import FONT, build_data
from maps05b_package import attach
from maps18_city import sha
from maps19_native_pack_index import SCHEMA, insert_cards, named_rows

MBTILES = """
CREATE TABLE metadata (name TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE tiles (zoom_level INTEGER NOT NULL, tile_column INTEGER NOT NULL,
                    tile_row INTEGER NOT NULL, tile_data BLOB NOT NULL);
"""
CITY_LANGUAGES = {"uz-tashkent": ["ru", "en", "uz-Latn", "uz-Cyrl"],
                  "sa-riyadh-ruh": ["ar", "en"], "sa-national": ["ar", "en"]}
FOOTPRINTS = {"id": "supplement", "minzoom": 16, "maxzoom": 16,
              "fields": {"source_id": "String", "height_m": "Number"}}


def compact(doc):
    return json.dumps(doc, ensure_ascii=False, allow_nan=False, sort_keys=True, separators=(",", ":"))


def write_json(path, doc):
    path.write_text(compact(doc) + "\n", encoding="utf-8")


def decode(value):
    return base64.b64decode(value, validate=True)


def destination_tile(zoom, x, y):
    if not 0 <= zoom <= 22 or not (0 <= x < 1 << zoom and 0 <= y < 1 << zoom):
        raise ValueError("invalid XYZ address")
    return zoom, x, (1 << zoom) - 1 - y


def mvt(compressed, allowed):
    if not compressed or len(compressed) > 2**21:
        raise ValueError("unexpected compressed tile")
    raw = gzip.decompress(compressed)
    if len(raw) > 2**24:
        raise ValueError("tile exceeds decoded limit")
    tile = pb.tile.FromString(raw)
    layers = [layer.name for layer in tile.layers]
    if not layers or len(set(layers)) != len(layers) or set(layers) - allowed or not tile.IsInitialized():
        raise ValueError(f"incorrect tile layers {layers}")
    return raw


def merged_tile(base, extra, layers):
    raw = mvt(base, layers) if base else b""
    if extra:
        supplement = mvt(extra, {"supplement"})
        if not base:
            return extra
        # MVT has a repeated top-level layer field. Concatenation preserves
        # the exact original layer messages, IDs, attributes and coordinates.
        return gzip.compress(raw + supplement, compresslevel=6, mtime=0)
    if not raw:
        raise ValueError("missing both tile sources")
    return base


def tile_rows(data):
    layers = {v["id"] for v in data["tilejson"]["vector_layers"]}
    if "supplement" in layers:
        raise ValueError("base archive already contains supplementary geometry")
    primary, secondary = data["tiles"], data.get("supplement", {})
    for xyz in sorted(primary.keys() | secondary.keys()):
        z, x, y = map(int, xyz.split("/"))
        if not data["minzoom"] <= z <= data["maxzoom"] or (xyz in secondary and z != 16):
            raise ValueError("unexpected zoom")
        b = decode(primary[xyz]) if xyz in primary else None
        e = decode(secondary[xyz]) if xyz in secondary else None
        yield *destination_tile(z, x, y), merged_tile(b, e, layers)


def placement(data, key):
    return {"id": key, "center": data["center"], "bounds": data["bounds"],
            "minzoom": data["minzoom"], "maxzoom": data["maxzoom"],
            "locales": CITY_LANGUAGES[key], "attribution": data["tilejson"]["attribution"],
            "archive_sha256": data["archive_sha256"], "graph_sha256": data.get("cards", {}).get("graph_sha256")}


def metadata(data, region):
    layers = list(data["tilejson"]["vector_layers"])
    if "supplement" in data:
        layers.append(FOOTPRINTS)
    return {
        "name": data["tilejson"]["name"], "format": "pbf", "type": "baselayer",
        "version": "1.0", "description": "Spector regional offline vector map", "scheme": "tms",
        "minzoom": str(data["minzoom"]), "maxzoom": str(data["maxzoom"]),
        "center": ",".join(map(str, [*region["center"], 5 if region["id"] == "sa-national" else 15])),
        "bounds": ",".join(map(str, region["bounds"])),
        "attribution": region["attribution"], "json": compact({"vector_layers": layers}),
        "region": region["id"], "schema": "1", "archive_sha256": region["archive_sha256"],
        "graph_sha256": region["graph_sha256"] or "",
    }


def native_style(original, estimated, dark):
    style = deepcopy(original)
    if (style.get("version") != 8 or len(style.get("sources", {})) != 1
            or "imports" in style or "terrain" in style):
        raise ValueError("unexpected source configuration")
    source = next(iter(style["sources"]))
    if source not in {"spector", "national"} or style["sources"][source]["type"] != "vector":
        raise ValueError("invalid vector source")
    style["sources"] = {"spector": {"type": "vector", "url": "mbtiles://spector"}}
    style["glyphs"] = "asset://spector/{fontstack}/{range}.pbf"
    if "sprite" in style:
        style["sprite"] = "asset://spector/sprite"
    for layer in style["layers"]:
        if "source" in layer:
            if layer["source"] != source:
                raise ValueError("unbound layer source")
            layer["source"] = "spector"
        fonts = layer.get("layout", {}).get("text-font")
        if fonts is not None and fonts != [FONT]:
            raise ValueError("unexpected font stack")
    if estimated:
        idx = next(i for i, layer in enumerate(style["layers"]) if layer.get("source-layer") == "buildings"
                   and layer["type"] == "fill")
        style["layers"].insert(idx, {
            "id": "estimated-footprints", "type": "fill", "minzoom": 16,
            "source": "spector", "source-layer": "supplement",
            "paint": {"fill-color": "#364855" if dark else "#e1dfd9",
                      "fill-outline-color": "#4b5b67" if dark else "#cfcdc6",
                      "fill-opacity": ["interpolate", ["linear"], ["zoom"], 16, 0.45, 16.8, 0.9]},
        })
    if re.search(r"(?i)(?:https?|file|spector|mapbox)://|127\.0\.0\.1:", compact(style)):
        raise ValueError("external or temporary reference in native style")
    return style


def write_assets(root, key, data):
    fonts = root / "glyphs" / FONT
    fonts.mkdir(parents=True)
    for filename, encoded in data["glyphs"].items():
        if not re.fullmatch(r"[0-9]+-[0-9]+\.pbf", filename):
            raise ValueError("invalid font asset path")
        glyphs = decode(encoded)
        if glyphs.startswith(b"\x1f\x8b"):
            glyphs = gzip.decompress(glyphs)
        (fonts / filename).write_bytes(glyphs)
    expected = set() if key == "sa-national" else {"sprite.json", "sprite.png", "sprite@2x.json", "sprite@2x.png"}
    if set(data["sprites"]) != expected:
        raise ValueError("incomplete sprite assets")
    for filename, encoded in data["sprites"].items():
        (root / filename).write_bytes(decode(encoded))
    if set(data["styles"]) != {lang + suffix for lang in CITY_LANGUAGES[key] for suffix in ("", "-dark")}:
        raise ValueError("incomplete theme assets")
    for name, document in data["styles"].items():
        if ("sprite" in document) != bool(expected):
            raise ValueError("source and sprite mismatch")
        style = native_style(document, "supplement" in data, name.endswith("-dark"))
        write_json(root / f"style-{name}.json", style)


def write_map(folder, key, data, cities, overview):
    region = placement(data, key)
    write_assets(folder, key, data)
    path = folder / "map.mbtiles"
    with closing(sqlite3.connect(path)) as db:
        # Small SQLite pages limit padding across the many short gzipped tiles.
        db.execute("PRAGMA page_size = 1024")
        db.execute("PRAGMA foreign_keys = ON")
        db.execute("PRAGMA user_version = 1")
        db.executescript(MBTILES + SCHEMA)
        with db:
            db.executemany("INSERT INTO metadata VALUES (?,?)", sorted(metadata(data, region).items()))
            db.executemany("INSERT INTO tiles VALUES (?,?,?,?)", tile_rows(data))
            db.execute("CREATE UNIQUE INDEX tile_index ON tiles(zoom_level,tile_column,tile_row)")
            index = named_rows(key, cities, overview, data["bounds"])
            counts = insert_cards(db, index, data.get("cards", {}), data["bounds"])
            counts["tiles"] = db.execute("SELECT count(*) FROM tiles").fetchone()[0]
        if db.execute("PRAGMA quick_check").fetchall() != [("ok",)] or db.execute("PRAGMA foreign_key_check").fetchone():
            raise ValueError("invalid SQLite file")
    region.update(mbtiles_sha256=sha(path), counts=counts)
    print(key, path.stat().st_size, counts, flush=True)
    return region


def build(cities, overview, places, licenses, output):
    if output.exists() or output.is_symlink():
        raise ValueError("use a fresh output folder")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as tmp:
        root = Path(tmp) / "SpectorAtlas"
        root.mkdir()
        for name in ("NOTO-CORE-LICENSE", "NOTO-CJK-LICENSE"):
            shutil.copyfile(licenses / name, root / (name + ".txt"))
        items = build_data(cities, overview)["regions"]
        regions = []
        for key in CITY_LANGUAGES:
            item = items.pop(key)
            if key != "sa-national":
                attach(item, key, cities, places, False)
            print("Building", key, flush=True)
            regions.append(write_map(root / key, key, item, cities, overview))
            del item
        write_json(root / "atlas.json", {"schema": 1, "regions": regions})
        files = sorted(p for p in root.rglob("*") if p.is_file())
        sums = "".join(f"{sha(p)}  {p.relative_to(root).as_posix()}\n" for p in files)
        (root / "SHA256SUMS").write_text(sums, encoding="utf-8")
        root.rename(output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("cities", "overview", "places", "licenses", "output"):
        parser.add_argument("--" + option, required=True, type=Path)
    args = parser.parse_args()
    build(args.cities, args.overview, args.places, args.licenses, args.output)
