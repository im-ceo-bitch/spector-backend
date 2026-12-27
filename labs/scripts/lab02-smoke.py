#!/usr/bin/env python3
"""Real LAB-02 smoke on the private local service. No partner data or other-run deletion."""
import json
import os
import urllib.request
import urllib.error
import uuid
import time

BASE="http://127.0.0.1:8092/v1/lab"
TOKEN=os.environ["SPECTOR_LAB_TOKEN"]

def req(path,method="GET",data=None,auth=True):
    headers={"Accept":"application/json"}
    if auth:headers["Authorization"]="Bearer "+TOKEN
    if data is not None:headers["Content-Type"]="application/json"
    request=urllib.request.Request(BASE+path,method=method,headers=headers,data=None if data is None else json.dumps(data).encode())
    try:
        with urllib.request.urlopen(request,timeout=15) as r:
            return r.status,None if r.status==204 else json.loads(r.read())
    except urllib.error.HTTPError as e:
        return e.code,json.loads(e.read())

def main():
    assert req("/scenarios/catalog",auth=False)[0]==401
    code,config=req("/config")
    assert code==200 and config["generator"]["data_mode"]=="synthetic"
    code,catalog=req("/scenarios/catalog")
    assert code==200 and len(catalog["catalog"]["regions"])==4
    assert catalog["catalog_sha256"]==config["generator"]["catalog_sha256"]
    data={"region":"madinah","profile":"ramadan_night","seed":42,"requests":300,"fleet":40,"traffic_scale_bps":10000,"name":"LAB-02 local smoke"}
    code,a=req("/scenarios/generate","POST",data)
    assert code==200
    assert req("/scenarios/generate","POST",data)==(200,a)
    scenario=a["scenario"]
    assert sum(p["requests"] for p in scenario["phases"])==300 and len(scenario["phases"])==24
    assert sum(z["initial_vehicles"] for z in scenario["zones"])==40
    assert req("/scenarios/generate","POST",{**data,"region":"riyadh","profile":"pilgrimage_stress"})[0]==400
    assert req("/scenarios/generate","POST",{**data,"fleet":100001})[0]==400
    ref=a["generation"]["reference"]
    replay={"schema_version":1,"data_mode":"synthetic_fixture","region":"madinah","catalog_sha256":catalog["catalog_sha256"],"authorization_sha256":None,
      "total_requests":105,"suppressed_requests":5,"cells":[{"hour":12,"from_zone":"med","to_zone":"madinah_center","requests":100}]}
    code,r=req("/replay/validate","POST",replay)
    assert code==200 and r["accounted_requests"]==100 and not r["executable"]
    assert req("/replay/validate","POST",{**replay,"data_mode":"partner_aggregated","authorization_sha256":"a"*64})[0]==403
    invalid={**scenario,"seed":43}
    assert req("/runs","POST",{"run_id":str(uuid.uuid4()),"scenario":invalid,"generation":ref})[0]==400
    run_id=str(uuid.uuid4())
    payload={"run_id":run_id,"scenario":scenario,"generation":ref}
    code,run=req("/runs","POST",payload)
    assert code==202 and run["generation"]==a["generation"]
    assert req("/runs","POST",payload)[0]==200
    assert req("/runs","POST",{"run_id":run_id,"scenario":scenario})[0]==409
    deadline=time.monotonic()+90
    while time.monotonic()<deadline:
        code,detail=req("/runs/"+run_id)
        assert code==200
        if detail["status"] in ("completed","failed","cancelled"):break
        time.sleep(.5)
    else:raise RuntimeError("Job timed out; inspect local registry")
    assert detail["status"]=="completed",detail.get("error_code")
    assert detail["generation"]==a["generation"]
    assert detail["report"]["scenario_sha256"]==a["generation"]["scenario_sha256"]
    assert detail["processed_requests"]==300
    assert req("/runs/"+run_id,"DELETE")[0]==204
    print("PASS LAB-02 live generator, reproducibility, provenance tamper guard, replay boundary, durable job and report")

if __name__=="__main__":main()
