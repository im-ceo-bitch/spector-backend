#!/usr/bin/env python3
"""Pack local immutable Spector MVT/MapLibre resources for a private offline viewer.

Requires Python 3.11+ and pmtiles 3.8.2. Compile the Rust map publisher first
or set SPECTOR_MAPS_BINARY to the trusted spector-maps-delivery executable.
No live service, network geocoder, user sessions or navigation data are used.
"""
import argparse
import base64
import hashlib
from http.client import HTTPConnection
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import time

from pmtiles.reader import MemorySource, Reader, all_tiles
from pmtiles.tile import TileType, Compression

CENTERS = {"uz-tashkent": [69.27238, 41.31058], "sa-riyadh-ruh": [46.67533, 24.69065],
           "sa-national": [45.0619284, 24.2221416]}
ARABIC = {6, 251, 252, 253, 254}
FONT = "Spector Sans Regular"


def pinned(path, sha, limit):
    if not path.is_file() or path.is_symlink() or path.stat().st_size > limit:
        raise ValueError(f"unexpected file {path.name}")
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != sha:
        raise ValueError(f"checksum mismatch {path.name}")
    return raw


def encode(data):
    return base64.b64encode(data).decode("ascii")


def compact_bounds(center):
    lon, lat = center
    dy = math.degrees(2000 / 6371008.8)
    dx = dy / math.cos(math.radians(lat))
    return [lon - dx, lat - dy, lon + dx, lat + dy]


def tile_limits(bounds, z):
    w, s, e, n = bounds
    def xy(lon, lat):
        return (math.floor((1 << z) * (180 + lon) / 360),
                math.floor((1 << z) * (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2))
    return (*xy(w, n), *xy(e, s))


def read_tiles(path, sha, region, compact):
    source = MemorySource(pinned(path, sha, 256 * 1024 * 1024))
    r = Reader(source)
    h, meta = r.header(), r.metadata()
    if h["tile_type"] != TileType.MVT or h["tile_compression"] != Compression.GZIP:
        raise ValueError("expected gzip MVT")
    bounds = [h[name + "_e7"] / 1e7 for name in ("min_lon", "min_lat", "max_lon", "max_lat")]
    if region == "sa-national":
        info = meta["spector_overview"]
        if info["country"] != "SA" or info["profile"] != "sa-national-overview-v1":
            raise ValueError("wrong national overview")
    elif meta["spector"]["source"]["region"] != region:
        raise ValueError("wrong city archive")
    elif compact:
        bounds = compact_bounds(CENTERS[region])
    lo, hi = h["min_zoom"], h["max_zoom"]
    limits = {z: tile_limits(bounds, z) for z in range(lo, hi + 1)}
    packed = {}
    for (z, x, y), data in all_tiles(source):
        if compact and region != "sa-national":
            left, top, right, bottom = limits[z]
            if not (left <= x <= right and top <= y <= bottom):
                continue
        if not data.startswith(b"\x1f\x8b"):
            raise ValueError("expected gzip tile payload")
        packed[f"{z}/{x}/{y}"] = encode(data)
    complete = not compact or region == "sa-national"
    if not packed or (complete and len(packed) != h["addressed_tiles_count"]):
        raise ValueError("empty or incomplete archive")
    tilejson = {"tilejson": "3.0.0", "scheme": "xyz", "bounds": bounds, "minzoom": lo, "maxzoom": hi,
                "tiles": [f"spector://{region}/tiles/{{z}}/{{x}}/{{y}}.pbf"],
                **{k: meta[k] for k in ("vector_layers", "attribution", "name")}}
    return {"bounds": bounds, "center": CENTERS[region].copy(), "minzoom": lo, "maxzoom": hi,
            "tilejson": tilejson, "tiles": packed, "archive_sha256": sha}


def city_styles(root, pins, region):
    binary = os.environ.get("SPECTOR_MAPS_BINARY") or str(
        Path(__file__).resolve().parents[2] / "target/release/spector-maps-delivery")
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    address = f"127.0.0.1:{port}"
    origin = "http://" + address
    archive, resources = pins["tiles"]["sha256"], pins["assets"]["sha256"]
    cmd = [binary, "serve", "--archive", str(root / "city.pmtiles"), "--sha256", archive,
           "--assets", str(root / "assets"), "--assets-sha256", resources,
           "--listen", address, "--base-url", origin]
    env = {k: v for k, v in os.environ.items() if k != "SPECTOR_MAP_GLYPHS_URL"}

    def get(path, digest=None):
        client = HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            client.request("GET", path)
            response = client.getresponse()
            data = response.read(2 * 1024 * 1024 + 1)
            if response.status != 200 or len(data) > 2 * 1024 * 1024:
                raise ValueError(f"unexpected local style response {response.status}")
            if digest and hashlib.sha256(data).hexdigest() != digest:
                raise ValueError("unexpected style digest")
            return json.loads(data)
        finally:
            client.close()

    proc = subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL)
    try:
        start = time.monotonic()
        while True:
            if proc.poll() is not None or time.monotonic() - start > 30:
                raise RuntimeError("local Rust map publisher did not start")
            try:
                current = get("/maps/current.json")
                break
            except ConnectionRefusedError:
                time.sleep(0.05)
        if (current["version"] != archive or current["assets_sha256"] != resources
                or current["manifest"]["source"]["region"] != region):
            raise ValueError("local release pin mismatch")
        styles = {}
        for lang, paths in current["pinned_styles"].items():
            for mode, suffix in (("day", ""), ("night", "-dark")):
                url = paths[mode]
                prefix = f"{origin}/maps/{archive}/styles/"
                digest = url.removeprefix(prefix).split("/")[0]
                if len(digest) != 64 or url != f"{prefix}{digest}/style-{lang}{suffix}.json":
                    raise ValueError("unexpected immutable style path")
                styles[lang + suffix] = get(url[len(origin):], digest)
        return styles
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def bind_styles(region, data, styles):
    base = "spector://" + region
    for document in styles.values():
        key = "national" if region == "sa-national" else "spector"
        if (document.get("version") != 8 or set(document["sources"]) != {key}
                or document["sources"][key]["type"] != "vector" or "imports" in document):
            raise ValueError("unexpected style sources")
        src = {k: data["tilejson"][k] for k in ("bounds", "tiles", "minzoom", "maxzoom", "attribution")}
        document["sources"] = {key: {"type": "vector", **src}}
        document["glyphs"] = base + "/glyphs/{fontstack}/{range}.pbf"
        if key == "spector":
            document["sprite"] = base + "/sprite"
        elif "sprite" in document:
            raise ValueError("unexpected national sprite")
        # Informational attribution can contain license links. No resource
        # URLs may refer to a network outside the offline protocol.
        if "127.0.0.1:" in json.dumps(document):
            raise ValueError("origin leaked into offline style")
    data["styles"] = styles


def add_fonts(data, root, sha, ranges, sprites):
    manifest = json.loads(pinned(root / "assets.json", sha, 512 * 1024))
    if manifest["font_stack"] != FONT:
        raise ValueError("unexpected font stack")
    def asset(name):
        path = root / name
        if not path.resolve().is_relative_to(root.resolve()):
            raise ValueError("invalid local asset path")
        return encode(pinned(path, manifest["files"][name], 2 * 1024 * 1024))
    names = [f"{r * 256}-{r * 256 + 255}.pbf" for r in sorted(ranges)]
    data["glyphs"] = {name: asset("glyphs/" + name) for name in names}
    data["sprites"] = {}
    if sprites:
        for name in ("sprite.json", "sprite.png", "sprite@2x.json", "sprite@2x.png"):
            data["sprites"][name] = asset(name)


def build_data(cities: Path, overview: Path, *, compact: bool = False) -> dict:
    """Embed approved city snapshots and a separate non-routable national overview."""
    cities, overview = Path(cities), Path(overview)
    regions = {}
    for region in ("uz-tashkent", "sa-riyadh-ruh"):
        city = cities / region
        root = city / "objects"
        manifest = json.loads((city / "city.json").read_bytes())
        pins = manifest["objects"]
        sha = pins["tiles"]["sha256"]
        audit = json.loads((city / "reports/decoded.json").read_bytes())
        if manifest["pin"]["region_id"] != region or audit["archive_sha256"] != sha:
            raise ValueError("city and decoded report disagree")
        data = read_tiles(root / "city.pmtiles", sha, region, compact)
        styles = city_styles(root, pins, region)
        bind_styles(region, data, styles)
        ranges = {cp // 256 for cp in audit["label_codepoints"] if 0 <= cp <= 65535} | {0}
        if 6 in ranges or "ar" in styles:
            ranges |= ARABIC
        add_fonts(data, root / "assets", pins["assets"]["sha256"], ranges, True)
        regions[region] = data
        if region == "sa-riyadh-ruh":
            sa_assets = root / "assets"
            sa_hash = pins["assets"]["sha256"]
    country = "sa-national"
    hashes = json.loads((overview / "manifest.json").read_bytes())["sha256"]
    data = read_tiles(overview / "sa-national.pmtiles", hashes["sa-national.pmtiles"], country, compact)
    styles = {}
    for lang in ("ar", "en", "ar-dark", "en-dark"):
        name = f"style-{lang}.template.json"
        styles[lang] = json.loads(pinned(overview / name, hashes[name], 512 * 1024))
    bind_styles(country, data, styles)
    # The national overview uses the Saudi glyph package, including the
    # presentation forms required by the Arabic shaping engine.
    add_fonts(data, sa_assets, sa_hash, ARABIC | {0, 1, 2, 3, 32}, False)
    regions[country] = data
    return {"compact": compact, "regions": regions}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cities", type=Path, required=True)
    parser.add_argument("--overview", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--compact", action="store_true")
    args = parser.parse_args()
    data = build_data(args.cities, args.overview, compact=args.compact)
    with args.output.open("x", encoding="utf-8") as stream:
        json.dump(data, stream, separators=(",", ":"), ensure_ascii=False, allow_nan=False)


if __name__ == "__main__":
    main()
