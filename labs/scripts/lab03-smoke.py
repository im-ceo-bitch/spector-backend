#!/usr/bin/env python3
"""Real local LAB-03 API acceptance, never a production traffic generator.
Requires the migrated Lab service, dedicated DB and SPECTOR_LAB_TOKEN.
Creates two small identical runs; deletes only those terminal IDs on success.
"""
import importlib.util
from pathlib import Path
import time
import uuid
spec=importlib.util.spec_from_file_location("lab_smoke",Path(__file__).with_name("lab-smoke.py"))
lab=importlib.util.module_from_spec(spec)
spec.loader.exec_module(lab)
req=lab.req

def wait(run_id):
    deadline=time.monotonic()+90
    while time.monotonic()<deadline:
        status,detail=req("/runs/"+run_id)
        assert status==200
        if detail["status"] in ("completed","failed","cancelled"):
            assert detail["status"]=="completed",detail.get("error_code")
            return detail
        time.sleep(.5)
    raise TimeoutError("Lab run did not finish")

def check(detail):
    r=detail["report"]
    assert r["report_kind"]=="hybrid_twin" and r["synthetic"] and r["route_evidence"]["kind"]=="assumed"
    assert r["twin"]==detail["twin"]
    assert r["scenario_sha256"]==detail["scenario_sha256"]
    for policy in (r["baseline"],r["spector"]):
        assert sum(policy["fleet_state_seconds"])==r["fleet_size"]*r["horizon_seconds"]
        assert sum(policy[ch]["requests"] for ch in ("app","street"))==r["total_requests"]
        for ch in ("app","street"):
            c=policy[ch]
            assert c["requests"]==sum(c[k] for k in ("completed","no_route","no_supply","driver_rejected","passenger_cancelled","pickup_failed","active_at_horizon"))
        for snapshot in policy["snapshots"]:
            f=snapshot["fleet"]
            assert sum(f[k] for k in ("idle","offering","pickup","occupied","offline"))==r["fleet_size"]
            assert sum(snapshot["available_by_zone"])==f["idle"]
        assert len(policy["trace"])==min(256,policy["event_count"])
    return r

def main():
    status,config=req("/config"); assert status==200 and config["twin"]["version"]==1
    status,scenario=req("/presets/riyadh-airport");assert status==200
    scenario["name"]="LAB-03 smoke "+uuid.uuid4().hex[:8]
    for p in scenario["phases"]:p["requests"]=100
    for z in scenario["zones"]:z["initial_vehicles"]=15
    twin=config["twin"]["defaults"]
    ids=[str(uuid.uuid4()) for _ in range(2)]
    reports=[]
    for run_id in ids:
        payload={"run_id":run_id,"scenario":scenario,"twin":twin}
        assert req("/runs","POST",payload)[0]==202
        assert req("/runs","POST",payload)[0]==200
        assert req("/runs","POST",{**payload,"twin":None})[0]==409
        reports.append(check(wait(run_id)))
    assert reports[0]==reports[1], "deterministic report mismatch"
    bad={"run_id":str(uuid.uuid4()),"scenario":scenario,"twin":{**twin,"driver_reject_bps":10001}}
    assert req("/runs","POST",bad)[0]==400
    for run_id in ids:assert req("/runs/"+run_id,"DELETE")[0]==204
    print("PASS real hybrid twin: idempotency, conservation, deterministic repeat, invalid inputs")
if __name__=="__main__":main()
