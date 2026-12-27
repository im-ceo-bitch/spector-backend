#!/usr/bin/env python3
"""End-to-end HTTP test of real pinned Riyadh network; local Lab only.
SPECTOR_LAB_TOKEN and optional SPECTOR_LAB_TEST_PORT (default 8092).
SPECTOR_LAB_TEST_EVIDENCE_DIR, if set, must be a fresh directory.
All workloads synthetic; test only deletes its own completed runs by default.
"""
import json,os,time,uuid,urllib.request,urllib.error
from pathlib import Path
PORT=int(os.environ.get("SPECTOR_LAB_TEST_PORT","8092"))
TOKEN=os.environ["SPECTOR_LAB_TOKEN"]
BASE=f"http://127.0.0.1:{PORT}/v1/lab"
def req(path, method="GET", body=None, auth=True):
    headers={"Authorization":"Bearer "+TOKEN} if auth else {}
    if body is not None:headers["Content-Type"]="application/json"
    r=urllib.request.Request(BASE+path,method=method,headers=headers,data=None if body is None else json.dumps(body).encode())
    try:
        with urllib.request.urlopen(r,timeout=15) as f:return f.status,json.loads(f.read()) if f.status!=204 else None
    except urllib.error.HTTPError as e:return e.code,json.loads(e.read())

def wait(id):
    deadline=time.monotonic()+90
    while time.monotonic()<deadline:
        status,d=req("/runs/"+id);assert status==200
        if d["status"] in ("completed","failed","cancelled"):
            assert d["status"]=="completed",d.get("error_code");return d
        time.sleep(.25)
    raise TimeoutError("Lab job did not complete")

def verify(d):
    r=d["report"]; ev=r["route_evidence"]; n=ev["network"]; p=d["spatial"]
    assert ev["kind"]=="pinned_regional" and ev["plan"]==p and n["network_sha256"]==p["network_sha256"]
    assert r["scenario_sha256"]==d["scenario_sha256"] and r["synthetic"] and r["runtime_mode"]=="sandbox"
    assert n["data"]["graph_sha256"]==d["scenario"]["tariff"]["graph_sha256"]
    assert len(ev["phase_traffic"])==len(d["scenario"]["phases"])
    for i,q in enumerate(ev["phase_traffic"]):
        base=d["scenario"]["phases"][i]["traffic_bps"]; c=p["corridor"]
        active=c is not None and c["start_phase"]<=i<c["end_phase"]
        extra=(base*c["extra_bps"]+9999)//10000 if active else None
        assert q["phase"]==i and q["traffic_bps"]==base and q["effective_corridor_bps"]==extra
        eligible=0
        for mode in ("pickup","passenger"):
            for a,row in enumerate(n["data"][mode]):
                for b,cell in enumerate(row):
                    factor=extra if active and a==c["from"] and b==c["to"] else base
                    expected=(cell["leg"]["seconds"]*factor+9999)//10000 if cell["status"]=="reachable" else None
                    assert q[mode+"_seconds"][a][b]==expected
                    if mode=="pickup" and expected is not None and expected<=d["scenario"]["max_pickup_seconds"]:eligible+=1
        assert q["eligible_pickup_cells"]==eligible
    return r

def main():
    assert req("/config",auth=False)[0]==401
    code,config=req("/config");assert code==200 and config["spatial"]["available"]
    n=config["spatial"]["network"]
    code,s=req("/presets/riyadh-spatial");assert code==200 and s["routes"]["kind"]=="pinned_graph"
    assert s["tariff"]["graph_sha256"]==n["data"]["graph_sha256"]
    s["name"]="LAB-04 native API fixture "+uuid.uuid4().hex[:8]
    for phase in s["phases"]:phase["requests"]=15
    for zone in s["zones"]:zone["initial_vehicles"]=20
    plan={"network_sha256":n["network_sha256"],"corridor":{"from":0,"to":2,"start_phase":6,"end_phase":10,"extra_bps":15000}}
    ids=[];reports=[];details=[]
    for tag,twin,spatial in (
        ("coarse",None,plan),("repeat",None,plan),("twin",config["twin"]["defaults"],plan),("no-stress",None,{**plan,"corridor":None})
    ):
        rid=str(uuid.uuid4());ids.append(rid)
        payload={"run_id":rid,"scenario":s,"twin":twin,"spatial":spatial}
        assert req("/runs","POST",payload)[0]==202
        assert req("/runs","POST",payload)[0]==200
        changed={**spatial,"network_sha256":"0"*64}
        assert req("/runs","POST",{**payload,"spatial":changed})[0]==409
        d=wait(rid);reports.append(verify(d));details.append((tag,d))
    a,b,t,c=reports
    assert a==b,"determinism"
    assert a["workload_sha256"]==c["workload_sha256"]==t["od_workload_sha256"]
    assert a["route_evidence"]["phase_traffic"][6]["passenger_seconds"][0][2]>c["route_evidence"]["phase_traffic"][6]["passenger_seconds"][0][2]
    assert a["route_evidence"]["phase_traffic"][6]["passenger_seconds"][2][0]==c["route_evidence"]["phase_traffic"][6]["passenger_seconds"][2][0]
    bad={"run_id":str(uuid.uuid4()),"scenario":s}
    assert req("/runs","POST",bad)[0]==400
    assert req("/runs","POST",{**bad,"spatial":{**plan,"network_sha256":"0"*64}})[0]==400
    edited=json.loads(json.dumps(s));edited["zones"][0]["center"]["lon"]+=.01
    assert req("/runs","POST",{**bad,"scenario":edited,"spatial":plan})[0]==400
    assert req("/runs","POST",{**bad,"spatial":{**plan,"corridor":{**plan["corridor"],"to":0}}})[0]==400
    if location:=os.environ.get("SPECTOR_LAB_TEST_EVIDENCE_DIR"):
        directory=Path(location);directory.mkdir(parents=True,exist_ok=True)
        for tag,d in details:
            with (directory/(tag+".json")).open("x") as f:json.dump(d,f,indent=2)
    if os.environ.get("SPECTOR_LAB_TEST_KEEP_RUNS")!="1":
        for rid in ids:assert req("/runs/"+rid,"DELETE")[0]==204
    print("PASS actual API: pinned route admission, 4 completed runs, deterministic repeat, direction and phase delay, coarse/twin OD parity, mismatch rejection")
if __name__=="__main__":main()
