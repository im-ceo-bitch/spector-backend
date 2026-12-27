#!/usr/bin/env python3
"""Actual Rust process restart and optional 13->14 native upgrade, test DB only."""
import argparse
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import build_opener, ProxyHandler, Request
import uuid

ROOT=Path(__file__).resolve().parents[2]
BASE="http://127.0.0.1:18113"
OPENER=build_opener(ProxyHandler({}))


def uid():
    return str(uuid.uuid4())


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous-binary",type=Path,help="Trusted CORE-02 native executable; requires empty upgrade DB")
    args=parser.parse_args()
    dsn=os.environ["TEST_DATABASE_URL"]
    u=urlsplit(dsn)
    if (u.scheme not in ("postgres","postgresql") or u.hostname not in ("127.0.0.1","::1")
            or not re.fullmatch(r"spector_(test|ci|core03_test|core03_upgrade)(_[A-Za-z0-9]+)?",u.path.lstrip("/"))
            or u.query or u.fragment or not u.username):
        raise SystemExit("Use a dedicated disposable loopback TEST_DATABASE_URL")
    tenant,other_tenant=uid(),uid()
    token,readonly,other=(secrets.token_urlsafe(32) for _ in range(3))
    env={k:v for k,v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn,SPECTOR_RUNTIME_MODE="sandbox",SPECTOR_AUTO_MIGRATE="true",
               SPECTOR_ALLOW_INSECURE_BIND="false",SPECTOR_HTTP_ADDR="127.0.0.1:18113",SPECTOR_GRPC_ADDR="127.0.0.1:15113",
               SPECTOR_API_KEYS_JSON=json.dumps([dict(tenant_id=tenant,token=token,scope="read_write"),
                dict(tenant_id=tenant,token=readonly,scope="read_only"),dict(tenant_id=other_tenant,token=other,scope="read_write")]))
    def call(path,body=None,expect=200,key=token):
        data=json.dumps(body).encode() if body is not None else None
        headers={"Content-Type":"application/json"}
        if key:headers["Authorization"]="Bearer "+key
        try:
            with OPENER.open(Request(BASE+path,data=data,headers=headers),timeout=4) as r:
                assert r.status==expect,(path,r.status,expect)
                if path.startswith("/v1/trips"):assert r.headers.get("Cache-Control")=="private, no-store"
                return json.load(r)
        except HTTPError as e:
            with e:
                assert e.code==expect,(path,e.code,expect,e.read())
                return json.load(e)
    def sql(q):
        return subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",q],text=True).strip()
    def versions():
        return sql("SELECT string_agg(version::text,',' ORDER BY version) FROM _sqlx_migrations WHERE success")
    def phase(fn,binary=ROOT/"target/debug/spector-backend"):
        with tempfile.TemporaryFile() as log:
            proc=subprocess.Popen([str(binary.resolve(strict=True))],env=env,cwd=ROOT,stdout=log,stderr=log)
            try:
                deadline=time.monotonic()+30
                while time.monotonic()<deadline:
                    if proc.poll() is not None:raise RuntimeError("server exited before ready")
                    try:
                        if call("/health/ready").get("ready"):break
                    except (URLError,TimeoutError,OSError,AssertionError):pass
                    time.sleep(0.15)
                else:raise RuntimeError("readiness timed out")
                fn()
            finally:
                if proc.poll() is None:proc.terminate()
                try:proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    proc.kill();proc.wait();raise
            assert proc.returncode==0
    trip,p,d,v,s=(uid() for _ in range(5))
    path="/v1/trips/"+trip
    assign=dict(command_id=uid(),expected_revision=1,transition=dict(action="assign",session_id=s,expected_session_revision=1,max_pickup_distance_m=1000))
    def seed():
        for r in [dict(kind="provider",id=p,external_ref=p,label="Riyadh synthetic",provider_kind="partner"),
                  dict(kind="driver",id=d,external_ref=d,fleet_id=p),
                  dict(kind="vehicle",id=v,external_ref=v,fleet_id=p,service_class="comfort",passenger_seats=4)]:
            call("/v1/fleet/registry",r,201)
            call("/v1/fleet/registry/"+r["kind"]+"/"+r["id"]+"/status",dict(expected_revision=1,enabled=True))
        call("/v1/fleet/sessions",dict(id=s,fleet_id=p,driver_id=d,vehicle_id=v),201)
        call("/v1/telemetry/fixes",dict(vehicle_id=v,fixes=[dict(sample_id=uid(),recorded_at_ms=int(time.time()*1000)-100,coordinate=dict(lon=46.67,lat=24.7),accuracy_m=3)]),201)
        call("/v1/trips",dict(id=trip,external_ref=trip,pickup=dict(lon=46.67,lat=24.7),dropoff=dict(lon=46.68,lat=24.71),
            service_class="comfort",passenger_count=1,wheelchair_accessible=False),201)
        assert call(path+"/commands",assign)["trip"]["state"]=="assigned"
    def before():
        assert "trip_recovery_rest_v1" in call("/v1/info")["capabilities"]
        seed()
        view=call(path+"/recovery",key=readonly)
        assert view["control"]["assignment_attempts"]==1 and view["control"]["due_at_ms"]==view["trip"]["updated_at_ms"]+45000
        call(path+"/recovery",expect=401,key=None)
        call(path+"/recovery",expect=404,key=other)
    def after():
        deadline=time.monotonic()+12
        while time.monotonic()<deadline:
            view=call(path+"/recovery")
            if view["trip"]["state"]=="requested":break
            time.sleep(.2)
        else:raise AssertionError("recovery worker did not resume due trip")
        assert view["trip"]["revision"]==3 and view["trip"]["assignment"] is None
        events=call(path+"/recovery/events")["items"]
        assert len(events)==1 and events[0]["kind"]=="offer_timeout" and events[0]["operator_command"] is None
        assert call(path+"/receipts/"+assign["command_id"])["result"]["state"]=="assigned"
        assert call(path+"/commands",assign)["replayed"]
        call(path+"/commands",dict(command_id=uid(),expected_revision=2,transition=dict(action="accept")),409)
        # Explicitly reassign the same booking through the real guarded API.
        retry={**assign,"command_id":uid(),"expected_revision":3}
        assert call(path+"/commands",retry)["trip"]["revision"]==4
        assert call(path+"/recovery")["control"]["assignment_attempts"]==2
        req=dict(command_id=uid(),expected_revision=4,resolution="reassign",expected_session_id=s,passenger_not_onboard=True,evidence_ref="fixture-dispatch-review")
        call(path+"/recovery/resolve",req,403,key=readonly)
        call(path+"/recovery/resolve",req,404,key=other)
        x=call(path+"/recovery/resolve",req)
        y=call(path+"/recovery/resolve",req)
        assert not x["replayed"] and y["replayed"] and x["event"]==y["event"]
        assert x["event"]["trip"]["state"]=="requested"
        assert len(call(path+"/recovery/events?after_sequence=1&limit=1")["items"])==1
    if args.previous_binary is None:
        phase(before)
        # Real process is stopped. Accelerate only this fixture's timeout;
        # public APIs have no time injection, actual worker uses DB clock.
        sql("UPDATE spector_trip_control SET due_at_ms=floor(extract(epoch FROM clock_timestamp())*1000)::bigint-1 "
            f"WHERE tenant_id='{tenant}' AND trip_id='{trip}'")
        phase(after)
        print("CORE-03 restart: durable due row, automatic release, exact receipt, late accept rejection, reassign, operator replay/tenant scope PASS")
    else:
        def legacy():
            assert versions()==",".join(map(str,range(1,14)))
            seed()
        def upgraded():
            assert versions()==",".join(map(str,range(1,15)))
            view=call(path+"/recovery")
            assert view["trip"]["state"]=="assigned" and view["trip"]["revision"]==2
            assert view["control"]["review_reason"]=="legacy_active_review" and view["control"]["due_at_ms"] is None
            assert view["control"]["assignment_attempts"]==1
            assert call(path+"/receipts/"+assign["command_id"])["result"]["revision"]==2
            time.sleep(2.2)
            assert call(path+"/recovery")["trip"]["state"]=="assigned"
            assert not call(path+"/recovery/events")["items"]
        phase(legacy,args.previous_binary)
        phase(upgraded)
        print("CORE-03 native 13->14 upgrade: active prior assignment and receipt survive, explicit legacy review, no auto-release PASS")


if __name__=="__main__":
    main()
