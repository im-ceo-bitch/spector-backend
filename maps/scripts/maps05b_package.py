"""Validate optional block-3 resources before embedding them in the offline map."""
import json

from pmtiles.reader import MemorySource, Reader, all_tiles
from pmtiles.tile import Compression, TileType

from maps04b_web_data import encode, pinned, tile_limits
from maps05b_cards import load_cards
from maps18_city import sha


def load_footprints(folder, region, item, compact):
    report = json.loads((folder / "buildings.json").read_bytes())
    raw = pinned(folder / "buildings.pmtiles", report["sha256"], 128 * 1024 * 1024)
    source = MemorySource(raw)
    reader = Reader(source)
    header, meta = reader.header(), reader.metadata()
    if not (header["min_zoom"] == header["max_zoom"] == report["zoom"] == 16
            and header["tile_type"] == TileType.MVT
            and header["tile_compression"] == Compression.GZIP
            and header["addressed_tiles_count"] == report["tiles"]
            and report["region"] == region == meta["source"]["region"]
            and report["city_tiles_sha256"] == meta["source"]["city_tiles_sha256"] == item["archive_sha256"]
            and report["bounds"] == meta["source"]["bounds"]
            and (compact or report["bounds"] == item["bounds"])
            and report["attribution"] == meta["attribution"]
            and report["display_only"] is True and report["address_authority"] is False
            and [v["id"] for v in meta["vector_layers"]] == ["supplement"]):
        raise ValueError("wrong city, build or type of supplementary footprints")
    x1, y1, x2, y2 = tile_limits(item["bounds"], 16)
    tiles = {}
    for (z, x, y), data in all_tiles(source):
        if z != 16 or not data.startswith(b"\x1f\x8b"):
            raise ValueError("expected z16 gzip tile")
        if not compact or (x1 <= x <= x2 and y1 <= y <= y2):
            tiles[f"{z}/{x}/{y}"] = encode(data)
    if not tiles or (not compact and len(tiles) != report["tiles"]):
        raise ValueError("empty or incomplete supplementary layer")
    item["supplement"] = tiles
    item["tilejson"]["attribution"] += " · Контуры зданий — " + meta["attribution"]


def validated_access(folder, cards, city):
    audit = json.loads((folder / "access-audit.json").read_bytes())
    manifest = json.loads((city / "city.json").read_bytes())
    entries = audit["entries"]
    if not (audit["schema"] == 1 and audit["region"] == cards["region"]
            and audit["cards_sha256"] == sha(folder / "cards.json")
            and audit["graph_sha256"] == cards["graph_sha256"]
            and audit["access_sha256"] == manifest["objects"]["access"]["sha256"]
            and audit["radius_m"] == 250 and audit["limit"] == 12
            and audit["pedestrian_access_verified"] is False
            and audit["stopping_permission_verified"] is False
            and entries.keys() == cards["entrances"].keys()):
        raise ValueError("stale or unverified access evidence")
    for site, doors in cards["entrances"].items():
        if (set(entries[site]) != {d[0] for d in doors}
                or not all(type(v) is bool for v in entries[site].values())):
            raise ValueError("invalid entrance linkage")
    return entries


def attach(item, key, cities, places, compact):
    cards = load_cards(cities / key, places / key)
    if cards["region"] != key or cards["archive_sha256"] != item["archive_sha256"]:
        raise ValueError("card region mismatch")
    access = validated_access(places / key, cards, cities / key)
    if compact:
        w, s, e, n = item["bounds"]

        def inside(lon, lat):
            return w <= lon <= e and s <= lat <= n

        cards["places"] = {k: p for k, p in cards["places"].items() if inside(p["lon"], p["lat"])}
        addrs = {k: p for k, p in cards["addresses"].items() if inside(*p[:2])}
        streets = {}
        for a in addrs.values():
            if a[2] is not None:
                a[2] = streets.setdefault(cards["streets"][a[2]], len(streets))
        cards["addresses"], cards["streets"] = addrs, list(streets)
        cards["entrances"] = {k: [d for d in ds if inside(*d[1:3])] for k, ds in cards["entrances"].items()
                              if k in addrs or k in cards["places"]}
    cards["access"] = {k: {d[0]: access[k][d[0]] for d in v} for k, v in cards["entrances"].items()}
    item["cards"] = cards
    load_footprints(places / key, key, item, compact)
