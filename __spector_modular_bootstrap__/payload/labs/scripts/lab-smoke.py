#!/usr/bin/env python3
"""Exercise the real local Lab service; uses a new synthetic run only.

No production URLs, no token output, no automatic delete of any other run.
SPECTOR_LAB_TOKEN must be set in the environment. Start the Lab binary first.
"""
import json
import os
import time
import urllib.error
import urllib.request
import uuid

BASE = "http://127.0.0.1:8092/v1/lab"
TOKEN = os.environ["SPECTOR_LAB_TOKEN"]
def req(path, method="GET", data=None, auth=True):
    headers = {"Accept": "application/json"}
    if auth:
        headers["Authorization"] = "Bearer " + TOKEN
    if data is not None:
        headers["Content-Type"] = "application/json"
    request = urllib.request.Request(BASE + path, method=method, headers=headers,
        data=None if data is None else json.dumps(data).encode())
    try:
        with urllib.request.urlopen(request, timeout=15) as r:
            return r.status, json.loads(r.read()) if r.status != 204 else None
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read())

def main():
    assert req("/runs", auth=False)[0] == 401
    status, config = req("/config")
    assert status == 200 and config["runtime_mode"] == "sandbox"
    status, scenario = req("/presets/riyadh-airport")
    assert status == 200
    scenario["name"] = "LAB-01 smoke " + uuid.uuid4().hex[:8]
    for phase in scenario["phases"]:
        phase["requests"] = 100
    run_id = str(uuid.uuid4())
    payload = {"run_id": run_id, "scenario": scenario}
    status, run = req("/runs", "POST", payload)
    assert status == 202 and run["run_id"] == run_id
    assert req("/runs", "POST", payload)[0] == 200
    changed = {**payload, "scenario": {**scenario, "seed": scenario["seed"] + 1}}
    assert req("/runs", "POST", changed)[0] == 409
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        status, detail = req("/runs/" + run_id)
        assert status == 200
        if detail["status"] in ("completed", "failed", "cancelled"):
            break
        time.sleep(.4)
    else:
        raise RuntimeError("Lab worker timed out; inspect queue and service")
    assert detail["status"] == "completed", detail.get("error_code")
    report = detail["report"]
    assert report["total_requests"] == detail["processed_requests"] == 300
    assert report["scenario_sha256"] == detail["scenario_sha256"]
    assert report["synthetic"] and report["route_evidence"]["kind"] == "assumed"
    assert req("/runs/" + run_id + "/cancel", "POST")[1]["status"] == "completed"
    assert req("/runs/" + run_id, "DELETE")[0] == 204
    assert req("/runs/" + run_id)[0] == 404
    print("PASS real Lab API: auth, idempotency, conflict, processing, report, terminal cancel, delete")

if __name__ == "__main__":
    main()
