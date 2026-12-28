"""Offline search and card tables for the regional Spector Atlas MBTiles."""

import json
import re
import sqlite3
import unicodedata
from itertools import chain

from maps04b_web_index import country_places, create_index, labels

# Keep the query normalization in the Swift reader aligned with this index.
_LATIN = dict(zip("абвгдеёжзийклмнопрстуфхцчшъьэюяўғқҳы",
                  "a b v g d e yo j z i y k l m n o p r s t u f x ts ch sh _ _ e yu ya o g q h i".split(),
                  strict=True))
_TRANSLATION = str.maketrans({k: v.replace("_", "") for k, v in _LATIN.items()})
_OMIT = frozenset("'‘’ʻʼ‛\u0060ـ")
_STREET = frozenset(("kochasi", "kocha", "ul", "ulitsa", "dom", "street", "شارع"))

SCHEMA = """
CREATE TABLE cards (
  id TEXT UNIQUE NOT NULL, kind TEXT NOT NULL, title TEXT NOT NULL,
  lon REAL NOT NULL, lat REAL NOT NULL, source TEXT NOT NULL,
  street TEXT, number TEXT, phone TEXT, website TEXT, hours TEXT,
  address_text TEXT, aliases TEXT NOT NULL, rid INTEGER PRIMARY KEY
);
CREATE TABLE terms (
  term TEXT NOT NULL, card INTEGER NOT NULL REFERENCES cards(rid),
  PRIMARY KEY(term, card)
) WITHOUT ROWID;
CREATE TABLE doors (
  site_id TEXT NOT NULL, id TEXT NOT NULL, lon REAL NOT NULL, lat REAL NOT NULL,
  kind TEXT NOT NULL, linked INTEGER NOT NULL CHECK (linked IN (0,1)),
  PRIMARY KEY(site_id,id)
) WITHOUT ROWID;
"""


def normalize(value):
    s = unicodedata.normalize("NFKD", value.lower().translate(_TRANSLATION))
    out = []
    for i, c in enumerate(s):
        if c in _OMIT or unicodedata.category(c).startswith("M"):
            continue
        if c.isdecimal():
            out.append(str(unicodedata.decimal(c)))
        elif c.isalpha():
            out.append(c)
        elif c in "/-" and out and out[-1].isdecimal() and i+1 < len(s) and s[i+1].isalnum():
            out.append(c)
        elif out and out[-1] != " ":
            out.append(" ")
    return "".join(out).strip()


def term_set(title, aliases, street, number, prose, address_only):
    # Do not generate suffix-stripped numbers or parse a provider's free text
    # as the address of the surrounding polygon.
    terms = {normalize(v) for v in aliases}
    if not address_only:
        terms.add(normalize(title))
    if street and number:
        name = normalize(street)
        short = " ".join(t for t in name.split() if t not in _STREET)
        n = normalize(number)
        if name and n:
            terms.add(name + " " + n)
            if short:
                terms.add(short + " " + n)
    if prose:
        terms.add(normalize(prose))
    return sorted(terms - {""})


def named_rows(key, cities, overview, bounds):
    ids = {}
    if key == "sa-national":
        # The country layer uses short OSM names (e.g. n123). Resolve the
        # actual key, not a row offset or a similarly named nearby settlement.
        for p, lon, lat, kind in country_places(overview):
            names = labels(p)
            if names:
                ids.setdefault((names[0].casefold(), kind, round(lon, 7), round(lat, 7)), p["osm_id"])
    for i, row in enumerate(create_index(key, cities, overview, bounds)):
        title, lon, lat, kind, aliases, *exact = row
        if exact:
            ident, = exact
        elif kind == "road":
            ident = f"local:road:{i}"
        else:
            ident = ids[(title.casefold(), kind, lon, lat)]
        yield ident, (title, lon, lat, kind, aliases)


def inside(lon, lat, bounds):
    return bounds[0] <= lon <= bounds[2] and bounds[1] <= lat <= bounds[3]


def insert_cards(db: sqlite3.Connection, index, data, bounds):
    names = dict(index)
    places = data.get("places", {})
    addresses = data.get("addresses", {})
    streets = data.get("streets", [])
    # A single object may be both a POI and an address. Keep the source ID
    # unique and attach only that object's own fields and entrance links.
    for ident in dict.fromkeys(chain(names, places, addresses)):
        p = places.get(ident, {})
        a = addresses.get(ident)
        title, lon, lat, kind, aliases = names.get(ident, (None, None, None, None, []))
        if p:
            title = p.get("name") or title
            lon, lat, kind = p["lon"], p["lat"], p["category"]
            aliases = [*aliases, *p.get("aliases", [])]
        street = number = None
        if a:
            if a[2] is not None:
                street = streets[a[2]]
            number = a[3]
            if not kind:
                lon, lat, kind = a[0], a[1], "address"
                title = f"{street}, {number}" if street else number
        if not title:
            if kind != "taxi_stand":
                raise ValueError(f"missing title {ident}")
            title = "Taxi stand"
        if not inside(lon, lat, bounds):
            raise ValueError(f"outside card {ident}")
        aliases = list(dict.fromkeys(v for v in aliases if v and v != title))
        provider = p.get("provider") or "OpenStreetMap"
        prose = p.get("address_text")
        cur = db.execute("INSERT INTO cards VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,NULL)", (
            ident, kind, title, lon, lat, provider, street, number, p.get("phone"), p.get("website"),
            p.get("hours"), prose, json.dumps(aliases, ensure_ascii=False, separators=(",", ":"))))
        keys = term_set(title, aliases, street, number, prose, kind == "address")
        db.executemany("INSERT INTO terms VALUES (?,?)", ((term, cur.lastrowid) for term in keys))
    db.execute("CREATE INDEX cards_lat_lon ON cards(lat,lon)")
    for site, doors in data.get("entrances", {}).items():
        for ident, lon, lat, kind in doors:
            linked = data["access"][site][ident]
            if (not inside(lon, lat, bounds) or not re.fullmatch(r"node:[1-9][0-9]*", ident)
                    or kind not in ("entrance", "main_entrance") or type(linked) is not bool):
                raise ValueError("invalid mapped entrance")
            db.execute("INSERT INTO doors VALUES (?,?,?,?,?,?)", (site, ident, lon, lat, kind, linked))
    return {name: db.execute("SELECT count(*) FROM " + name).fetchone()[0]
            for name in ("cards", "terms", "doors")}
