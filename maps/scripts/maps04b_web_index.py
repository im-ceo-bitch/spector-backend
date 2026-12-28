"""Prepare a public-name-only search index for the MAPS-04.2 offline viewer.

Each row is [observed name, longitude, latitude, category, localized aliases, optional city ID].
Search anchors are mapped points, not arrival, navigation or pickup suggestions.
"""
import hashlib
import json
import math
from pathlib import Path
import re
import unicodedata

# Deliberately exclude entrances, addresses and unspecified buildings ("other").
CITY_TYPES = {"road", "settlement", "airport", "transport", "taxi_stand",
              "hotel", "hospital", "shopping", "worship"}
COUNTRY_TYPES = {"city", "town", "village", "hamlet"}
CONTACT = re.compile(r"[@<>]|://|\b(?:www\.|t\.me/|tel:|wa\.me/)|(?:\d[\s().+/-]*){7}", re.I)


def labels(place):
    """Never use free-form notes, ref, address, contact or operator fields."""
    names = [place.get(k) for k in ("name", "name_ar", "name_en")]
    names.extend(place.get("names_by_locale", {}).values())
    seen = {}
    for value in names:
        if not value:
            continue
        name = " ".join(unicodedata.normalize("NFC", value).split())
        if not 1 <= len(name) <= 120 or CONTACT.search(name) or not any(c.isalpha() for c in name):
            continue
        if any(unicodedata.category(c) in ("Cc", "Cf") for c in name):
            continue
        seen.setdefault(name.casefold(), name)
    return list(seen.values())


def verified(path, digest):
    if path.is_symlink() or path.stat().st_size > 256 * 1024 * 1024:
        raise ValueError("unexpected search source")
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError("search source checksum mismatch")
    return raw.decode("utf-8")


def city_places(city, region):
    manifest = json.loads((city / "city.json").read_bytes())
    if manifest["pin"]["region_id"] != region:
        raise ValueError("wrong search region")
    digest = manifest["objects"]["gazetteer"]["sha256"]
    source = verified(city / "objects/gazetteer.json", digest)
    # Read the immutable Rust v2 serialization one record at a time. Materializing
    # all 180k nested records here would duplicate a large, mostly unused index.
    header = re.search(r'"places"\s*:\s*\[', source)
    if not header:
        raise ValueError("missing place records")
    meta = json.loads(source[:header.end()] + "]}}")["gazetteer"]
    if meta["schema_version"] != 2 or meta["source"]["region"] != region:
        raise ValueError("unexpected gazetteer")
    decoder = json.JSONDecoder()
    pos = header.end()
    for i in range(meta["stats"]["indexed_places"]):
        separator = re.compile(r"\s*,\s*" if i else r"\s*").match(source, pos)
        if not separator:
            raise ValueError("truncated gazetteer")
        place, pos = decoder.raw_decode(source, separator.end())
        if place["category"] in CITY_TYPES:
            point = place["coordinate"]
            yield place, point["lon"], point["lat"], place["category"]
    if not source[pos:].lstrip().startswith("]"):
        raise ValueError("gazetteer count mismatch")


def country_places(overview):
    manifest = json.loads((overview / "manifest.json").read_bytes())
    if manifest["source"]["country"] != "SA":
        raise ValueError("wrong overview country")
    source = verified(overview / "places.jsonl", manifest["sha256"]["places.jsonl"])
    lines = source.splitlines()
    if len(lines) != manifest["audit"]["checked_settlements"]:
        raise ValueError("settlement count mismatch")
    for line in lines:
        place = json.loads(line)
        if place["class"] not in COUNTRY_TYPES:
            raise ValueError("unexpected settlement type")
        yield place, *place["position"], place["class"]


def road_anchor(points):
    """Select an observed segment anchor closest to this street's local mean."""
    x = sum(p[0] for p in points) / len(points)
    y = sum(p[1] for p in points) / len(points)
    scale = math.cos(math.radians(y))
    return min(points, key=lambda p: ((p[0]-x)*scale)**2 + (p[1]-y)**2)


def create_index(region: str, cities: Path, overview: Path, bounds: list) -> list:
    west, south, east, north = bounds
    if not (-180 <= west < east <= 180 and -90 <= south < north <= 90):
        raise ValueError("invalid search bounds")
    if region == "sa-national":
        records = country_places(Path(overview))
    elif region in {"sa-riyadh-ruh", "uz-tashkent"}:
        records = city_places(Path(cities) / region, region)
    else:
        raise ValueError("unknown search region")
    rows, roads, seen = [], {}, set()
    for place, lon, lat, category in records:
        lon, lat = round(lon, 7), round(lat, 7)
        if not (west <= lon <= east and south <= lat <= north):
            continue
        names = labels(place)
        if not names:
            continue
        name, *aliases = names
        if category == "road":
            points, translations = roads.setdefault(name.casefold(), ([], {}))
            points.append((lon, lat))
            for label in names:
                translations.setdefault(label.casefold(), label)
        else:
            key = (name.casefold(), category, lon, lat)
            if key not in seen:
                rows.append([name, lon, lat, category, aliases] + ([place["id"]] if category in CITY_TYPES else []))
                seen.add(key)
    for points, translations in roads.values():
        name, *aliases = translations.values()
        rows.append([name, *road_anchor(points), "road", aliases[:6]])
    return rows
