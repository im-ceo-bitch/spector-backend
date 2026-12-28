#!/usr/bin/env python3
"""MAPS-05/06 private read model. Exact identifiers, no inferred address or curb.

Build offline from MAPS-18 and MAPS-04.2. Dependencies: osmium, pyarrow,
pmtiles 3.8.2 and mapbox-vector-tile 2.3.0. Reading a built snapshot only
requires the Python standard library. All coordinates are WGS84 [lon, lat].
"""
import argparse
from collections import Counter
import gzip
import io
import json
import math
from pathlib import Path
import re
import struct
import tempfile
import unicodedata
from urllib.parse import urlsplit, urlunsplit

from maps18_city import CITIES, load, profile, require, sha, write

OSM_ID = re.compile(r"(?:node|way|relation):[1-9][0-9]*")
CONTACT = re.compile(r"[@<>]|://|\b(?:www\.|t\.me/|tel:|wa\.me/)|(?:\d[\s().+/-]*){7}", re.I)
AD = re.compile(r"купить |заказать |бесплатная доставка|тел[.:]|call now|order now|free delivery|اتصل بنا|للتواصل|واتساب", re.I)
WEB_HOST = re.compile(r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,24}", re.I)
PRIVATE = {"private", "no", "permit", "restricted", "military", "residents", "employees"}
NO_CONTACT = {"settlement", "transport", "taxi_stand", "mapped_taxi_stand", "mapped_entrance",
              "entrance", "park", "fire_station", "police_station"}


def text(v, limit=120, *, label=False):
    if not isinstance(v, str) or len(v) > 512:
        return None
    if any(unicodedata.category(c) in ("Cc", "Cf", "Cs") for c in v):
        return None
    v = " ".join(v.split())
    if not v or len(v) > limit or CONTACT.search(v) or AD.search(v):
        return None
    if label and (len(v.split()) > 8 or not any(c.isalpha() for c in v)):
        return None
    return v


def phone(raw):
    if not raw or not re.fullmatch(r"\+?[0-9() .-]{7,32}", raw.strip()):
        return None
    s = re.sub(r"[^0-9]", "", raw)
    if 7 <= len(s) <= 15 and len(set(s)) > 1:
        return ("+" if raw.strip().startswith("+") else "") + s
    return None


def website(raw):
    if not raw or len(raw) > 256 or re.search(r'[\s<>"\\@]', raw) or not raw.isascii():
        return None
    try:
        u = urlsplit(raw)
        if (u.scheme not in ("http", "https") or not WEB_HOST.fullmatch(u.netloc)
                or u.netloc.lower().endswith((".local", ".invalid", ".example", ".test", ".internal", ".localhost"))):
            return None
        # Drop trackers, queries and fragments. Never open a URL during ingestion.
        return urlunsplit((u.scheme, u.netloc.lower(), u.path, "", ""))
    except ValueError:
        return None


def first(values, transform):
    for value in values or ():
        cleaned = transform(value)
        if cleaned:
            return cleaned
    return None


def inside(x, y, bounds):
    w, s, e, n = bounds
    return w <= x <= e and s <= y <= n


def obj_fields(v, bounds):
    p = v["coordinate"]
    lon, lat = round(p["lon"], 7), round(p["lat"], 7)
    require(inside(lon, lat, bounds), "outside city")
    return lon, lat


def checked(file, digest, limit):
    require(file.is_file() and not file.is_symlink() and 0 < file.stat().st_size <= limit
            and sha(file) == digest, f"unexpected bytes: {file.name}")
    return file


def tile_points(path, counts):
    from mapbox_vector_tile.Mapbox import vector_tile_pb2 as pb
    from pmtiles.reader import MmapSource, all_tiles
    found = {k: {} for k in ("addresses", "places", "overture_places")}
    with path.open("rb") as f:
        for (z, tx, ty), raw in all_tiles(MmapSource(f)):
            if z != 16:
                continue
            with gzip.GzipFile(fileobj=io.BytesIO(raw)) as gz:
                tile = gz.read(16*1024**2+1)
            require(0 < len(tile) <= 16*1024**2, "tile budget")
            mvt = pb.tile()
            mvt.ParseFromString(tile)
            for layer in mvt.layers:
                if layer.name not in found:
                    continue
                require(layer.extent == 4096, "bad MVT extent")
                for item in layer.features:
                    require(len(item.geometry) == 3 and item.geometry[0] == 9
                            and len(item.tags) % 2 == 0, "bad MVT point")
                    _, x, y = item.geometry
                    x = (x >> 1) ^ -(x & 1)
                    y = (y >> 1) ^ -(y & 1)
                    tags = {layer.keys[i]: layer.values[j].string_value
                            for i, j in zip(item.tags[::2], item.tags[1::2])}
                    key = tags["source_id" if layer.name == "overture_places" else "osm_id"]
                    if layer.name == "addresses":
                        # The tile point was already placed inside the polygon by
                        # the compiler. It is a display anchor, not a street door.
                        n = 2**z
                        lon = (tx+x/layer.extent)/n*360-180
                        lat = math.degrees(math.atan(math.sinh(math.pi*(1-2*(ty+y/layer.extent)/n))))
                        value = (round(lon, 7), round(lat, 7), tags["number"])
                    else:
                        value = tags["class"]
                    prior = found[layer.name].setdefault(key, value)
                    require(value == prior, "ambiguous tile identity")
    for key, table in found.items():
        require(0 < len(table) == counts[key], f"missing IDs in {key}")
    return found


def data_tags(path, wanted):
    import osmium
    targets = {"node": set(), "way": set(), "relation": set()}
    for key in wanted:
        require(OSM_ID.fullmatch(key), "invalid OSM identity")
        kind, n = key.split(":")
        targets[kind].add(int(n))
    selected = {}
    keys = {"access", "foot", "barrier", "entrance", "addr:housenumber", "addr:street",
            "addr:full", "website", "contact:website", "phone", "contact:phone", "opening_hours",
            "disused", "abandoned", "building", "construction", "addr:interpolation"}

    class Grab(osmium.SimpleHandler):
        def read(self, kind, obj):
            if obj.id in targets[kind]:
                selected[f"{kind}:{obj.id}"] = {t.k: t.v for t in obj.tags if t.k in keys}

        def node(self, obj):
            self.read("node", obj)

        def way(self, obj):
            self.read("way", obj)

        def relation(self, obj):
            self.read("relation", obj)
    Grab().apply_file(str(path))
    require(set(selected) == wanted, "OSM feature absent from selected source")
    return selected


def public(tags):
    return (not any(tags.get(k, "").lower() in PRIVATE for k in ("access", "foot"))
            and tags.get("building") not in ("construction", "demolished", "abandoned", "disused")
            and tags.get("construction", "no") == "no" and tags.get("disused") != "yes"
            and tags.get("abandoned") != "yes")


def addresses(points, tags, bounds):
    streets, rows = {}, {}
    for key, (lon, lat, number) in sorted(points.items()):
        source = tags[key]
        require(number == source.get("addr:housenumber", "").strip(), "wrong house number")
        if not public(source) or "addr:interpolation" in source or not inside(lon, lat, bounds):
            continue
        street = text(source.get("addr:street"))
        index = streets.setdefault(street, len(streets)) if street else None
        rows[key] = [lon, lat, index, number]
    return list(streets), rows


def entry_points(access, tags, bounds):
    blocked = {e["osm_id"] for e in access["blocked"]}
    entries, stands = {}, {}
    for e in access["entries"]:
        n = e["osm_id"]
        key = f"node:{n}"
        kind = e["kind"]
        source = tags[key]
        if not public(source) or n in blocked or source.get("barrier", "no") != "no":
            continue
        if not inside(e["coordinate"]["lon"], e["coordinate"]["lat"], bounds):
            continue
        lon, lat = obj_fields(e, bounds)
        if kind == "taxi_stand":
            stands[key] = dict(category="taxi_stand", name=None, lon=lon, lat=lat)
        elif (kind in ("entrance", "main_entrance") and
              source.get("entrance") in ("main", "yes", "staircase", "shop", "secondary", "public")):
            entries[n] = [key, lon, lat, kind]
    linked = {}
    for site in access["sites"]:
        site_id = site["place_id"]
        if not public(tags[site_id]):
            continue
        refs = [entries[i] for i in site["entrances"] if i in entries]
        if refs:
            linked[site_id] = sorted(refs, key=lambda r: (r[3] != "main_entrance", r[0]))
    return linked, stands


def poi(place, bounds, category):
    names = [place.get(k) for k in ("name", "name_ar", "name_en")]
    names.extend(place.get("names_by_locale", {}).values())
    labels = list(dict.fromkeys(t for n in names if (t := text(n, 58, label=True))))
    if not labels:
        return None
    x, y = obj_fields(place, bounds)
    result = dict(name=labels[0], lon=x, lat=y, category=category)
    if len(labels) > 1:
        result["aliases"] = labels[1:]
    return result


def enrich(p, phones, websites, hours=None, address=None):
    if p["category"] not in NO_CONTACT:
        infos = {"phone": first(phones, phone), "website": first(websites, website), "hours": text(hours, 100)}
        p.update((k, v) for k, v in infos.items() if v)
    if a := text(address, 160):
        p["address_text"] = a


def osm_places(city, ids, tags, bounds, stands):
    from maps04b_web_index import city_places
    places = stands.copy()
    for q, x, y, kind in city_places(city, city.name):
        k = q["id"]
        if k not in ids or not inside(x, y, bounds) or not public(tags[k]):
            continue
        if kind == "taxi_stand" and k not in stands:
            continue
        p = poi(q, bounds, kind)
        if not p:
            continue
        source = tags[k]
        enrich(p, [source.get(s) for s in ("contact:phone", "phone")],
               [source.get(s) for s in ("contact:website", "website")],
               source.get("opening_hours"), source.get("addr:full"))
        places[k] = p
    return places


def overture_places(path, overlay, visible, bounds, country):
    import pyarrow.parquet as pq
    selected = {}
    for entry in overlay["entries"]:
        raw = entry["place"]["id"]
        require(raw.startswith("overture:"), "wrong overlay namespace")
        key = raw.removeprefix("overture:")
        require(key not in selected, "duplicate overlay identity")
        selected[key] = entry
    require(set(selected) == set(visible), "MVT and overlay disagree")
    places, seen = {}, set()
    cols = ["id", "geometry", "basic_category", "addresses", "phones", "websites",
            "operating_status", "sources"]
    for part in pq.ParquetFile(path).iter_batches(columns=cols, batch_size=1024, use_threads=False):
        for row in part.to_pylist():
            key = row["id"]
            if key not in selected:
                continue
            require(key not in seen and row["sources"] and all(
                s and s.get("license") == "CDLA-Permissive-2.0" for s in row["sources"]),
                "duplicate or unapproved source")
            seen.add(key)
            source = selected[key]
            q = source["place"]
            geom = row["geometry"]
            require(len(geom) == 21 and geom[:5] == bytes.fromhex("0101000000"), "invalid POI point")
            x, y = struct.unpack("<dd", geom[5:])
            require(abs(q["coordinate"]["lon"]-x) < 1e-6 and abs(q["coordinate"]["lat"]-y) < 1e-6,
                    "overlay coordinate mismatch")
            if row["operating_status"] not in (None, "open"):
                continue
            p = poi(q, bounds, row["basic_category"] or q["category"])
            if not p:
                continue
            p["provider"] = source["provider_attribution"]
            known = [a.get("freeform") for a in (row["addresses"] or [])
                     if a and a.get("country") in (None, country) and a.get("freeform")]
            enrich(p, row["phones"], row["websites"], address=known[0] if len(set(known)) == 1 else None)
            places[key] = p
    require(seen == set(selected), "missing Overture source")
    return places


def validate_scope(d, m):
    require(d["schema"] == 1 and d["region"] == m["pin"]["region_id"]
            and d["archive_sha256"] == m["objects"]["tiles"]["sha256"]
            and d["graph_sha256"] == m["pin"]["graph_sha256"], "card scope mismatch")


def load_cards(city_dir, cards_dir):
    """cards_dir is the single city's directory holding cards-audit.json."""
    manifest = load(city_dir / "city.json")
    audit = load(cards_dir / "cards-audit.json")
    validate_scope(audit, manifest)
    require(audit["object_hashes"] == {k: manifest["objects"][k]["sha256"]
            for k in ("gazetteer", "access", "overlay", "tiles")}, "stale card binding")
    cards = load(checked(cards_dir / "cards.json", audit["sha256"], 32 * 1024**2))
    validate_scope(cards, manifest)
    return cards


def build(city, pbf, parquet, output):
    cfg = profile(city.name)
    manifest = load(city / "city.json")
    require(manifest["pin"]["region_id"] == city.name and manifest["bounds"] == cfg["bounds"],
            "invalid city profile")
    pbf = checked(pbf, cfg["osm"]["output_sha256"], 96 * 1024**2)
    parquet = checked(parquet, cfg["overture"]["poi_sha256"], 64 * 1024**2)
    paths = {}
    for role, filename in dict(tiles="city.pmtiles", overlay="overlay.json", access="access.json",
                               gazetteer="gazetteer.json").items():
        ref = manifest["objects"][role]
        require(ref["path"] == filename, "unexpected object path")
        paths[role] = checked(city / "objects" / filename, ref["sha256"], 192 * 1024**2)
    m = manifest["pin"]
    bounds = manifest["bounds"]
    decoded = load(city / "reports/decoded.json")
    require(decoded["archive_sha256"] == manifest["objects"]["tiles"]["sha256"], "tile audit mismatch")
    print(city.name, "MVT", flush=True)
    points = tile_points(paths["tiles"], decoded["distinct_source_ids_at_max_zoom"])
    access = load(paths["access"])
    overlay = load(paths["overlay"])
    require(overlay["region"] == city.name == access["source"]["region"]
            and overlay["release"] == m["map_release"] == access["source"]["map_release"]
            and overlay["graph_sha256"] == access["graph_sha256"] == m["graph_sha256"]
            and overlay["manifest_sha256"] == access["source"]["manifest_sha256"]
            == manifest["source_manifest_sha256"]
            and overlay["bounds"] == access["bounds"] == bounds
            and overlay["gazetteer_sha256"] == access["gazetteer_sha256"], "mixed release")
    selected = set(points["places"]) | set(points["addresses"])
    selected.update(f'node:{v["osm_id"]}' for v in access["entries"])
    selected.update(v["place_id"] for v in access["sites"])
    print(city.name, "OSM", len(selected), flush=True)
    tags = data_tags(pbf, selected)
    streets, rows = addresses(points["addresses"], tags, bounds)
    linked, stands = entry_points(access, tags, bounds)
    del access
    places = osm_places(city, points["places"], tags, bounds, stands)
    del tags
    print(city.name, "Overture", flush=True)
    overture = overture_places(parquet, overlay, points["overture_places"], bounds, manifest["country_iso"])
    places.update(overture)
    common = dict(schema=1, region=city.name, archive_sha256=decoded["archive_sha256"],
                  graph_sha256=m["graph_sha256"])
    data = dict(common, streets=streets, addresses=rows, places=places, entrances=linked)
    counts = dict(addresses=len(rows), street_number=sum(a[2] is not None for a in rows.values()),
                  distinct_streets=len(streets), places=len(places), osm_places=len(places)-len(overture),
                  overture_places=len(overture), entrances=sum(len(e) for e in linked.values()),
                  linked_sites=len(linked), taxi_stands=len(stands),
                  **{k:sum(k in p for p in places.values()) for k in
                     ("address_text", "phone", "website", "hours")})
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output) as tmp:
        folder = Path(tmp)
        path = folder / "cards.json"
        path.write_text(json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                                   allow_nan=False), encoding="utf-8")
        require(path.stat().st_size <= 32*1024**2, "card budget")
        audit = dict(common, counts=counts, sha256=sha(path), bytes=path.stat().st_size,
                     sources=load(city / "inputs/manifest.json")["inputs"],
                     rules=dict(verified_addresses=False, phone_verified=False,
                                authorized_pickups=False, mapped_entrances_only=True,
                                matched_by="same source ID only", address_text="unverified",
                                anchor_precision="MVT z16 coordinates for number points"),
                     by_category=Counter(p["category"] for p in places.values()),
                     object_hashes={k:manifest["objects"][k]["sha256"] for k in paths})
        write(folder / "cards-audit.json", audit)
        for f in ("cards.json", "cards-audit.json"):
            (folder / f).replace(output / f)
    print(city.name, counts, audit["bytes"], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("cities", "osm", "overture", "output"):
        parser.add_argument("--"+key, type=Path, required=True)
    parser.add_argument("--city", choices=CITIES)
    args = parser.parse_args()
    for key in ([args.city] if args.city else CITIES):
        build(args.cities / key, args.osm / (key+".osm.pbf"),
              args.overture / key / "places-cdla.parquet", args.output / key)
        load_cards(args.cities / key, args.output / key)


if __name__ == "__main__":
    main()
