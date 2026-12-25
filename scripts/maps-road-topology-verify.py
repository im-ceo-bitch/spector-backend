#!/usr/bin/env python3
"""Independent source topology verification for private MAPS-03 graph.
Requires Python 3.11+, pyosmium (import osmium), zstandard. Run offline only.
Checks every graph node and directed edge against original OSM PBF refs;
does not certify vehicle law, complete coverage or real-world route accuracy.
"""
import argparse
import collections
import hashlib
import json
import math
from pathlib import Path
import osmium
import zstandard


def require(ok, msg):
    if not ok:
        raise ValueError(msg)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify(graph_path, pbf, receipt, manifest):
    input_record = next(i for i in manifest["inputs"]
                        if i["dataset"] == receipt["source"]["dataset"])
    require(sha(pbf) == input_record["sha256"], "PBF hash mismatch")
    require(graph_path.stat().st_size < 512 * 1024 * 1024, "compressed pilot graph exceeds QA budget")
    with graph_path.open("rb") as f:
        with zstandard.ZstdDecompressor(max_window_size=128*1024*1024).stream_reader(f) as stream:
            # The regional graph is bounded by the operator artifact format.
            # This optional Python QA loads the graph JSON in memory.
            decoded=stream.read(512*1024*1024+1)
            require(len(decoded)<=512*1024*1024,"decompressed pilot graph exceeds QA budget")
            envelope=json.loads(decoded)
            del decoded
    require(envelope["sha256"] == receipt["sha256"], "graph fingerprint receipt mismatch")
    graph = envelope["graph"]
    require(graph["source"] == receipt["source"] and graph["stats"] == receipt["stats"], "report mismatch")
    nodes = graph["nodes"]
    edges = graph["edges"]
    require(len(nodes) == graph["stats"]["nodes"] and len(edges) == graph["stats"]["directed_edges"], "count mismatch")
    ids = [n["osm_id"] for n in nodes]
    node_map = {n["osm_id"]: (n["coordinate"]["lon"],n["coordinate"]["lat"]) for n in nodes}
    require(len(node_map) == len(nodes), "duplicate graph node")
    by_way = collections.defaultdict(list)
    road_classes = collections.Counter()
    structure = collections.Counter()
    for i,e in enumerate(edges):
        require(0 <= e["from"] < len(ids) and 0 <= e["to"] < len(ids), "invalid edge endpoint")
        by_way[e["osm_way"]].append((i,e["segment"],ids[e["from"]],ids[e["to"]],e["direction"]))
        road_classes[e["class"]] += 1
        for k in ("bridge","tunnel","link","roundabout","toll"):
            structure[k] += int(e[k])
    for t in graph["forbidden_turns"]:
        require(edges[t["incoming"]]["to"] == edges[t["outgoing"]]["from"], "disconnected mapped turn")
    for p in graph.get("path_restrictions", []):
        require(len(p["edges"]) >= 3, "invalid path length")
        for x,y in zip(p["edges"],p["edges"][1:]):
            require(edges[x]["to"] == edges[y]["from"], "disconnected via-way restriction")
    bounds={"west":min(n[0] for n in node_map.values()),"south":min(n[1] for n in node_map.values()),
            "east":max(n[0] for n in node_map.values()),"north":max(n[1] for n in node_map.values())}
    stats=graph["stats"]
    path_kinds=collections.Counter("only" if p["only"] else "no" for p in graph.get("path_restrictions",[]))
    del graph, envelope, nodes, edges, ids
    class Check(osmium.SimpleHandler):
        def __init__(self):
            super().__init__()
            self.nodes=0
            self.edges=0
            self.source_highways=0
            self.source_restrictions=0
        def node(self,n):
            if n.id not in node_map:
                return
            lon,lat=node_map.pop(n.id)
            require(math.isclose(lon,n.location.lon,abs_tol=1e-8,rel_tol=0)
                    and math.isclose(lat,n.location.lat,abs_tol=1e-8,rel_tol=0),"source node coordinate mismatch")
            self.nodes+=1
        def way(self,w):
            if w.tags.get("highway") is not None:
                self.source_highways+=1
            if w.id not in by_way:
                return
            require(w.tags.get("highway") is not None,"edge source is not a highway")
            refs=[n.ref for n in w.nodes]
            for i,seg,src,dst,direction in by_way.pop(w.id):
                require(0<=seg<len(refs)-1,f"edge {i}: source segment index")
                require(direction in ("forward","reverse"),"unknown direction")
                expected=(refs[seg],refs[seg+1]) if direction=="forward" else (refs[seg+1],refs[seg])
                require((src,dst)==expected,f"edge {i}: original topology mismatch")
                self.edges+=1
        def relation(self,r):
            if r.tags.get("type","").startswith("restriction"):
                self.source_restrictions+=1
    check=Check()
    check.apply_file(str(pbf))
    require(not node_map and not by_way,"graph nodes/ways absent from original PBF")
    require(check.nodes==stats["nodes"] and check.edges==stats["directed_edges"],"source verification count mismatch")
    require(check.source_restrictions==stats["restriction_relations"],"restriction source count mismatch")
    require(check.source_highways==stats["road_candidates"]+stats["excluded_access"]+stats["excluded_conditional"]+stats["excluded_unsupported_road"],"source highway accounting mismatch")
    require(stats["restriction_relations"]==sum(stats.get(k,0) for k in ("ignored_mode_restrictions","supported_restrictions","quarantined_restrictions","unresolved_restrictions","compiled_via_way_relations")),"restriction accounting mismatch")
    return {"integrity_gate":"passed","graph_sha256":receipt["sha256"],"compressed_file_sha256":sha(graph_path),
            "compressed_bytes":graph_path.stat().st_size,"source_pbf_sha256":input_record["sha256"],
            "verified_nodes":check.nodes,"verified_directed_edges":check.edges,"source_highway_ways":check.source_highways,
            "source_restriction_relations":check.source_restrictions,"graph_bounds":bounds,
            "directed_edges_by_class":dict(road_classes),"directed_edges_by_feature":dict(structure),
            "compiled_path_rule_types":dict(path_kinds),
            "not_validated":["physical road access","actual legal maneuvers","complete national coverage","posted speed accuracy","independent field routing corpus"]}


def main():
    p=argparse.ArgumentParser(description=__doc__)
    for name in ("graph","pbf","receipt","manifest"):
        p.add_argument(name,type=Path)
    args=p.parse_args()
    print(json.dumps(verify(args.graph,args.pbf,json.loads(args.receipt.read_bytes()),json.loads(args.manifest.read_bytes())),indent=2))

if __name__=="__main__":
    main()
