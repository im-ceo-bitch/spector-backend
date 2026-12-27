#!/usr/bin/env python3
"""Actual private local Lab HTTP acceptance with pinned Riyadh graph.
Requires SPECTOR_LAB_TOKEN, optional SPECTOR_LAB_TEST_PORT and fresh
SPECTOR_LAB_TEST_EVIDENCE_DIR. Synthetic data only; removes own runs.
"""
import copy,json,os,uuid
from pathlib import Path
from importlib.machinery import SourceFileLoader
http=SourceFileLoader("lab04",str(Path(__file__).with_name("lab04-smoke.py"))).load_module()
req,wait=http.req,http.wait
def value(v,p,completed,fleet,horizon):
    l=v["ledger"];r=l["revenue"]
    assert l["completed"]==completed and l["fleet_seconds"]==fleet*horizon
    assert 0<=l["occupied_seconds"]<=l["busy_seconds"]<=l["fleet_seconds"]
    assert r["gross_halalas"]==r["net_halalas"]+r["vat_halalas"]
    assert r["net_halalas"]==r["supplier_halalas"]+r["platform_halalas"]
    if not completed:assert r["gross_halalas"]==0 and v["gross_per_completed_halalas"] is None
    for c,bps in zip(v["cases"],[p["low_cost_bps"],10000,p["high_cost_bps"]]):
        def cost(n,k,d):return (n*p[k]*bps+d*5000)//(d*10000)
        a=cost(l["empty_meters"]+l["occupied_meters"],"distance_per_km_halalas",1000)
        b=cost(l["busy_seconds"],"busy_per_hour_halalas",3600)
        f=cost(l["fleet_seconds"],"fleet_per_hour_halalas",3600)
        k=cost(completed,"platform_per_completed_halalas",1)
        assert (a,b,f,k)==tuple(c[x] for x in ("distance_halalas","busy_halalas","fleet_halalas","platform_cost_halalas"))
        assert c["cost_bps"]==bps
        assert c["supplier_contribution_halalas"]==r["supplier_halalas"]-a-b-f
        assert c["platform_contribution_halalas"]==r["platform_halalas"]-k
        assert c["combined_contribution_halalas"]==r["net_halalas"]-a-b-f-k
    assert v["cases"][0]["combined_contribution_halalas"]>=v["cases"][1]["combined_contribution_halalas"]>=v["cases"][2]["combined_contribution_halalas"]
def verify(d):
    r=d["report"];p=d["commercial"];s=d["scenario"]
    multi=r.get("report_kind")=="paired_benchmark"
    snap=r["commercial"] if multi else r["commercial"]["snapshot"]
    assert snap["plan"]==p and snap["tariff"]==s["tariff"] and snap["currency"]=="SAR" and snap["synthetic"]
    horizon=sum(x["duration_seconds"] for x in s["phases"])
    if multi:
        for v in r["variants"]:
            for pair in v["pairs"]:
                for k in ["baseline","spector"]:value(pair["commercial"][k],p,pair[k]["completed"],r["fleet_size"],horizon)
    else:
        for k in ["baseline","spector"]:
            twin=r.get("report_kind")=="hybrid_twin"
            source=r[k] if twin else r[k]["metrics"]
            completed=source["app"]["completed"]+source["street"]["completed"] if twin else source["counts"]["completed_by_horizon"]
            val=r["commercial"]["pair"][k]
            assert val["ledger"]==source["horizon_ledger"]
            value(val,p,completed,r["fleet_size"],horizon)
    assert d["processed_requests"]==d["total_requests"]
def main():
    assert req("/config",auth=False)[0]==401
    code,c=req("/config");assert code==200 and c["commercial"]["version"]==1
    assumed_only=os.environ.get("SPECTOR_LAB_TEST_ASSUMED")=="1"
    if not assumed_only:assert c["spatial"]["available"]
    code,s=req("/presets/riyadh-airport" if assumed_only else "/presets/riyadh-spatial");assert code==200
    s["name"]="LAB-06 Riyadh/RUH assumed QA" if assumed_only else "LAB-06 Riyadh/RUH commercial QA";s["seed"]=606
    for phase in s["phases"]:phase["requests"]=34
    for zone in s["zones"]:zone["initial_vehicles"]=8
    p=c["commercial"]["defaults"];spatial=None if assumed_only else {"network_sha256":c["spatial"]["network"]["network_sha256"],"corridor":None}
    b={"version":1,"repetitions":3,"demand_bps":12500,"traffic_bps":11500}
    details={};ids=[]
    def run(tag,scenario,plan,twin=None,benchmark=None,spatial_plan=spatial):
        rid=str(uuid.uuid4());ids.append(rid)
        body={"run_id":rid,"scenario":scenario,"commercial":plan,"spatial":spatial_plan,"twin":twin,"benchmark":benchmark}
        code,response=req("/runs","POST",body);assert code==202,(code,response)
        assert req("/runs","POST",body)[0]==200
        assert req("/runs","POST",{**body,"commercial":{**plan,"fleet_per_hour_halalas":plan["fleet_per_hour_halalas"]+1}})[0]==409
        d=wait(rid);verify(d);details[tag]=d
        return d["report"]
    try:
        a=run("coarse",s,p)
        t=run("twin",s,p,c["twin"]["defaults"])
        z=run("benchmark",s,p,c["twin"]["defaults"],b)
        expensive=run("benchmark-revalue",s,{**p,"fleet_per_hour_halalas":p["fleet_per_hour_halalas"]+100},c["twin"]["defaults"],b)
        assert z["experiment_sha256"]!=expensive["experiment_sha256"]
        for v,w in zip(z["variants"],expensive["variants"]):
            for x,y in zip(v["pairs"],w["pairs"]):
                assert all(x[k]==y[k] for k in ["seed","workload_sha256","report_sha256","baseline","spector"])
                for k in ["baseline","spector"]:
                    aa,bb=x["commercial"][k],y["commercial"][k]
                    assert aa["ledger"]==bb["ledger"]
                    assert bb["cases"][1]["combined_contribution_halalas"]<=aa["cases"][1]["combined_contribution_halalas"]
        assert z["variants"][0]["pairs"][0]["commercial"]==t["commercial"]["pair"]
        code,assumed=req("/presets/jeddah-makkah");assert code==200
        nofare=run("all-rejected",assumed,p,{**c["twin"]["defaults"],"driver_reject_bps":10000},spatial_plan=None)
        for k in ["baseline","spector"]:
            v=nofare["commercial"]["pair"][k]
            assert v["ledger"]["completed"]==0 and v["ledger"]["revenue"]["gross_halalas"]==0 and v["cases"][1]["combined_contribution_halalas"]<0
        bad={"run_id":str(uuid.uuid4()),"scenario":s,"spatial":spatial,"commercial":{**p,"high_cost_bps":9999}}
        assert req("/runs","POST",bad)[0]==400
        assert req("/runs","POST",{**bad,"commercial":{**p,"distance_per_km_halalas":100001}})[0]==400
        assert req("/runs","POST",{**bad,"commercial":{**p,"unknown_rate":1}})[0] in (400,422)
        if directory:=os.environ.get("SPECTOR_LAB_TEST_EVIDENCE_DIR"):
            root=Path(directory);root.mkdir(parents=True,exist_ok=True)
            for tag,d in details.items():
                with (root/(tag+".json")).open("x") as f:json.dump(d,f,indent=2)
        print("PASS LAB-06: "+("assumed" if assumed_only else "pinned")+" coarse + hybrid + 18 paired seeds across cost revaluation; Jeddah/Makkah zero completed; strict equations, snapshot, plan conflict, fare and workload invariance")
    finally:
        if os.environ.get("SPECTOR_LAB_TEST_KEEP_RUNS")!="1":
            for rid in ids:
                code,d=req("/runs/"+rid)
                if code==200 and d["status"] in ("completed","failed","cancelled"):
                    assert req("/runs/"+rid,"DELETE")[0]==204
if __name__=="__main__":main()
