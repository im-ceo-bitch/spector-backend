#!/usr/bin/env python3
"""Generate deterministic rectangular analytical zones from a *verified* OSM graph envelope.
No routing or official boundaries are inferred. Operator must first validate graph using Rust CLI.
Python uses system zstd; no Python packages required. One regional snapshot at a time.
"""
import argparse
import hashlib
import json
import math
import pathlib
import re
import subprocess

MAX_GRAPH_BYTES = 2 * 1024**3
LEGACY_BOUNDS = (33., 15., 57., 34.)
REGIONAL_PROFILES = {
    "regional-taxi-mapped-v2": "osm-taxi-conservative-v1",
    "regional-motorcar-mapped-v2": "osm-motorcar-conservative-v1",
}


def valid_box(b):
    return (len(b) == 4 and all(type(x) in (int, float) and math.isfinite(x) for x in b)
            and -180 <= b[0] < b[2] <= 180 and -85.05112878 <= b[1] < b[3] <= 85.05112878
            and b[2]-b[0] < 180)


def contains_box(outer, b):
    return outer[0] <= b[0] and outer[1] <= b[1] and b[2] <= outer[2] and b[3] <= outer[3]


def region_coverage(graph, bounds):
    """Rust validates topology and graph identity. Here reject unsupported
    policy combinations and extract only service coverage, never the halo."""
    if not valid_box(bounds):
        raise ValueError("invalid catalog extent")
    schema = graph["schema_version"]
    policy = graph.get("region_policy")
    if type(schema) is not int:
        raise ValueError("invalid graph schema")
    if schema == 1 and graph["profile"] == "saudi-taxi-v1" and policy is None:
        if not contains_box(LEGACY_BOUNDS, bounds):
            raise ValueError("extent outside legacy Saudi graph")
        return None
    if (schema != 2 or not isinstance(policy, dict) or policy.get("schema_version") != 1
            or graph["profile"] not in REGIONAL_PROFILES
            or policy.get("access_model") != REGIONAL_PROFILES[graph["profile"]]
            or policy["region_id"] != graph["source"]["region"]
            or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}", policy["region_id"])):
        raise ValueError("unsupported graph or mismatched regional policy")
    outer = policy["graph_bounds"]
    if not valid_box(outer) or not contains_box(outer, bounds):
        raise ValueError("catalog outside pinned graph extent")
    if not 1 <= len(policy["coverage"]) <= 128:
        raise ValueError("invalid service polygon count")
    polygons = []
    total = 0
    for polygon in policy["coverage"]:
        if not 1 <= len(polygon) <= 32:
            raise ValueError("invalid service rings")
        rings = []
        for ring in polygon:
            total += len(ring)
            if (total > 50_000 or not 4 <= len(ring) <= 8192 or ring[0] != ring[-1]):
                raise ValueError("invalid service ring length or closure")
            points = [(p["lon"], p["lat"]) for p in ring]
            if not all(outer[0] <= x <= outer[2] and outer[1] <= y <= outer[3] for x, y in points):
                raise ValueError("service ring outside graph")
            rings.append(list(zip(points, points[1:])))
        polygons.append(rings)
    return polygons


def enters_cell(a, b, box):
    """A segment intersects the open cell if both axis intervals overlap
    in its parameter domain. Shared grid/coverage boundaries are allowed."""
    low, high = 0., 1.
    for i in (0, 1):
        delta = b[i] - a[i]
        if not delta:
            if not box[i] < a[i] < box[i+2]:
                return False
            continue
        t0, t1 = (box[i] - a[i]) / delta, (box[i+2] - a[i]) / delta
        low = max(low, min(t0, t1))
        high = min(high, max(t0, t1))
        if low >= high:
            return False
    return True


def covered(box, polygons):
    """Whole grid cells only. For a validated polygon, membership is
    constant throughout an open cell if no boundary enters its interior.
    This excludes holes and concavities even when all four corners fit.
    SpatialEngine still independently checks every output polygon in Rust."""
    if polygons is None:
        return True
    cx, cy = (box[0]+box[2]) / 2, (box[1]+box[3]) / 2
    def inside(ring):
        hit = False
        for (x, y), (u, v) in ring:
            if (y > cy) != (v > cy) and cx < (u - x) * (cy - y) / (v - y) + x:
                hit = not hit
        return hit
    for polygon in polygons:
        if not inside(polygon[0]) or any(inside(hole) for hole in polygon[1:]):
            continue
        if not any(enters_cell(a, b, box) for ring in polygon for a, b in ring):
            return True
    return False


def load_graph(path):
    if path.suffix == ".zst":
        # Stream decoded bytes and bound memory input; regional operator-only workflow.
        with subprocess.Popen(["zstd", "-q", "-d", "-c", str(path)], stdout=subprocess.PIPE) as proc:
            raw = proc.stdout.read(MAX_GRAPH_BYTES + 1)
            if len(raw) > MAX_GRAPH_BYTES:
                proc.kill()
                raise ValueError("graph exceeds input budget")
            if proc.wait():
                raise ValueError("zstd failed")
    else:
        with path.open("rb") as f:
            raw = f.read(MAX_GRAPH_BYTES + 1)
        if len(raw) > MAX_GRAPH_BYTES:
            raise ValueError("graph exceeds input budget")
    return json.loads(raw)

def generate(env, expected_graph_sha, bounds, step, release):
    if not re.fullmatch(r"[0-9a-f]{64}", expected_graph_sha) or env["sha256"] != expected_graph_sha:
        raise ValueError("graph header mismatch; use validated graph")
    graph = env["graph"]
    polygons = region_coverage(graph, bounds)
    w, s, e, n = bounds
    if not re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", release):
        raise ValueError("invalid zone release")
    if not (math.isfinite(step) and step > 0 and max(e-w, n-s) / step <= 2048.5):
        raise ValueError("invalid grid step")
    cols, rows = round((e-w)/step), round((n-s)/step)
    if not (1 <= cols*rows <= 2048 and math.isclose(cols*step,e-w,abs_tol=1e-8)
            and math.isclose(rows*step,n-s,abs_tol=1e-8)):
        raise ValueError("step must partition exact bounds within 2048 zones")
    def cell(row, col):
        return (round(w+col*step, 9), round(s+row*step, 9),
                round(w+(col+1)*step, 9), round(s+(row+1)*step, 9))
    included = set()
    for row in range(rows):
        for col in range(cols):
            box = cell(row, col)
            if not valid_box(box) or not contains_box(bounds, box):
                raise ValueError("grid cell rounding exceeds catalog bounds")
            if covered(box, polygons):
                included.add((row, col))
    if not included:
        raise ValueError("no complete grid cell within pinned service coverage")
    nodes = graph["nodes"]
    eligible = set()
    for edge in graph["edges"]:
        if edge["class"] in ("residential","living_street","service","unclassified","tertiary") and not (
            edge["bridge"] or edge["tunnel"] or edge["link"] or edge["roundabout"] or edge["toll"]
            or (edge["posted_speed_kmh"] is not None and edge["posted_speed_kmh"] > 50)):
            eligible.add(edge["from"])
            eligible.add(edge["to"])
    # Two deterministic anchor targets per cell. Strict interior; no invented road node.
    targets = {}
    inventory = {}
    for idx in eligible:
        node = nodes[idx]
        lon,lat = node["coordinate"]["lon"],node["coordinate"]["lat"]
        if not (w < lon < e and s < lat < n):
            continue
        col,row = min(cols-1,int((lon-w)/step)),min(rows-1,int((lat-s)/step))
        if (row, col) not in included:
            continue
        left,bottom,right,top = cell(row, col)
        if not (left<lon<right and bottom<lat<top):
            continue
        key=(row,col)
        inventory[key]=inventory.get(key,0)+1
        chosen=targets.setdefault(key,[None,None])
        target_points=[(left+step*.25,bottom+step*.5),(left+step*.75,bottom+step*.5)]
        for j,(x,y) in enumerate(target_points):
            candidate=(((lon-x)*math.cos(math.radians(y)))**2+(lat-y)**2,node["osm_id"])
            if chosen[j] is None or candidate<chosen[j]:
                chosen[j]=candidate
    def point(lon,lat):
        return {"lon":lon,"lat":lat}
    zones=[]
    evidence=[]
    for row in range(rows):
        for col in range(cols):
            if (row, col) not in included:
                continue
            left,bottom,right,top = cell(row, col)
            zone_id=f"grid-r{row:02d}-c{col:02d}"
            anchors=[]
            seen=set()
            for j,entry in enumerate(targets.get((row,col),[])):
                if entry is not None and entry[1] not in seen:
                    anchors.append({"id":f"a{j+1}","osm_node_id":entry[1]})
                    seen.add(entry[1])
            zones.append({"id":zone_id,"layer":"pilot-grid","rings":[[
                point(left,bottom),point(right,bottom),point(right,top),point(left,top),point(left,bottom)]],
                "anchors":anchors})
            evidence.append({"zone_id":zone_id,"eligible_road_nodes":inventory.get((row,col),0),"anchors":len(anchors)})
    catalog={"schema_version":1,"region":graph["source"]["region"],"map_release":graph["source"]["map_release"],
             "zone_release":release,"graph_sha256":expected_graph_sha,"bounds":bounds,"zones":zones}
    report={"graph_sha256":expected_graph_sha,"zone_release":release,"zones":len(zones),
            "zones_with_anchors":sum(bool(z["anchors"]) for z in zones),
            "zones_with_two_anchors":sum(len(z["anchors"])==2 for z in zones),
            "anchor_count":sum(len(z["anchors"]) for z in zones),
            "eligible_road_nodes_in_grid":sum(inventory.values()),
            "graph_header_only_verified_by_generator":True,"inventory":evidence,
            "note":"Analysis grid derived from OSM road data; no administrative, tariff, stopping or real pickup authority."}
    if polygons is not None:
        report.update(region=graph["source"]["region"], graph_schema=graph["schema_version"],
                      excluded_grid_cells=rows*cols-len(zones), coverage="complete_cells_only")
    return catalog,report

def main():
    p=argparse.ArgumentParser()
    p.add_argument("--graph",type=pathlib.Path,required=True)
    p.add_argument("--graph-sha256",required=True)
    p.add_argument("--bounds",nargs=4,type=float,required=True)
    p.add_argument("--step",type=float,default=.05)
    p.add_argument("--release",required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    p.add_argument("--report",type=pathlib.Path,required=True)
    a=p.parse_args()
    if not math.isfinite(a.step): raise ValueError("nonfinite step")
    catalog,report=generate(load_graph(a.graph),a.graph_sha256,a.bounds,a.step,a.release)
    raw=(json.dumps(catalog,ensure_ascii=False,separators=(",",":"),allow_nan=False)+"\n").encode()
    report["zone_sha256"]=hashlib.sha256(raw).hexdigest()
    a.out.write_bytes(raw)
    a.report.write_text(json.dumps(report,indent=2)+"\n")
    print(json.dumps({k:v for k,v in report.items() if k!="inventory"},indent=2))
if __name__=="__main__": main()
