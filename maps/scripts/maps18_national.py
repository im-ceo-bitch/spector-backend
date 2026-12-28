#!/usr/bin/env python3
"""Build an immutable Saudi overview for MapLibre. No graph or navigation claims."""
import argparse
import collections
import gzip
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import io
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import unicodedata
from urllib.parse import parse_qs, unquote, urlsplit

import mapbox_vector_tile as mvt
import numpy as np
import osmium
from pmtiles.reader import MemorySource, MmapSource, Reader, all_tiles
from pmtiles.tile import Compression, TileType, zxy_to_tileid
from pmtiles.writer import write
import shapely as geo

PROFILE = "sa-national-overview-v1"
ATTRIBUTION = "© OpenStreetMap contributors (ODbL 1.0) · https://www.openstreetmap.org/copyright"
EXTENT, PAD = 4096, 64
ROAD_Z = {"motorway": 5, "trunk": 5, "primary": 7, "secondary": 9, "tertiary": 10,
          "motorway_link": 9, "trunk_link": 9, "primary_link": 10, "secondary_link": 10}
PLACE_Z = {"city": 4, "town": 6, "village": 8, "hamlet": 10}
# Geographical smoke checks, not pins injected into the source.
CHECKS = {"Riyadh": (46.71, 24.69), "Jeddah": (39.17, 21.54),
          "Makkah": (39.83, 21.42), "Madinah": (39.61, 24.47),
          "Dammam": (50.10, 26.42), "Tabuk": (36.56, 28.39),
          "Jazan": (42.55, 16.89), "Arar": (41.04, 30.98)}


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def dump(path, value):
    path.write_text(json.dumps(value, sort_keys=True, ensure_ascii=False, indent=2,
                               allow_nan=False) + "\n", encoding="utf-8")


def boundary(path):
    doc = json.loads(path.read_bytes())
    if doc.get("type") != "FeatureCollection" or len(doc["features"]) != 1:
        raise ValueError("expected one Saudi administrative polygon")
    f = doc["features"][0]
    props = f["properties"]
    if (props.get("ISO3166-1"), props.get("admin_level"), props.get("boundary")) != (
            "SA", "2", "administrative"):
        raise ValueError("country metadata mismatch")
    g = geo.geometry.shape(f["geometry"])
    if g.geom_type not in ("Polygon", "MultiPolygon") or not g.is_valid or g.is_empty:
        raise ValueError("invalid country boundary")
    if not all(g.covers(geo.Point(p)) for p in CHECKS.values()):
        raise ValueError("incomplete Saudi extent")
    if any(g.covers(geo.Point(p)) for p in [(50.59, 26.22), (47.98, 29.38), (51.53, 25.29)]):
        raise ValueError("boundary extends into adjacent countries")
    return g


def project(g):
    """World normalized Web Mercator with Y increasing southward, for XYZ."""
    def xy(a):
        return np.column_stack((a[:, 0] / 360.0 + 0.5,
                                0.5 - np.arcsinh(np.tan(np.radians(a[:, 1]))) / (2 * math.pi)))
    return geo.transform(g, xy)


def lines_only(g):
    if g.geom_type in ("LineString", "MultiLineString"):
        return g if not g.is_empty else None
    pieces = [p for p in geo.get_parts(g) if p.geom_type == "LineString" and not p.is_empty]
    return geo.MultiLineString(pieces) if pieces else None


def extract(pbf, polygon, db, temp, osmium_bin, catalog):
    # A compact PBF prefilter keeps the location index proportional to the
    # selected references, not all streets, land use and buildings of KSA.
    subset = temp / "selected.osm.pbf"
    subprocess.run([osmium_bin, "tags-filter", str(pbf), "w/highway=" + ",".join(ROAD_Z),
                    "n/place=" + ",".join(PLACE_Z), "-t", "-o", str(subset), "--no-progress"],
                   check=True, env={**os.environ, "OSMIUM_POOL_THREADS": "2"})
    db.executescript("""
        PRAGMA journal_mode=OFF;
        PRAGMA synchronous=OFF;
        PRAGMA cache_size=-24576;
        PRAGMA temp_store=FILE;
        CREATE TABLE feature(id INTEGER PRIMARY KEY, z INTEGER, layer TEXT,
                             osm_id INTEGER, attrs TEXT, wkb BLOB);
        CREATE VIRTUAL TABLE idx USING rtree(id, x0, x1, y0, y1);
    """)
    stats = collections.Counter()
    geo.prepare(polygon)
    factory = osmium.geom.WKBFactory()
    match = osmium.filter.KeyFilter("highway", "place")
    # OSM ids are sparse. Never allocate a dense array by maximum node id.
    stream = osmium.FileProcessor(str(subset)).with_locations("sparse_mem_array").with_filter(match)
    with catalog.open("w", encoding="utf-8") as rows:
        for item in stream:
            tags = item.tags
            if item.is_node():
                kind = tags.get("place")
                if kind not in PLACE_Z:
                    continue
                g = geo.Point(item.location.lon, item.location.lat)
                if not polygon.covers(g):
                    continue
                layer, z, key = "places", PLACE_Z[kind], "n"
            elif item.is_way():
                kind = tags.get("highway")
                if kind not in ROAD_Z or tags.get("area") == "yes":
                    continue
                try:
                    g = geo.from_wkb(factory.create_linestring(item))
                except (RuntimeError, osmium.InvalidLocationError):
                    stats["missing_or_invalid_geometry"] += 1
                    continue
                if not polygon.covers(g):
                    g = lines_only(polygon.intersection(g))
                    if g is None:
                        stats["outside_boundary"] += 1
                        continue
                layer, z, key = "roads", ROAD_Z[kind], "w"
            else:
                continue
            attrs = {"osm_id": key + str(item.id), "class": kind}
            for tag in ("name", "name:ar", "name:en", "ref"):
                val = tags.get(tag)
                if val and val.strip():
                    attrs[tag.replace(":", "_")] = val.strip()
            if layer == "places":
                if not any(k.startswith("name") for k in attrs):
                    stats["unnamed_settlements"] += 1
                    continue
                rows.write(json.dumps({**attrs, "position": [g.x, g.y]}, ensure_ascii=False) + "\n")
            geom = project(g)
            x0, y0, x1, y1 = geom.bounds
            data = json.dumps(attrs, ensure_ascii=False)
            row = db.execute("INSERT INTO feature VALUES (NULL,?,?,?,?,?)",
                             (z, layer, item.id, data, geom.wkb))
            db.execute("INSERT INTO idx VALUES (?,?,?,?,?)", (row.lastrowid, x0, x1, y0, y1))
            stats[layer] += 1
            for locale in ("ar", "en"):
                if "name_" + locale in attrs:
                    stats[layer + "_" + locale] += 1
    db.commit()
    return dict(stats)


def tiles(bounds, z):
    w, n, e, s = (math.floor(v * (1 << z)) for v in bounds)
    return sorted((zxy_to_tileid(z, x, y), x, y)
                  for x in range(w, e + 1) for y in range(n, s + 1))


def render(db, border, z, x, y):
    n = 1 << z
    margin = PAD / EXTENT
    rect = ((x - margin) / n, (y - margin) / n,
            (x + 1 + margin) / n, (y + 1 + margin) / n)
    origin = np.array([x, y]) * EXTENT

    def convert(geoms):
        clipped = geo.clip_by_rect(geoms, *rect)
        return geo.transform(clipped, lambda a: np.rint(a * (EXTENT * n) - origin))

    layers = collections.defaultdict(list)
    if border.intersects(geo.box(*rect)):
        outline = lines_only(convert(border))
        if outline is not None:
            layers["coverage"].append({"geometry": outline, "properties": {"country": "SA"}})
    if z >= min(PLACE_Z.values()):
        cursor = db.execute("""
            SELECT layer, osm_id, attrs, wkb FROM idx CROSS JOIN feature f ON f.id=idx.id
            WHERE idx.x0<=? AND idx.x1>=? AND idx.y0<=? AND idx.y1>=? AND f.z<=?
            ORDER BY f.id""", (rect[2], rect[0], rect[3], rect[1], z))
        while chunk := cursor.fetchmany(1024):
            features = geo.from_wkb([row[3] for row in chunk])
            # Simplify globally before clipping, so neighboring tiles use the
            # same source vertices. Round on a common pixel grid with a buffer.
            simple = geo.simplify(features, 1.5 / (n * EXTENT), preserve_topology=False)
            result = convert(simple)
            for (layer, ident, attrs, _), g, empty in zip(chunk, result, geo.is_empty(result)):
                if not empty:
                    layers[layer].append({"id": ident, "properties": json.loads(attrs), "geometry": g})
    if not layers:
        return None
    encoded = mvt.encode([{"name": key, "features": values} for key, values in sorted(layers.items())],
                         default_options={"y_coord_down": True, "extents": EXTENT})
    if len(encoded) > 2 * 1024 * 1024:
        raise ValueError(f"oversized overview tile {z}/{x}/{y}")
    return encoded


def generate(db, polygon, source, archive):
    fields = {k: "String" for k in ("name", "name_ar", "name_en", "class", "ref", "osm_id")}
    metadata = {"name": "Spector Saudi Arabia · overview", "format": "pbf",
                "attribution": ATTRIBUTION, "spector_overview": source,
                "vector_layers": [{"id": name, "minzoom": zoom, "maxzoom": 10,
                                   "fields": fields if name != "coverage" else {"country": "String"}}
                                  for name, zoom in (("coverage", 0), ("places", 4), ("roads", 5))]}
    region = project(polygon)
    bounds = ("min_lon_e7", "min_lat_e7", "max_lon_e7", "max_lat_e7")
    header = {k: round(v * 1e7) for k, v in zip(bounds, polygon.bounds)}
    header.update(tile_type=TileType.MVT, tile_compression=Compression.GZIP, center_zoom=5)
    with write(archive) as writer:
        for z in range(11):
            edge = region.boundary.simplify(1 / (EXTENT * (1 << z)), preserve_topology=False)
            geo.prepare(edge)
            for tile_id, x, y in tiles(region.bounds, z):
                raw = render(db, edge, z, x, y)
                if raw:
                    writer.write_tile(tile_id, gzip.compress(raw, compresslevel=6, mtime=0))
        writer.finalize(header, metadata)


def style(lang, dark):
    """MapLibre v8 style template. URLs bound only by an authorized consumer."""
    light = ("#f5f2eb", "#c8b594", "#edb967", "#fcfcf9", "#22363b", "#faf9f4")
    night = ("#19242c", "#677e7e", "#d8b577", "#5d707d", "#eff5f4", "#19242c")
    bg, stroke, major, minor, text, halo = night if dark else light
    label = ["coalesce", ["get", "name_" + lang], ["get", "name"],
             ["get", "name_en" if lang == "ar" else "name_ar"], ""]
    roads = ["in", ["get", "class"], ["literal", ["motorway", "trunk", "primary"]]]
    layers = [{"id": "background", "type": "background", "paint": {"background-color": bg}}]

    def add(ident, layer, kind, paint, **kwargs):
        layers.append({"id": ident, "type": kind, "source": "national", "source-layer": layer,
                       "paint": paint, **kwargs})

    add("admin-limit", "coverage", "line", {"line-color": stroke, "line-dasharray": [3, 2]})
    for name, condition, color, width in [("minor", ["!", roads], minor, 1.6),
                                          ("major", roads, major, 2.6)]:
        add(name, "roads", "line", {"line-color": color,
            "line-width": ["interpolate", ["linear"], ["zoom"], 5, 0.65, 10, width]},
            filter=condition, layout={"line-cap": "round", "line-join": "round"})
    add("towns", "places", "circle", {"circle-radius": 2.3, "circle-color": text,
                                      "circle-stroke-color": halo, "circle-stroke-width": 1})
    paint = {"text-color": text, "text-halo-color": halo, "text-halo-width": 1.4}
    font = ["Spector Sans Regular"]
    add("settlement-labels", "places", "symbol", paint, layout={
        "text-field": label, "text-font": font, "text-anchor": "bottom", "text-offset": [0, -0.35],
        "symbol-sort-key": ["match", ["get", "class"], "city", 1, "town", 2, "village", 3, 4],
        "text-size": ["match", ["get", "class"], "city", 15, "town", 13, 11]})
    add("highway-labels", "roads", "symbol", paint, minzoom=8, layout={
        "text-field": ["coalesce", ["get", "ref"], label], "text-font": font,
        "symbol-placement": "line", "text-size": 11, "symbol-spacing": 320})
    return {"version": 8, "name": "Spector Saudi Arabia · " + lang + (" night" if dark else " day"),
            "metadata": {"spector:profile": PROFILE}, "glyphs": "__GLYPHS_URL__",
            "sources": {"national": {"type": "vector", "url": "__TILEJSON_OR_PMTILES_URL__",
                                      "attribution": ATTRIBUTION}},
            "layers": layers}


def audit(archive, catalog, source, label_inventory=None):
    if (source.get("profile") != PROFILE or source.get("country") != "SA"
            or source.get("routing") is not False or source.get("city_runtime") is not False):
        raise ValueError("unexpected national profile")
    points, checks = {}, {}
    with catalog.open(encoding="utf-8") as rows:
        for line in rows:
            p = json.loads(line)
            location = p.pop("position")
            if p["osm_id"] in points or p["class"] not in PLACE_Z:
                raise ValueError("invalid settlement index")
            point = project(geo.Point(location))
            points[p["osm_id"]] = (p, point.x, point.y)
            if p["class"] == "city":
                for city, anchor in CHECKS.items():
                    if math.dist(anchor, location) < 0.18:
                        checks[city] = p["osm_id"]
    if set(checks) != set(CHECKS):
        raise ValueError("missing city checks: " + str(sorted(set(CHECKS) - set(checks))))
    seen, roads = set(), set()
    zooms, features = collections.Counter(), collections.Counter()
    largest = 0
    with archive.open("rb") as file:
        read = MmapSource(file)
        reader = Reader(read)
        h, meta = reader.header(), reader.metadata()
        if (h["tile_compression"] != Compression.GZIP or h["tile_type"] != TileType.MVT
                or meta.get("spector_overview") != source or meta.get("attribution") != ATTRIBUTION
                or (h["min_zoom"], h["max_zoom"]) != (0, 10)):
            raise ValueError("overview metadata mismatch")
        for (z, x, y), compressed in all_tiles(read):
            zooms[str(z)] += 1
            raw = gzip.decompress(compressed)
            largest = max(largest, len(raw))
            for layer, data in mvt.decode(raw, default_options={"y_coord_down": True}).items():
                if layer not in ("places", "coverage", "roads") or data["extent"] != EXTENT:
                    raise ValueError("unexpected MVT layer")
                features[layer] += len(data["features"])
                if label_inventory is not None and (layer == "places" or (layer == "roads" and z >= 8)):
                    for item in data["features"]:
                        props = item["properties"]
                        ref = props.get("ref") if layer == "roads" else ""
                        for lang, alt in (("ar", "en"), ("en", "ar")):
                            text = (ref or props.get("name_" + lang) or props.get("name")
                                    or props.get("name_" + alt, ""))
                            label_inventory[lang].update(map(ord, text))
                if z == 10 and layer == "roads" and data["features"]:
                    roads.add((x, y))
                if z == 10 and layer == "places":
                    for item in data["features"]:
                        props = item["properties"]
                        key = props["osm_id"]
                        expected, u, v = points[key]
                        sx, sy = item["geometry"]["coordinates"]
                        if (props != expected or abs(sx - (1024 * u - x) * EXTENT) > 0.51
                                or abs(sy - (1024 * v - y) * EXTENT) > 0.51):
                            raise ValueError("misplaced or inconsistent settlement")
                        if 0 <= 1024 * u - x < 1 and 0 <= 1024 * v - y < 1:
                            seen.add(key)
        if sum(zooms.values()) != h["addressed_tiles_count"] or largest > 2 * 1024 * 1024:
            raise ValueError("archive count or size mismatch")
    if (seen != points.keys() or set(zooms) != {str(i) for i in range(11)}
            or not features["coverage"]):
        raise ValueError("missing overview data or labels")
    for key in checks.values():
        _, u, v = points[key]
        if (math.floor(1024 * u), math.floor(1024 * v)) not in roads:
            raise ValueError(f"no major roads in control city tile for {key}")
    return {"tiles": sum(zooms.values()), "by_zoom": dict(zooms),
            "max_uncompressed_tile_bytes": largest, "rendered_references": dict(features),
            "checked_settlements": len(seen), "city_road_checks": checks}


STYLES = {f"style-{lang}{'-dark' if dark else ''}.template.json": (lang, dark)
          for lang in ("ar", "en") for dark in (False, True)}
FILES = ("sa-national.pmtiles", "places.jsonl", *STYLES)


def verify(root, label_audit=None):
    report = json.loads((root / "manifest.json").read_bytes())
    if report["sha256"] != {name: digest(root / name) for name in FILES}:
        raise ValueError("national file checksum mismatch")
    for filename, settings in STYLES.items():
        if json.loads((root / filename).read_bytes()) != style(*settings):
            raise ValueError("style mismatch")
    labels = {"ar": set(), "en": set()} if label_audit is not None else None
    result = audit(root / FILES[0], root / FILES[1], report["source"], labels)
    if result != report["audit"] or report["import"]["places"] != result["checked_settlements"]:
        raise ValueError("audit mismatch")
    if labels is not None:
        payload = {"archive_sha256": report["sha256"][FILES[0]],
                   "label_codepoints": sorted(set.union(*labels.values())),
                   "display_label_codepoints": {k: sorted(v) for k, v in labels.items()}}
        with label_audit.open("x", encoding="utf-8") as stream:
            json.dump(payload, stream, indent=2, sort_keys=True)
    return report


def build(args):
    if args.output.exists():
        raise ValueError("supply a new immutable output directory")
    polygon = boundary(args.boundary)
    source = {"profile": PROFILE, "country": "SA", "pbf_sha256": digest(args.pbf),
              "boundary_sha256": digest(args.boundary), "routing": False, "city_runtime": False}
    for key in ("pbf_sha256", "boundary_sha256"):
        expected = getattr(args, key)
        if expected is not None and expected != source[key]:
            raise ValueError("input checksum mismatch: " + key)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as folder:
        tmp = Path(folder)
        root = tmp / "pack"
        root.mkdir()
        db = sqlite3.connect(tmp / "feature.sqlite")
        try:
            stats = extract(args.pbf, polygon, db, tmp, args.osmium, root / FILES[1])
            generate(db, polygon, source, root / FILES[0])
        finally:
            db.close()
        if digest(args.pbf) != source["pbf_sha256"] or digest(args.boundary) != source["boundary_sha256"]:
            raise ValueError("source changed during build")
        for filename, settings in STYLES.items():
            dump(root / filename, style(*settings))
        result = audit(root / FILES[0], root / FILES[1], source)
        if stats["places"] != result["checked_settlements"]:
            raise ValueError("incomplete settlement inventory")
        report = {"source": source, "attribution": ATTRIBUTION, "import": stats, "audit": result,
                  "sha256": {name: digest(root / name) for name in FILES}}
        dump(root / "manifest.json", report)
        if args.output.exists():
            raise ValueError("output appeared during generation")
        root.rename(args.output)
    return report


# Language variants only affect retrieval. Returned spelling and positions
# come from the archived OSM nodes, never from the QA anchors.
SPELLINGS = (("mecca", "makkah", "makka"), ("medina", "madinah", "madina", "al madinah"),
             ("jazan", "jizan"), ("jeddah", "jiddah"))
ARABIC = str.maketrans({"ى": "ي", "ی": "ي", "ک": "ك", "ة": "ه", "ـ": None})


def normalize(text):
    value = unicodedata.normalize("NFKD", text.casefold()).translate(ARABIC)
    return " ".join("".join(c if c.isalnum() else " " for c in value
                           if unicodedata.category(c) not in ("Mn", "Cf")).split())


def index_places(raw):
    index = []
    for row in raw.splitlines():
        p = json.loads(row)
        if p["class"] not in PLACE_Z:
            raise ValueError("unexpected settlement class")
        names = {normalize(p[k]) for k in ("name", "name_en", "name_ar") if p.get(k)}
        if p["class"] == "city":
            for group in SPELLINGS:
                if names.intersection(group):
                    names.update(group)
        names.update(n[2:] for n in list(names) if n.startswith("ال") and len(n) > 4)
        names.discard("")
        index.append((names, p))
    return index


def search(index, query, lang, limit):
    if lang not in ("ar", "en") or not 1 <= limit <= 30 or len(query) > 120:
        raise ValueError("invalid search arguments")
    q = normalize(query)
    if not q or len(q) > 120:
        raise ValueError("invalid query")
    ranked = []
    for names, p in index:
        if q in names:
            score = 0
        elif any(n.startswith(q) for n in names):
            score = 1
        elif any(" " + q in n for n in names):
            score = 2
        else:
            continue
        label = p.get("name_" + lang) or p.get("name") or p.get("name_en") or p.get("name_ar")
        key = (score, PLACE_Z[p["class"]], label, p["osm_id"])
        ranked.append((key, {**p, "label": label}))
    ranked.sort(key=lambda entry: entry[0])
    return {"profile": PROFILE, "attribution": ATTRIBUTION, "routing": False,
            "hits": [p for _, p in ranked[:limit]], "truncated": len(ranked) > limit}


def pinned(path, expected, max_size):
    if not path.is_file() or path.is_symlink() or path.stat().st_size > max_size:
        raise ValueError("unexpected file or file size")
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError("incorrect checksum for " + path.name)
    return raw


def glyphs(root, asset_hash):
    metadata = json.loads(pinned(root / "assets.json", asset_hash, 512 * 1024))
    if (metadata["schema_version"] not in (1, 2) or metadata["font_stack"] != "Spector Sans Regular"
            or len(metadata["files"]) > 512):
        raise ValueError("unsupported assets")
    data, size = {}, 0
    for n in range(0, 65536, 256):
        rel = f"glyphs/{n}-{n + 255}.pbf"
        if rel not in metadata["files"]:
            if n in (0, 1536, 65024):
                raise ValueError("missing Arabic/Latin ranges")
            continue
        path = root / rel
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError("glyph path escaped its directory")
        raw = pinned(path, metadata["files"][rel], 2 * 1024 * 1024)
        size += len(raw)
        if size > 32 * 1024 * 1024:
            raise ValueError("glyph budget exceeded")
        data[f"/glyphs/Spector Sans Regular/{path.name}"] = raw
    return data


def snapshot(args):
    """Use immutable in-process bytes. Never serve arbitrary filesystem paths."""
    m = json.loads(pinned(args.output / "manifest.json", args.manifest_sha256, 512 * 1024))
    source = m["source"]
    if (source["profile"] != PROFILE or source["country"] != "SA"
            or source["routing"] is not False or source["city_runtime"] is not False):
        raise ValueError("unsupported overview")
    archive = pinned(args.output / FILES[0], m["sha256"][FILES[0]], 96 * 1024 * 1024)
    point_data = pinned(args.output / FILES[1], m["sha256"][FILES[1]], 8 * 1024 * 1024)
    styles = {}
    for name, settings in STYLES.items():
        document = json.loads(pinned(args.output / name, m["sha256"][name], 65536))
        if document != style(*settings):
            raise ValueError("unexpected style template")
        styles["/" + name.replace(".template", "")] = document
    reader = Reader(MemorySource(archive))
    meta, h = reader.metadata(), reader.header()
    if (h["tile_compression"] != Compression.GZIP or h["tile_type"] != TileType.MVT
            or meta.get("spector_overview") != source or meta.get("attribution") != ATTRIBUTION
            or (h["min_zoom"], h["max_zoom"]) != (0, 10)):
        raise ValueError("unexpected overview archive")
    index = index_places(point_data)
    if len(index) != m["audit"]["checked_settlements"]:
        raise ValueError("incorrect settlement inventory")
    fonts = glyphs(args.assets, args.assets_sha256)
    return index, reader, h, meta, fonts, styles


def loopback(args):
    index, reader, h, meta, fonts, styles = snapshot(args)
    content = {}

    class Handler(BaseHTTPRequestHandler):
        # Keep local queries and request coordinates out of request and error logs.
        def log_message(self, *_):
            pass

        def send_body(self, status, data=b"", mime="application/json"):
            if isinstance(data, dict):
                data = json.dumps(data, ensure_ascii=False, allow_nan=False).encode()
            self.send_response(status)
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("X-Content-Type-Options", "nosniff")
            origin = self.headers.get("Origin", "")
            if re.fullmatch(r"http://(?:127\.0\.0\.1|localhost)(?::[0-9]{1,5})?", origin):
                self.send_header("Access-Control-Allow-Origin", origin)
                self.send_header("Vary", "Origin")
            self.end_headers()
            if self.command != "HEAD" and data:
                self.wfile.write(data)

        def do_HEAD(self):
            self.do_GET()

        def do_GET(self):
            if self.headers.get("Host") not in (f"127.0.0.1:{port}", f"localhost:{port}"):
                return self.send_body(403, {"error": "local_host_required"})
            if len(self.path) > 2048:
                return self.send_body(414, {"error": "request_too_long"})
            try:
                parsed = urlsplit(self.path)
                path = unquote(parsed.path, errors="strict")
                if parsed.netloc or parsed.scheme or parsed.fragment:
                    raise ValueError()
                if path == "/search":
                    p = parse_qs(parsed.query, keep_blank_values=True, strict_parsing=True,
                                 max_num_fields=3, errors="strict")
                    if ("q" not in p or p.keys() - {"q", "lang", "limit"}
                            or any(len(values) != 1 for values in p.values())):
                        raise ValueError()
                    result = search(index, p["q"][0], p.get("lang", ["ar"])[0],
                                    int(p.get("limit", ["10"])[0]))
                    return self.send_body(200, result)
                if parsed.query:
                    raise ValueError()
            except (ValueError, UnicodeError):
                return self.send_body(400, {"error": "invalid_query"})
            if path in content:
                return self.send_body(200, content[path])
            if path in fonts:
                return self.send_body(200, fonts[path], "application/x-protobuf")
            tile = re.fullmatch(r"/tiles/([0-9]{1,2})/([0-9]{1,4})/([0-9]{1,4})\.pbf", path)
            if tile:
                z, x, y = map(int, tile.groups())
                if 0 <= z <= 10 and x < 1 << z and y < 1 << z:
                    raw = reader.get(z, x, y)
                    if raw is None:
                        return self.send_body(204)
                    with gzip.GzipFile(fileobj=io.BytesIO(raw)) as stream:
                        data = stream.read(2 * 1024 * 1024 + 1)
                    if len(data) > 2 * 1024 * 1024:
                        return self.send_body(500, {"error": "tile_size"})
                    return self.send_body(200, data, "application/vnd.mapbox-vector-tile")
            return self.send_body(404, {"error": "not_found"})

    class LocalHTTP(HTTPServer):
        request_queue_size = 64

        def get_request(self):
            client, addr = super().get_request()
            client.settimeout(3)
            return client, addr

    server = LocalHTTP(("127.0.0.1", args.port), Handler)
    port = server.server_port
    base = f"http://127.0.0.1:{port}"
    tilejson = base + "/tilejson.json"
    content["/tilejson.json"] = {
        "tilejson": "3.0.0", "name": meta["name"], "scheme": "xyz",
        "attribution": ATTRIBUTION, "vector_layers": meta["vector_layers"],
        "tiles": [base + "/tiles/{z}/{x}/{y}.pbf"], "minzoom": 0, "maxzoom": 10,
        "bounds": [h[k + "_e7"] / 1e7 for k in ("min_lon", "min_lat", "max_lon", "max_lat")],
        "center": [h["center_lon_e7"] / 1e7, h["center_lat_e7"] / 1e7, h["center_zoom"]]}
    for path, document in styles.items():
        document["glyphs"] = base + "/glyphs/{fontstack}/{range}.pbf"
        document["sources"]["national"]["url"] = tilejson
        content[path] = document
    content["/"] = {"profile": PROFILE, "routing": False, "city_runtime": False,
                    "manifest_sha256": args.manifest_sha256, "assets_sha256": args.assets_sha256,
                    "tilejson": tilejson, "styles": [base + name for name in styles],
                    "search": base + "/search?q={query}&lang={lang}", "attribution": ATTRIBUTION}
    return server


def main():
    p = argparse.ArgumentParser(description=__doc__)
    sub = p.add_subparsers(dest="action", required=True)
    make = sub.add_parser("build")
    make.add_argument("--pbf", type=Path, required=True)
    make.add_argument("--boundary", type=Path, required=True)
    make.add_argument("--osmium", default="osmium")
    make.add_argument("--pbf-sha256")
    make.add_argument("--boundary-sha256")
    serve = sub.add_parser("serve", help="isolated, read-only local preview and settlement search")
    serve.add_argument("--assets", type=Path, required=True)
    serve.add_argument("--assets-sha256", required=True)
    serve.add_argument("--manifest-sha256", required=True)
    serve.add_argument("--port", type=int, default=8094)
    check = sub.add_parser("verify")
    check.add_argument("--label-audit", type=Path, help="optional new file for maps-cartography-verify.py")
    for parser in (make, check, serve):
        parser.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    if args.action == "serve":
        with loopback(args) as server:
            print(f"http://127.0.0.1:{server.server_port}/", flush=True)
            try:
                server.serve_forever()
            except KeyboardInterrupt:
                pass
        return
    report = build(args) if args.action == "build" else verify(args.output, args.label_audit)
    print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
