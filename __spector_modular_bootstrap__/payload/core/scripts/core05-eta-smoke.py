#!/usr/bin/env python3
"""Native queue and pinned ETA decisions, directed fixture, 15->16 upgrade.
Only disposable loopback PostgreSQL. Production mode is a restricted-role fixture,
not an actual provider deployment. Timing SQL is only for the isolated smoke DB.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import subprocess
import tempfile
import time
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit, urlunsplit
from urllib.request import build_opener, ProxyHandler, Request
import uuid

ROOT=Path(__file__).resolve().parents[2]
OPENER=build_opener(ProxyHandler({}))
BASE="http://127.0.0.1:18114"
def uid():return str(uuid.uuid4())

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous-binary",type=Path)
    parser.add_argument("--production-role",choices=["spector_runtime"])
    parser.add_argument("--load",action="store_true",help="add 32 concurrent HTTP orders, 12 vehicles")
    args=parser.parse_args()
    dsn=os.environ["TEST_DATABASE_URL"];u=urlsplit(dsn)
    if u.scheme not in ("postgres","postgresql") or u.hostname not in ("127.0.0.1","::1") or not re.fullmatch(r"spector_(test|ci|core05_test|core05_upgrade)(_[A-Za-z0-9]+)*",u.path.lstrip("/")) or u.query or u.fragment or not u.username:
        raise SystemExit("Use a dedicated disposable loopback TEST_DATABASE_URL")
    if args.previous_binary and args.production_role:raise SystemExit("Choose one fixture")
    binary=ROOT/"target/debug/spector-backend"
    t,other=uid(),uid();token,ro,other_token=(secrets.token_urlsafe(32) for _ in range(3))
    env={k:v for k,v in os.environ.items() if not k.startswith("SPECTOR_")}
    entries=[dict(tenant_id=t,token=token,scope="read_write"),dict(tenant_id=t,token=ro,scope="read_only"),dict(tenant_id=other,token=other_token,scope="read_write")]
    env.update(DATABASE_URL=dsn,SPECTOR_RUNTIME_MODE="sandbox",SPECTOR_AUTO_MIGRATE="true",
               SPECTOR_ALLOW_INSECURE_BIND="false",SPECTOR_HTTP_ADDR="127.0.0.1:18114",SPECTOR_GRPC_ADDR="127.0.0.1:15114",
               SPECTOR_DISPATCH_WINDOW_MS="5000",SPECTOR_DISPATCH_BATCH_SIZE="8",SPECTOR_API_KEYS_JSON=json.dumps(entries))
    def sql(q):
        return subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",q],text=True).strip()
    def versions():return sql("SELECT string_agg(version::text,',' ORDER BY version) FROM _sqlx_migrations WHERE success")
    def call(path,body=None,expect=200,key=token,base=BASE):
        headers={"Content-Type":"application/json"}
        if key:headers["Authorization"]="Bearer "+key
        try:
            with OPENER.open(Request(base+path,data=json.dumps(body).encode() if body is not None else None,headers=headers),timeout=8) as r:
                assert r.status==expect,(path,r.status,expect)
                if path.startswith("/v1/trips"):assert r.headers.get("Cache-Control")=="private, no-store"
                return json.load(r)
        except HTTPError as e:
            with e:
                assert e.code==expect,(path,e.code,expect,e.read())
                return json.load(e)
    with tempfile.TemporaryDirectory() as wd:
        wd=Path(wd)
        subprocess.run([str(ROOT/"target/debug/spector-map-data"),"--root",str(wd/"maps"),"sync","maps/examples/road-graph/manifest.json","--activate"],cwd=ROOT,stdout=subprocess.DEVNULL,check=True)
        graph=wd/"graph.json"
        subprocess.run([str(ROOT/"target/debug/spector-road-graph"),"build","--map-root",str(wd/"maps"),"--region","saudi-synthetic","--release","v1","--dataset","osm","--output",str(graph)],cwd=ROOT,stdout=subprocess.DEVNULL,check=True)
        sha=json.loads(graph.read_text())["sha256"];env["SPECTOR_TRAFFIC_GRAPH_PATH"]=str(graph)
        if args.production_role:
            env.update(SPECTOR_RUNTIME_MODE="production",SPECTOR_AUTO_MIGRATE="false",SPECTOR_EXPECTED_GRAPH_SHA256=sha)
            registry=wd/"keys.json";registry.write_text(json.dumps([dict(tenant_id=e["tenant_id"],scope=e["scope"],token_sha256=hashlib.sha256(e["token"].encode()).hexdigest()) for e in entries]));registry.chmod(0o600)
            del env["SPECTOR_API_KEYS_JSON"];env["SPECTOR_API_KEYS_FILE"]=str(registry)
            subprocess.run([str(binary),"--migrate-only"],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
            subprocess.run(["psql",dsn,"-X","-v","ON_ERROR_STOP=1","-f","ops/production/runtime-grants.sql"],cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
            # Fixture user intentionally has no password and local trust is supplied by test harness.
            env["DATABASE_URL"]=urlunsplit((u.scheme,args.production_role+"@"+u.netloc.rsplit("@",1)[-1],u.path,"",""))
        def start(exe=binary,second=False):
            e=dict(env)
            if second:e.update(SPECTOR_HTTP_ADDR="127.0.0.1:18115",SPECTOR_GRPC_ADDR="127.0.0.1:15115")
            log=tempfile.TemporaryFile()
            proc=subprocess.Popen([str(exe.resolve(strict=True))],env=e,cwd=ROOT,stdout=log,stderr=log)
            target="http://127.0.0.1:18115" if second else BASE
            try:
                for _ in range(150):
                    if proc.poll() is not None:raise AssertionError("server exited")
                    try:
                        if call("/health/ready",base=target):return proc,log
                    except (URLError,AssertionError):pass
                    time.sleep(.1)
                raise AssertionError("server readiness timeout")
            except Exception:
                proc.kill();proc.wait();log.seek(0);print(log.read().decode(errors="replace")[-6000:]);log.close();raise
        def stop(proc_log):
            proc,log=proc_log
            if proc.poll() is None:proc.terminate()
            try:proc.wait(timeout=15)
            except subprocess.TimeoutExpired:proc.kill();proc.wait()
            if proc.returncode!=0:
                log.seek(0);print(log.read().decode(errors="replace")[-6000:])
            log.close()
            assert proc.returncode==0
        p=uid()
        def register(r):
            call("/v1/fleet/registry",r,201)
            call("/v1/fleet/registry/"+r["kind"]+"/"+r["id"]+"/status",dict(expected_revision=1,enabled=True))
        def car(lon,accessible,cls="comfort"):
            d,v,s=uid(),uid(),uid()
            register(dict(kind="driver",id=d,external_ref=d,fleet_id=p))
            register(dict(kind="vehicle",id=v,external_ref=v,fleet_id=p,service_class=cls,passenger_seats=4,wheelchair_accessible=accessible))
            call("/v1/fleet/sessions",dict(id=s,fleet_id=p,driver_id=d,vehicle_id=v),201)
            fix(v,lon)
            return d,v,s,lon
        def fix(v,lon):
            call("/v1/telemetry/fixes",dict(vehicle_id=v,fixes=[dict(sample_id=uid(),recorded_at_ms=int(time.time()*1000)-20,coordinate=dict(lon=lon,lat=24.7),accuracy_m=3)]),201)
        def trip(accessible=False,pickup=46.6705,dropoff=46.6718,cls="comfort"):
            tid=uid()
            call("/v1/trips",dict(id=tid,external_ref=tid,pickup=dict(lon=pickup,lat=24.7),dropoff=dict(lon=dropoff,lat=24.7),service_class=cls,passenger_count=2,wheelchair_accessible=accessible),201)
            return "/v1/trips/"+tid
        def request(rev=1,region="riyadh"):
            return dict(queue_id=uid(),expected_revision=rev,graph_sha256=sha,region=region,radius_m=1000,candidate_limit=8,max_pickup_seconds=900,avoid_tolls=False)
        def enqueue(path,q):
            return call(path+"/dispatch/queue",q)
        def wait(path,state=None,result=None):
            for _ in range(120):
                item=call(path+"/dispatch/queue")
                if (state is None or item["trip_state"]==state) and (result is None or item["last_result"]==result):return item
                time.sleep(.1)
            raise AssertionError(("queue timeout",path,item))
        legacy_trip=None
        if args.previous_binary:
            old=start(args.previous_binary)
            try:
                assert versions()==",".join(map(str,range(1,16)))
                register(dict(kind="provider",id=p,external_ref=p,label="Synthetic Riyadh fixture",provider_kind="partner"))
                d,v,s,_=car(46.6702,True)
                legacy_trip=trip(True)
                assignment=dict(command_id=uid(),expected_revision=1,transition=dict(action="assign",session_id=s,expected_session_revision=1,max_pickup_distance_m=1000))
                assert call(legacy_trip+"/commands",assignment)["trip"]["state"]=="assigned"
            finally:stop(old)
        one=start()
        try:
            assert versions()==",".join(map(str,range(1,17)))
            assert "mobility_eta_decisions_v1" in call("/v1/info")["capabilities"]
            if legacy_trip:
                assert call(legacy_trip)["state"]=="assigned"
                assert call(legacy_trip+"/eta")["live_status"]=="unpinned"
                assert call(legacy_trip+"/receipts/"+assignment["command_id"])["result"]["state"]=="assigned"
            else:register(dict(kind="provider",id=p,external_ref=p,label="Synthetic Riyadh fixture",provider_kind="partner"))
            # Wheelchair-accessible car is the nearest on actual fixture graph;
            # a flexible request and a constrained one compete for it.
            near=car(46.6704,True);far=car(46.6702,False)
            flex=trip();access=trip(True)
            preview=call(flex+"/dispatch/preview",dict(dispatch_id=uid(),expected_revision=1,graph_sha256=sha,radius_m=1000,candidate_limit=8,max_pickup_seconds=900))
            assert len(preview["ranked"])==2 and preview["ranked"][0]["vehicle_id"]==near[1],preview
            q1,q2=request(),request()
            call(flex+"/dispatch/queue",q1,403,key=ro)
            call(flex+"/dispatch/queue",q1,404,key=other_token)
            call(flex+"/dispatch/queue",{**q1,"region":"BAD"},400)
            call(flex+"/dispatch/queue",{**q1,"graph_sha256":"a"*64},400)
            assert enqueue(flex,q1)["enabled"];assert enqueue(flex,q1)["request"]==q1
            call(flex+"/dispatch/queue",{**q1,"radius_m":900},409)
            assert not call(flex+"/dispatch/queue/control",dict(queue_id=q1["queue_id"],enabled=False))["enabled"]
            time.sleep(.02)
            assert enqueue(access,q2)["enabled"]
            assert not call(access+"/dispatch/queue/control",dict(queue_id=q2["queue_id"],enabled=False))["enabled"]
            call(access+"/dispatch/queue",expect=404,key=other_token)
            assert call(flex)["state"]==call(access)["state"]=="requested"
        finally:stop(one)
        # The stopped runtime cannot make a claim. Simulate orphaned leases
        # and advance only their expiry, no mutation to trip/claim/journal.
        for path in (flex,access):
            tid=path.rsplit("/",1)[1]
            sql(f"UPDATE spector_dispatch_queue SET enabled=true,next_at_ms=1,lease_until_ms=1,attempt_id='{uid()}',batch_id='{uid()}',attempt_count=attempt_count+1 WHERE tenant_id='{t}' AND trip_id='{tid}'")
        one=start()
        two=None
        try:
            # First worker optimizes the bounded batch; second observes the
            # same durable DB. PostgreSQL tests exercise exact parallel races.
            two=start(second=True)
            wait(flex,"assigned","assigned");wait(access,"assigned","assigned")
            f=call(flex);a=call(access)
            assert f["assignment"]["vehicle_id"]==far[1] and a["assignment"]["vehicle_id"]==near[1],(f,a)
            fa=call(flex+"/dispatch/queue/history")["items"];aa=call(access+"/dispatch/queue/history")["items"]
            assert len(fa)==len(aa)==1 and fa[0]["batch_id"]==aa[0]["batch_id"],(fa,aa)
            ev=fa[0]["batch"];assert ev["planned_matches"]==2 and ev["greedy_matches"]==1,ev
            assert fa[0]["plan"]["request"]["graph_sha256"]==sha
            assert fa[0]["plan"]["traffic_status"]=="missing"
            assert call(flex+"/dispatch/"+fa[0]["attempt_id"])["trip"]["assignment"]["vehicle_id"]==far[1]
            assert call(flex+"/journal")["items"][-1]["revision"]==2
            # Routed immutable promise: same graph, exact assignment, no fabricated traffic/calibration.
            eta=call(flex+"/eta",key=ro);obs=eta["observation"];promise=obs["promise"]
            assert obs["source"]=="queue" and promise["route"]["graph_sha256"]==sha
            assert promise["route"]["traffic_status"]=="missing" and promise["calibration"]["samples"]==0
            assert eta["live_status"]=="estimated" and eta["live"]["leg"]=="pickup",eta
            assert call(flex+"/eta")["observation"]["promise"]==promise
            call(flex+"/eta",expect=404,key=other_token)
            call(flex+"/eta",expect=401,key=None)
            # Decline: add a third accessible car, never re-offer the first driver.
            third=car(46.6703,False)
            call(flex+"/commands",dict(command_id=uid(),expected_revision=2,transition=dict(action="release",reason="driver_declined")))
            wait(flex,"assigned","assigned")
            assert call(flex)["assignment"]["vehicle_id"]==third[1]
            last=call(flex+"/dispatch/queue/history")["items"][-1]
            assert last["prior_offer_exclusions"]>=1 and last["trip_revision"]==3 and last["sequence"]>fa[0]["sequence"]
            assert call(flex+"/dispatch/queue/history?after_sequence="+str(fa[0]["sequence"]))["items"]==[last]
            new=call(flex+"/eta")["observation"]
            assert new["assignment_revision"]>obs["assignment_revision"] and new["promise"]["dispatch_id"]!=promise["dispatch_id"]
            fix(third[1],third[3])
            for action in ("accept","arrive","start","complete"):
                before=call(flex)
                call(flex+"/commands",dict(command_id=uid(),expected_revision=before["revision"],transition=dict(action=action)))
                current=call(flex+"/eta")
                assert current["observation"]["promise"]==new["promise"]
                if action=="arrive":assert current["live_status"]=="at_pickup"
                if action=="start":assert current["live_status"]=="estimated" and current["live"]["leg"]=="passenger",current
            assert current["state"]=="completed" and current["live_status"]=="historical"
            assert all(current["observation"][k] for k in ("accepted_at_ms","arrived_at_ms","started_at_ms","completed_at_ms","closed_at_ms"))
            now=int(time.time()*1000)
            report=call(f"/v1/eta/calibration?from_ms={now-120000}&to_ms={now+1000}",key=ro)["report"]
            assert report["total"]["predicted"]>=3 and report["total"]["pickup_operational_error"]["samples"]>=1,report
            assert call(f"/v1/eta/calibration?from_ms={now-120000}&to_ms={now+1000}",key=other_token)["report"]["total"]["assignments"]==0
            if args.load:
                from concurrent.futures import ThreadPoolExecutor
                # Separate service class and batch partition keep the workload
                # distinct from other synthetic orders in this same tenant.
                load_cars=[car(46.6702+(i%3)*.0001,False,"business") for i in range(12)]
                def submit(i):
                    path=trip(cls="business")
                    q=request(region="riyadh-load")
                    enqueue(path,q)
                    return path
                with ThreadPoolExecutor(max_workers=8) as pool:
                    load_paths=list(pool.map(submit,range(32)))
                for _ in range(150):
                    results=[call(path) for path in load_paths]
                    if sum(x["state"]=="assigned" for x in results)==12:break
                    time.sleep(.1)
                assigned=[x for x in results if x["state"]=="assigned"]
                assert len(assigned)==12 and len({x["assignment"]["vehicle_id"] for x in assigned})==12
                assert set(x["assignment"]["vehicle_id"] for x in assigned)=={c[1] for c in load_cars}
                assert all(x["state"] in ("requested","assigned") for x in results)
                for path,x in zip(load_paths,results):
                    if x["state"]=="assigned":
                        qs=call(path+"/dispatch/queue/history")["items"]
                        assert sum(a["result"]=="assigned" for a in qs)==1
                    else:
                        qv=call(path+"/dispatch/queue")
                        call(path+"/dispatch/queue/control",dict(queue_id=qv["request"]["queue_id"],enabled=False))
                print("CORE-05 actual HTTP workload: 32 concurrent orders, 12 vehicles, 12 unique assignments, 20 requested; two native replicas PASS")
            # Explicit no-supply and no-route, with no fabricated assignment.
            spare=car(46.6702,False)
            n=trip(cls="business");enqueue(n,request());wait(n,"requested","no_eligible_supply")
            dead=trip(dropoff=46.8);enqueue(dead,request());wait(dead,"requested","no_feasible_route")
            # The FIFO protection uses published pickup policy even if queue is empty.
            now=int(time.time()*1000)
            policy=dict(id=uid(),code="ruh-"+uid(),version=1,graph_sha256=sha,
                 source="operator_approved" if args.production_role else "synthetic",approval_ref="fixture-only",
                 valid_from_ms=now-60000,valid_until_ms=now+600000,service=dict(kind="airport_queue",airport_iata="RUH",terminal="Fixture",
                 pickup=dict(center=dict(lon=46.6705,lat=24.7),radius_m=30),
                 staging=dict(center=dict(lon=46.6703,lat=24.7),radius_m=40),
                 fleet_ids=[p],service_class="comfort",capacity=2,ticket_ttl_seconds=300,max_pickup_radius_m=1000,max_pickup_seconds=300,avoid_tolls=False))
            call("/v1/mobility/policies",policy,201)
            airport=trip();call(airport+"/dispatch/queue",request(),400)
            assert call(airport)["state"]=="requested"
            # No ordinary queue can steal a street-hail car.
            h=car(46.6701,False)
            call("/v1/fleet/sessions/"+h[2]+"/channel-events",dict(schema_version=1,event_id=uid(),expected_revision=0,
                source="operator_attested" if args.production_role else "synthetic",source_id="test-only",
                observed_at_ms=int(time.time()*1000)-10,action=dict(kind="available")),201)
            call("/v1/fleet/sessions/"+h[2]+"/channel-events",dict(schema_version=1,event_id=uid(),expected_revision=1,
                source="operator_attested" if args.production_role else "synthetic",source_id="test-only",
                observed_at_ms=int(time.time()*1000)-1,action=dict(kind="claim",claim_id=uid(),channel="street_hail")),201)
            c=call("/v1/fleet/candidates?lon=46.6701&lat=24.7&radius_m=1000&limit=100")["candidates"]
            assert all(v["vehicle_id"]!=h[1] for v in c)
            print("CORE-05 actual graph and ETA commitments: 2 matches versus 1 greedy; leases/restart, retry excluding declined driver, no-supply/no-route, scope and airport/street exclusion PASS")
            if args.previous_binary:print("CORE-05 native 15->16 migration, old claim and immutable receipt survived PASS")
            if args.production_role:print("CORE-05 restricted production-mode role + pinned fixture graph, actual queue DML and audit PASS")
        finally:
            if two:stop(two)
            stop(one)
if __name__=="__main__":main()
