#!/usr/bin/env python3
"""Offline MAPS-17 guard for reviewed production Rust geography dependencies.

Track exact literals/identifiers with a per-file occurrence budget. A second
copy in the same adapter is not automatically approved. Tests and comments
are ignored. This is a source-level regression check, not a Rust parser,
runtime validation, or proof that all regional assumptions were removed.
"""
from collections import Counter
from pathlib import Path
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]
MAPS = {
    "map-data", "road-graph", "routing", "route-matrix", "geocoding",
    "maps-delivery", "telemetry", "traffic", "eta", "server", "api", "storage",
}
# These belong to the pre-existing Saudi Mobility V1 domain. No Maps library
# or V2 adapter may directly call Coordinate::in_saudi_envelope().
V1_ADAPTERS = {
    "api/mobile/intelligence.rs": 3, "demand/lib.rs": 1, "fleet/lib.rs": 1,
    "mobile/lib.rs": 1, "mobility/lib.rs": 2, "simulation/model.rs": 1,
    "storage/demand.rs": 1, "trip/lib.rs": 1,
    # Existing scoped KSA Core fare/positioning and Lab Riyadh-only fixtures.
    # These are not Maps V2 geography; keep precise occurrence budgets, not global exclusions.
    # CORE-07.2 dynamic_pricing_shadow_v1: ZoneBounds::contains checks two corners
    # and one point for the closed Saudi-only Market enum. No V2 request paths.
    "pricing/marketplace/mod.rs": 3,
    "pricing/intelligence.rs": 2, "simulation/spatial.rs": 1,
    "storage/demand/positioning.rs": 4,
}
# Legacy artifact loaders, immutable wire names, V1 wrappers and validation
# messages. The search country check gates Saudi short-address parsing.
REVIEWED = {
    # Explicit per-country address grammars only. No regional default in the search engine.
    "map-data/address.rs": ['"SA"', '"UZ"', 'Self::legacy'],
    "road-graph/model.rs": ["saudi-taxi-v1", "in_saudi_envelope", "legacy_contains"],
    "road-graph/region.rs": ["legacy_contains", "legacy_bounds"] + ["LEGACY_ENVELOPE"] * 3
                            + ["Self::legacy"] * 2,
    "road-graph/builder.rs": ["RegionContext::legacy"],
    "routing/model.rs": ["saudi-taxi-static-v1", "saudi-taxi-speed-overlay-v1"],
    "geocoding/model.rs": ["saudi-geocoding-pickup-v1", "saudi-search-v2",
                            "saudi-pickup-v2", "RegionContext::legacy"],
    "geocoding/overlay.rs": ["saudi-search-overlay-v1"],
    "geocoding/access.rs": ["saudi-pickup-access-v1"],
    "geocoding/search.rs": ['"SA"'],
    "geocoding/fusion.rs": ["RegionContext::legacy"],
    # MAPS-04.2: one palette selection by declared country code. The other
    # five pairs are pixel widths or zoom/opacity and zoom/icon-size stops.
    # Keep exact occurrence budgets. No routing or service-area coordinates.
    "maps-delivery/style/premium.rs": [
        '2.2,1.0', '4.1,2.0', '7.8,4.0', '"SA"', '16.8,0.94', '14.5,0.64',
    ],
    "maps-delivery/model.rs": ["saudi-vector-basemap-v1", "RegionContext::legacy"],
    "telemetry/lib.rs": ["RegionContext::legacy"] * 4 + ["Saudi"] * 2,
    "traffic/lib.rs": ["saudi-fleet-same-edge-v1"],
    "eta/lib.rs": ["saudi-eta-frozen-current-v1", "Saudi"],
    "server/main.rs": ["saudi-search-v2", "saudi-pickup-v2"],
    # Existing CORE-05 calibration SQL/field name and the legacy mobile sandbox identifier.
    "storage/eta_decisions.rs": ["saudi"] * 8,
    "api/mobile.rs": ["ksa"],
    # Fallbacks for verified policy-less graph schema 1 only.
    "server/maps/release.rs": ['"SA"', "Asia/Riyadh"],
}
# Mask comments and locate explicitly test-only Rust items. Keep newlines to
# report original source positions and resume after a test module's closing }.
LEX = re.compile(
    r'//[^\n]*|/\*|r(?P<hashes>\#*)"[^\0]*?"(?P=hashes)|"(?:\\.|[^"\\])*"|'
    r"'(?:\\.|[^'\\\n])'", re.S)
COMMENT = re.compile(r'/\*|\*/')
TEST_ATTR = re.compile(r'#\s*\[\s*(?:cfg\s*\(\s*test\s*\)|(?:\w+::)?test)\s*\]')


def blank(text):
    return re.sub(r'[^\n]', ' ', text)


def production(source):
    code, structure = [], []
    pos = 0
    while match := LEX.search(source, pos):
        for stream in (code, structure):
            stream.append(source[pos:match.start()])
        end = match.end()
        if match.group() == "/*":
            depth = 1
            while depth:
                part = COMMENT.search(source, end)
                if not part:
                    raise ValueError("unterminated block comment")
                depth += 1 if part.group() == "/*" else -1
                end = part.end()
        piece = source[match.start():end]
        masked = blank(piece)
        code.append(masked if piece.startswith("/") else piece)
        structure.append(masked)
        pos = end
    code = "".join(code) + source[pos:]
    structure = "".join(structure) + source[pos:]
    pos = 0
    while match := TEST_ATTR.search(structure, pos):
        depth = 0
        for i in range(match.end(), len(structure)):
            ch = structure[i]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
            if depth == 0 and ch in "};":
                pos = i + 1
                code = code[:match.start()] + blank(code[match.start():pos]) + code[pos:]
                break
        else:
            raise ValueError("unterminated test-only item")
    return code


# Mixed-case Uzbek language aliases (e.g. lower-case "uz") are locale data,
# not country selection. Guard fixed country/default timezone selection, city
# names, policy identifiers, coordinate literals and legacy bounding boxes.
LEGACY = (r'in_saudi_envelope|legacy_contains|LEGACY_ENVELOPE|(?:RegionContext|Self)\s*::\s*legacy\b|'
          r'RegionContext\s*::\s*new\s*\(\s*None\s*\)')
GEO = re.compile(
    LEGACY + r'|"SA"|"UZ"|Asia/(?:Riyadh|Tashkent)|'
    r'(?i:saudi(?:-[a-z0-9-]+)?|riyadh|jedda[h]?|makkah|madinah|tashkent|uzbekistan|'
    r'(?<![a-z])(?:ruh|jed|med|tas|kafd|ksa)(?![a-z]))|'
    r'(?P<extent>\[\s*33(?:\.0*)?\s*,\s*15(?:\.0*)?\s*,\s*57(?:\.0*)?\s*,\s*34(?:\.0*)?\s*,?\s*\])|'
    r'(?<![\w.])(?:33(?:\.0*)?\s*\.\.=\s*57|15(?:\.0*)?\s*\.\.=\s*34)\b|'
    r'(?<![\w.])(?:24|46|39|21|41|69)\.\d{2,}\b|'
    r'\b(?:lat|lon|latitude|longitude|west|east|south|north)\b\s*(?::|[<>]=?|==?)\s*-?[1-9]\d{0,2}(?:\.\d*)?\b|'
    r'(?<![\w.])-?[1-9]\d{0,2}\.\d*[1-9]\d*\s*,\s*-?\d{1,3}\.\d+\b'
)


def scan(source, maps):
    code = production(source)
    for match in (GEO if maps else re.compile(LEGACY)).finditer(code):
        key = "legacy_bounds" if match.lastgroup == "extent" else re.sub(r'\s+', '', match.group())
        # Global WGS84 limits and antimeridian splitting are not regional.
        if (re.fullmatch(r'(?:lon|longitude|west|east)[<>]=?-?180(?:\.0*)?', key)
                or re.fullmatch(r'(?:lat|latitude|north|south)[<>]=?-?90(?:\.0*)?', key)):
            continue
        yield code.count("\n", 0, match.start()) + 1, key


def main():
    blocked, inventory = [], []
    checked = set()
    files = 0
    for path in sorted(p for member in tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["members"] for p in (ROOT / member / "src").rglob("*.rs")):
        rel = path.relative_to(ROOT)
        crate = rel.parts[1][len("spector-"):]
        parts = rel.parts[3:]
        if 'tests' in parts or parts[-1] == 'tests.rs':
            continue
        files += 1
        checked.add(crate)
        name = '/'.join([crate, *parts])
        allowed = Counter(REVIEWED.get(name, []))
        allowed["in_saudi_envelope"] += V1_ADAPTERS.get(name, 0)
        maps = crate in MAPS or "maps" in crate or crate.startswith("map-")
        for line, key in scan(path.read_text(encoding="utf-8"), maps):
            entry = f"{rel}:{line}  {key}"
            if allowed[key] > 0:
                allowed[key] -= 1
                reason = "V1 adapter" if name in V1_ADAPTERS else "reviewed compatibility"
                inventory.append(f"[{reason}] {entry}")
            else:
                blocked.append(entry)
    if MAPS - checked:
        blocked.append(f"Missing production source scopes: {sorted(MAPS - checked)}")
    print(f"{files} Rust production source files. Reviewed references: {len(inventory)}")
    print("\n".join(inventory))
    if blocked:
        print("Unreviewed geography dependency or missing scope:", *blocked, sep="\n", file=sys.stderr)
        return 1
    print("PASS: no new tracked geography literals or legacy calls in audited scopes.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
