#!/usr/bin/env python3
"""Actual LAB-05 private API acceptance, requires native pinned graph.
All demand is synthetic; uses the dedicated local Lab API only.
SPECTOR_LAB_TOKEN, SPECTOR_LAB_TEST_PORT, SPECTOR_LAB_TEST_EVIDENCE_DIR optional.
"""
import copy,json,os,time,uuid
from pathlib import Path
from importlib.machinery import SourceFileLoader
http=SourceFileLoader("lab04",str(Path(__file__).with_name("lab04-smoke.py"))).load_module()
req,wait=http.req,http.wait

def check_stats(variant):
    for q in variant["stats"]:
        k=q["metric"]
        vals=[(p["baseline"][k],p["spector"][k]) for p in variant["pairs"]]
        diffs=[b-a for a,b in vals if a is not None and b is not None]
        assert len(diffs)==q["n"]==q["improved"]+q["tied"]+q["worsened"]
        if diffs:assert abs(q["mean_delta_milli"]-1000*sum(diffs)/len(diffs))<=.501
        else:assert q["mean_delta_milli"] is None
        if len(diffs)<2:assert q["ci95_low_milli"] is None
        else:assert q["ci95_low_milli"]<=q["mean_delta_milli"]<=q["ci95_high_milli"]

def main():
    assert req("/config",auth=False)[0]==401
    code,config=req("/config");assert code==200 and config["benchmark"]["available"] and config["spatial"]["available"]
    n=config["spatial"]["network"]
    code,s=req("/presets/riyadh-spatial");assert code==200
    s["name"]="LAB-05 Riyadh pinned QA"
    s["seed"]=510
    for phase in s["phases"]:phase["requests"]=45
    for zone in s["zones"]:zone["initial_vehicles"]=12
    spatial={"network_sha256":n["network_sha256"],"corridor":{"from":0,"to":2,"start_phase":6,"end_phase":10,"extra_bps":15000}}
    plan={"version":1,"repetitions":5,"demand_bps":15000,"traffic_bps":11500}
    details={};ids=[]
    for tag,twin in [("coarse",None),("repeat",None),("twin",config["twin"]["defaults"])]:
        rid=str(uuid.uuid4());ids.append(rid)
        payload={"run_id":rid,"scenario":s,"spatial":spatial,"twin":twin,"benchmark":plan}
        code,run=req("/runs","POST",payload);assert code==202,(code,run)
        assert run["total_requests"]==sum(sum((p["requests"]*15000+9999)//10000 if arm=="demand" else p["requests"] for p in s["phases"])*plan["repetitions"] for arm in ("base","demand","traffic"))
        assert req("/runs","POST",payload)[0]==200
        assert req("/runs","POST",{**payload,"benchmark":{**plan,"repetitions":4}})[0]==409
        d=wait(rid);r=d["report"];details[tag]=d
        assert d["total_requests"]==d["processed_requests"]==r["total_requests"]
        assert len(r["parity"])==5 and r["operator_baseline_available"] is False
        assert r["scenario_sha256"]==d["scenario_sha256"] and r["plan"]==plan
        for variant in r["variants"]:
            assert len(variant["pairs"])==5
            assert [p["seed"] for p in variant["pairs"]]==list(range(s["seed"],s["seed"]+5))
            assert variant["route_evidence"]["network"]["network_sha256"]==spatial["network_sha256"]
            check_stats(variant)
    a,b,t=[details[x]["report"] for x in ("coarse","repeat","twin")]
    assert a==b
    for av,tv in zip(a["variants"],t["variants"]):
        assert [p["od_workload_sha256"] for p in av["pairs"]]==[p["od_workload_sha256"] for p in tv["pairs"]]
    # Single run reproduces first base pair's input and metrics.
    rid=str(uuid.uuid4());ids.append(rid)
    assert req("/runs","POST",{"run_id":rid,"scenario":s,"spatial":spatial})[0]==202
    single=wait(rid);p=a["variants"][0]["pairs"][0]
    assert single["report"]["workload_sha256"]==p["workload_sha256"]
    assert single["report"]["baseline"]["metrics"]["counts"]["assigned"]==p["baseline"]["offered_or_assigned"]
    assert single["report"]["spector"]["metrics"]["counts"]["completed_by_horizon"]==p["spector"]["completed"]
    bad={"run_id":str(uuid.uuid4()),"scenario":s,"spatial":spatial,"benchmark":{**plan,"repetitions":2}}
    assert req("/runs","POST",bad)[0]==400
    assert req("/runs","POST",{**bad,"benchmark":{**plan,"version":2}})[0]==400
    assert req("/runs","POST",{**bad,"benchmark":plan,"spatial":{**spatial,"network_sha256":"0"*64}})[0]==400
    big=copy.deepcopy(s);big["phases"][0]["requests"]=100000
    assert req("/runs","POST",{**bad,"benchmark":plan,"scenario":big})[0]==400
    # Generated base is attested as the original scenario, not perturbed arms.
    inp={"region":"riyadh","profile":"weekday","name":"LAB-05 generator QA","seed":71,"requests":360,"fleet":90,"traffic_scale_bps":10000}
    code,g=req("/scenarios/generate","POST",inp)
    if code!=200:
        code,cat=req("/scenarios/catalog")
        inp["region"]=cat["catalog"]["regions"][0]["id"];inp["profile"]=cat["catalog"]["profiles"][0]["id"]
        code,g=req("/scenarios/generate","POST",inp)
    assert code==200,(code,g)
    rid=str(uuid.uuid4());ids.append(rid)
    assert req("/runs","POST",{"run_id":rid,"scenario":g["scenario"],"generation":g["generation"]["reference"],"benchmark":{"version":1,"repetitions":3,"demand_bps":12500,"traffic_bps":None}})[0]==202
    details["generated"]=wait(rid);assert details["generated"]["generation"]["scenario_sha256"]==details["generated"]["scenario_sha256"]
    # Prespecified controlled contention fixture: not a representative Riyadh
    # volume forecast. Record all arms, even if a policy loses or ties.
    code,contended=req("/presets/riyadh-contention");assert code==200,(code,contended)
    rid=str(uuid.uuid4());ids.append(rid)
    assert req("/runs","POST",{"run_id":rid,"scenario":contended,"spatial":{"network_sha256":n["network_sha256"],"corridor":None},"benchmark":plan})[0]==202
    details["contention"]=wait(rid)
    for v in details["contention"]["report"]["variants"]:check_stats(v)
    if location:=os.environ.get("SPECTOR_LAB_TEST_EVIDENCE_DIR"):
        root=Path(location);root.mkdir(parents=True,exist_ok=True)
        for tag,d in details.items():
            with (root/(tag+".json")).open("x") as f:json.dump(d,f,indent=2)
    if os.environ.get("SPECTOR_LAB_TEST_KEEP_RUNS")!="1":
        for rid in ids:assert req("/runs/"+rid,"DELETE")[0]==204
    print("PASS LAB-05 real HTTP: 4 pinned comparisons (60 pairs), 1 single parity run, 1 generated comparison (6 pairs), exact repeat, paired arithmetic, admission, idempotency, coarse/twin OD parity")
if __name__=="__main__":main()
