#!/usr/bin/env python3
"""Independent release-data audit. Weak connectivity only, NOT a routing or ETA test."""
import argparse
import collections
import hashlib
import json
import pathlib
from array import array
from importlib.util import spec_from_file_location, module_from_spec

spec=spec_from_file_location("maps_zone_catalog",pathlib.Path(__file__).with_name("maps-zone-catalog.py"))
builder=module_from_spec(spec)
spec.loader.exec_module(builder)

def require(condition, message):
    # Release checks must also run under python -O.
    if not condition:
        raise ValueError(message)


def audit(graph_path, catalog_path):
    require(0 < catalog_path.stat().st_size <= 16 * 1024**2, "invalid catalog size")
    raw=catalog_path.read_bytes()
    z=json.loads(raw)
    env=builder.load_graph(graph_path)
    require(z["schema_version"]==1 and z["graph_sha256"]==env["sha256"], "catalog version or graph mismatch")
    g=env["graph"]
    require(z["region"]==g["source"]["region"] and z["map_release"]==g["source"]["map_release"],
            "catalog region or map release mismatch")
    polygons=builder.region_coverage(g,z["bounds"])
    require(1 <= len(z["zones"]) <= 2048, "invalid zone count")
    nodes=g["nodes"]
    idx={n["osm_id"]:i for i,n in enumerate(nodes)}
    parent=array("I",range(len(nodes)))
    size=array("I",[1])*len(nodes)
    def root(x):
        while parent[x]!=x:
            parent[x]=parent[parent[x]]
            x=parent[x]
        return x
    for e in g["edges"]:
        a,b=root(e["from"]),root(e["to"])
        if a!=b:
            if size[a]<size[b]: a,b=b,a
            parent[b]=a
            size[a]+=size[b]
    zone_ids=set()
    comps=collections.Counter()
    zones_split=0
    anchors=[]
    for zone in z["zones"]:
        require(zone["id"] not in zone_ids, "duplicate zone")
        zone_ids.add(zone["id"])
        ring=zone["rings"][0]
        require(len(ring)==5 and ring[0]==ring[-1] and len(zone["rings"])==1, "expected grid rectangle")
        w=min(p["lon"] for p in ring); e=max(p["lon"] for p in ring)
        s=min(p["lat"] for p in ring); n=max(p["lat"] for p in ring)
        box=(w,s,e,n)
        require(builder.valid_box(box) and builder.contains_box(z["bounds"],box)
                and builder.covered(box,polygons), "grid cell outside service coverage")
        require([(p["lon"],p["lat"]) for p in ring]==[(w,s),(e,s),(e,n),(w,n),(w,s)],
                "noncanonical grid rectangle")
        roots=set()
        ids=set()
        node_ids=set()
        for a in zone["anchors"]:
            require(a["id"] not in ids and a["osm_node_id"] not in node_ids, "duplicate anchor")
            ids.add(a["id"])
            node_ids.add(a["osm_node_id"])
            ni=idx[a["osm_node_id"]]
            p=nodes[ni]["coordinate"]
            require(w<p["lon"]<e and s<p["lat"]<n, "anchor outside zone interior")
            r=root(ni)
            roots.add(r); comps[r]+=1
            anchors.append((zone["id"],a["id"],p,r))
        zones_split += len(roots)>1
    count=len(anchors)
    different=count*count-sum(x*x for x in comps.values())
    require(count==len({(a,b) for a,b,_,_ in anchors}), "duplicate anchor reference")
    result={"zone_sha256":hashlib.sha256(raw).hexdigest(),"graph_sha256":env["sha256"],
        "zones":len(zone_ids),"verified_anchor_node_memberships":count,
        "anchors_across_weak_components":len(comps),
        "zones_with_anchors_in_multiple_weak_components":zones_split,
        "ordered_anchor_pairs_total":count*count,
        "ordered_anchor_pairs_between_distinct_weak_components":different,
        "note":"Independent source-data check: distinct weak components cannot be connected on graph nodes. Same component does NOT imply legal directed route; turn rules, snap, traffic and pickup access untested. Graph header only compared here; original graph previously validated."}
    pin={k:z[k] for k in ["schema_version","graph_sha256","region","map_release","zone_release"]}
    pin["zone_sha256"]=result["zone_sha256"]
    # These are synthetic diagnostic inputs from actual anchor nodes. Preserve
    # the exact historic seed and scope only for verified V1 artifacts.
    if polygons is None:
        cx,cy=46.70,24.72
        scope_id="riyadh-map13-example"
    else:
        west,south,east,north=z["bounds"]
        cx,cy=(west+east)/2,(south+north)/2
        scope_id=f'{z["region"]}-map13-example'
    nearest=sorted(anchors,key=lambda a:(a[2]["lon"]-cx)**2+(a[2]["lat"]-cy)**2)[:4]
    examples={"inspect":{"operation":"inspect"}}
    if not nearest:
        return result,examples
    refs=[{"zone_id":a,"anchor_id":b} for a,b,_,_ in nearest]
    lookup={"operation":"lookup","pin":pin,"coordinate":nearest[0][2]}
    matrix={"operation":"zone_matrix","request":{"pin":pin,"origins":refs,"destinations":refs,"avoid_tolls":False}}
    examples.update({"lookup":lookup,"zone-matrix":matrix})
    if len(nearest)<2:
        return result,examples
    road={"operation":"road_time","request":{"pin":pin,"scope":{"mode":"synthetic","id":scope_id},
        "as_of_ms":100000,"max_age_ms":30000,"max_road_seconds":900,"pickup":nearest[0][2],
        "vehicles":[{"id":f"synthetic-{i}","coordinate":a[2],"fix_at_ms":99500,"accuracy_m":5}
        for i,a in enumerate(nearest[1:])],"avoid_tolls":False}}
    examples["road-time"]=road
    return result,examples
def main():
    p=argparse.ArgumentParser()
    p.add_argument("--graph",type=pathlib.Path,required=True)
    p.add_argument("--catalog",type=pathlib.Path,required=True)
    p.add_argument("--out",type=pathlib.Path,required=True)
    a=p.parse_args()
    result,examples=audit(a.graph,a.catalog)
    a.out.mkdir(parents=True,exist_ok=True)
    for name in {"lookup","zone-matrix","road-time"}-examples.keys():
        require(not (a.out/f"request-{name}.json").exists(), "old example conflicts; use fresh output directory")
    (a.out/"zone-audit.json").write_text(json.dumps(result,indent=2)+"\n")
    for name,req in examples.items():
        (a.out/f"request-{name}.json").write_text(json.dumps(req,indent=2)+"\n")
    print(json.dumps(result,indent=2))
if __name__=="__main__": main()
