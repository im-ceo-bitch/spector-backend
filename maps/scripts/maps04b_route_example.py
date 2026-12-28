"""Generate one offline diagnostic road line per city. No ETA or pickup authorization."""
import json
from pathlib import Path
import subprocess
import tempfile

from maps18_city import ROOT, load, require, sha

CASES = ROOT / "maps" / "regions" / "maps18"
EXAMPLES = {
    "uz-tashkent": ("oybek", "Район метро «Ойбек»", "TAS access road", "TAS"),
    "sa-riyadh-ruh": ("olaya", "Район Аль-Олайя", "RUH terminal 1 approach", "RUH"),
}


def example(city_dir: Path) -> dict:
    """Return only the snapped road geometry, distance, names and graph pin."""
    city = load(city_dir / "city.json")
    pin = city["pin"]
    region = pin["region_id"]
    require(region in EXAMPLES, "no airport example for this region")
    key, name, approach, code = EXAMPLES[region]
    graph = city_dir / "objects" / "graph.zst"
    obj = city["objects"]["graph"]
    require(obj["path"] == graph.name and graph.stat().st_size == obj["bytes"]
            and sha(graph) == obj["sha256"], "graph file mismatch")
    lon, lat = load(CASES / "route-anchors.json")[region][key]
    roads = load(CASES / "airport-approaches.json")[region]
    (road,) = [r for r in roads if r["area"] == approach]
    request = dict(origin=dict(lon=lon, lat=lat),
                   destination=dict(lon=road["lon"], lat=road["lat"]))
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "request.json"
        path.write_text(json.dumps(request), encoding="utf-8")
        route = json.loads(subprocess.check_output(
            [ROOT / "target/release/spector-routing", "route", graph, "--request", path,
             "--max-expanded", "600000", "--max-examined", "4000000"], timeout=120))
    require(route["graph_sha256"] == pin["graph_sha256"]
            and route["graph_profile"] == pin["graph_profile"]
            and route["source"]["region"] == region
            and route["source"]["map_release"] == pin["map_release"], "route pin mismatch")
    require(route["segments"] and 0 < route["distance_m"] < 100_000
            and 0 <= route["origin_snap"]["distance_m"] <= 80
            and 0 <= route["destination_snap"]["distance_m"] <= 1,
            "airport approach not reached")
    coordinates = [[p["lon"], p["lat"]] for p in route["geometry"]]
    west, south, east, north = city["bounds"]
    require(len(coordinates) >= 2 and all(west <= x <= east and south <= y <= north
                                          for x, y in coordinates), "invalid city geometry")
    return dict(coordinates=coordinates, distance_m=round(route["distance_m"], 1),
                from_name=name, to_name=f"Подъезд к аэропорту {code}",
                graph_sha256=route["graph_sha256"])
