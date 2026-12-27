#!/usr/bin/env python3
"""Native graph-backed CORE-06 end-to-end tests. Disposable loopback DB only.
Synthetic historical aggregates, no live fleet/demand. Test DBA inserts fixture
history (not exposed as a production endpoint). Supports previous release and
restricted production-mode fixture.
"""
import argparse, hashlib, json, os, re, secrets, subprocess, tempfile, time, uuid
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit, urlunsplit
from urllib.request import build_opener, ProxyHandler, Request
ROOT=Path(__file__).resolve().parents[2]
BASE="http://127.0.0.1:18116"; OPEN=build_opener(ProxyHandler({}))
SLOT=1800000; WEEK=7*86400000
def uid(): return str(uuid.uuid4())
def main():
    pa=argparse.ArgumentParser(description=__doc__)
    pa.add_argument("--previous-binary",type=Path)
    pa.add_argument("--production-role",choices=["spector_runtime"])
    args=pa.parse_args()
    dsn=os.environ["TEST_DATABASE_URL"];u=urlsplit(dsn)
    if u.scheme not in ("postgres","postgresql") or u.hostname not in ("127.0.0.1","::1") or not re.fullmatch(r"spector_core06_(test|upgrade)(_[A-Za-z0-9]+)*",u.path.lstrip("/")) or u.query or u.fragment or not u.username:
        raise SystemExit("Use a fresh disposable loopback CORE-06 TEST_DATABASE_URL")
    if args.previous_binary and args.production_role:raise SystemExit("Choose one fixture")
    t,other=uid(),uid();token,ro,other_token=(secrets.token_urlsafe(32) for _ in range(3))
    keys=[dict(tenant_id=t,token=token,scope="read_write"),dict(tenant_id=t,token=ro,scope="read_only"),dict(tenant_id=other,token=other_token,scope="read_write")]
    binary=ROOT/"target/debug/spector-backend"
    env={k:v for k,v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn,SPECTOR_RUNTIME_MODE="sandbox",SPECTOR_AUTO_MIGRATE="true",SPECTOR_ALLOW_INSECURE_BIND="false",
        SPECTOR_HTTP_ADDR="127.0.0.1:18116",SPECTOR_GRPC_ADDR="127.0.0.1:15116",SPECTOR_API_KEYS_JSON=json.dumps(keys))
    def sql(query):
        return subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",query],text=True).strip()
    def call(path,body=None,expect=200,key=token):
        h={"Content-Type":"application/json"}
        if key: h["Authorization"]="Bearer "+key
        try:
            with OPEN.open(Request(BASE+path,data=json.dumps(body).encode() if body is not None else None,headers=h),timeout=12) as r:
                assert r.status==expect,(path,r.status,expect)
                if path.startswith("/v1/demand"):assert r.headers.get("Cache-Control")=="private, no-store"
                return json.load(r)
        except HTTPError as e:
            with e:
                assert e.code==expect,(path,e.code,expect,e.read())
                return json.load(e)
    with tempfile.TemporaryDirectory() as wd:
        wd=Path(wd);graph=wd/"graph.json"
        subprocess.run([str(ROOT/"target/debug/spector-map-data"),"--root",str(wd/"maps"),"sync","maps/examples/road-graph/manifest.json","--activate"],cwd=ROOT,stdout=subprocess.DEVNULL,check=True)
        subprocess.run([str(ROOT/"target/debug/spector-road-graph"),"build","--map-root",str(wd/"maps"),"--region","saudi-synthetic","--release","v1","--dataset","osm","--output",str(graph)],cwd=ROOT,stdout=subprocess.DEVNULL,check=True)
        sha=json.loads(graph.read_text())["sha256"];env["SPECTOR_TRAFFIC_GRAPH_PATH"]=str(graph)
        if args.production_role:
            env.update(SPECTOR_RUNTIME_MODE="production",SPECTOR_AUTO_MIGRATE="false",SPECTOR_EXPECTED_GRAPH_SHA256=sha)
            registry=wd/"keys.json";registry.write_text(json.dumps([dict(tenant_id=e["tenant_id"],scope=e["scope"],token_sha256=hashlib.sha256(e["token"].encode()).hexdigest()) for e in keys]));registry.chmod(0o600)
            del env["SPECTOR_API_KEYS_JSON"];env["SPECTOR_API_KEYS_FILE"]=str(registry)
            subprocess.run([str(binary),"--migrate-only"],env=env,cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
            subprocess.run(["psql",dsn,"-X","-v","ON_ERROR_STOP=1","-f","ops/production/runtime-grants.sql"],cwd=ROOT,check=True,stdout=subprocess.DEVNULL)
            env["DATABASE_URL"]=urlunsplit((u.scheme,args.production_role+"@"+u.netloc.rsplit("@",1)[-1],u.path,"",""))
        def start(exe=binary):
            log=tempfile.TemporaryFile();p=subprocess.Popen([str(exe.resolve(strict=True))],cwd=ROOT,env=env,stdout=log,stderr=log)
            try:
                for _ in range(150):
                    if p.poll() is not None:raise AssertionError("server exited")
                    try:
                        if call("/health/ready"):return (p,log)
                    except (URLError,AssertionError):pass
                    time.sleep(.1)
                raise AssertionError("readiness timeout")
            except Exception:
                p.kill();p.wait();log.seek(0);print(log.read().decode(errors="replace")[-6000:]);log.close();raise
        def stop(pl):
            p,log=pl
            if p.poll() is None:p.terminate()
            try:p.wait(timeout=15)
            except subprocess.TimeoutExpired:p.kill();p.wait()
            if p.returncode!=0:log.seek(0);print(log.read().decode(errors="replace")[-6000:])
            log.close();assert p.returncode==0
        now=int(time.time()*1000);target=(now//SLOT+1)*SLOT
        cov=dict(slot_start_ms=target-WEEK,evidence_ref="legacy-coverage")
        if args.previous_binary:
            p=start(args.previous_binary)
            try:
                assert sql("SELECT max(version) FROM _sqlx_migrations")=="16"
                assert call("/v1/demand/coverage",cov,201)["replayed"] is False
            finally:stop(p)
        p=start()
        try:
            assert sql("SELECT max(version) FROM _sqlx_migrations")=="17"
            if args.previous_binary:assert call("/v1/demand/coverage",cov)["replayed"]
            assert "demand_positioning_rest_v2" in call("/v1/info")["capabilities"]
            # Broad enough not to trip floating-point minimum rectangle width.
            zones=[dict(id="west",west=46.669,east=46.6707,south=24.699,north=24.701),
                   dict(id="east",west=46.6707,east=46.6725,south=24.699,north=24.701)]
            source="operator_approved" if args.production_role else "synthetic";mode=env["SPECTOR_RUNTIME_MODE"]
            ref=dict(policy_id="ruh-synthetic",version=1);prefix="/v1/demand/v2"
            policy=dict(schema_version=2,reference=ref,graph_sha256=sha,source=source,approval_ref="fixture-only",
                valid_from_ms=now-60000,valid_until_ms=now+7200000,analysis=dict(market="ruh-fixture",service_class="comfort",zones=zones,trips_per_vehicle=1,reserve_vehicles_per_zone=0),
                demand_scope="online_only",staging=[dict(zone_id="east",coordinate=dict(lon=46.6718,lat=24.7),approval_ref="fixture-staging")],
                restricted_areas=[],max_relocations=4,max_deadhead_seconds=300,max_deadhead_meters=1000,
                economics=dict(fuel_and_vehicle_halalas_per_km=100,driver_time_halalas_per_minute=100,assumed_incremental_trip_margin_halalas=2000,max_move_cost_halalas=1000,min_net_benefit_halalas=100))
            def publish(policy):
                assert call(prefix+"/policies",policy,201)["replayed"] is False
            call(prefix+"/policies",policy,403,key=ro)
            call(prefix+"/policies",{**policy,"source":"synthetic" if args.production_role else "operator_approved"},400)
            publish(policy)
            assert call(prefix+"/policies",policy)["replayed"]
            call(prefix+"/policies",{**policy,"max_relocations":1},409)
            call(prefix+"/snapshot",ref,401,key=None);call(prefix+"/snapshot",ref,409,key=other_token)
            cold=call(prefix+"/snapshot",ref,key=ro);assert cold["zones"][1]["planning"]["expected_requests_milli"] is None
            # Fill 8 retrospective comparable slots x 5 weeks. The fixed synthetic
            # east pattern is [5,5,5,100,5] (one old outlier); west is attested 0.
            # Generate immutable historic intake records in this isolated DB only.
            # Oldest slot may be >35 days: simulate attestation at the slot end.
            statements=[]
            for i in range(8):
                for j,count in enumerate([5,5,5,100,5]):
                    start=target-(7-i)*SLOT-(j+1)*WEEK
                    statements.append(f"INSERT INTO spector_demand_coverage(tenant_id,slot_start_ms,evidence_ref,mode,recorded_at_ms) VALUES('{t}',{start},'fixture-history','{mode}',{start+SLOT}) ON CONFLICT DO NOTHING")
                    # No customer identifiers or real GPS. gen_random_uuid is built in.
                    statements.append(f"""INSERT INTO spector_trips(tenant_id,id,external_ref,request,state,revision,terminal_reason,created_at_ms,updated_at_ms)
                        SELECT '{t}',id,id::text,jsonb_build_object('id',id,'external_ref',id::text,'pickup',jsonb_build_object('lon',46.6718,'lat',24.7),'dropoff',jsonb_build_object('lon',46.6702,'lat',24.7),'service_class','comfort','passenger_count',1,'wheelchair_accessible',false),'cancelled',1,'no_supply',{start+1},{start+1}
                        FROM (SELECT gen_random_uuid() AS id FROM generate_series(1,{count})) x""")
            sql("BEGIN;"+";".join(statements)+";COMMIT;")
            # Explicit offline coverage vs fulfilled lower bound; immutable and tenant scoped.
            obs=dict(policy=ref,zone_id="east",slot_start_ms=target-2*SLOT,coverage="served_only",count=8,evidence_ref="fixture-street-served")
            call(prefix+"/offline-observations",obs,403,key=ro);call(prefix+"/offline-observations",obs,409,key=other_token)
            assert not call(prefix+"/offline-observations",obs,201)["replayed"]
            assert call(prefix+"/offline-observations",obs)["replayed"]
            call(prefix+"/offline-observations",{**obs,"count":9},409)
            call(prefix+"/offline-observations",{**obs,"slot_start_ms":target},400)
            # Create real current supply, API and no fabricated historical location.
            provider=uid()
            def register(r):
                call("/v1/fleet/registry",r,201)
                call("/v1/fleet/registry/"+r["kind"]+"/"+r["id"]+"/status",dict(expected_revision=1,enabled=True))
            register(dict(kind="provider",id=provider,external_ref=provider,label="Synthetic fixture",provider_kind="partner"))
            def car(lon):
                d,v,s=uid(),uid(),uid()
                register(dict(kind="driver",id=d,external_ref=d,fleet_id=provider))
                register(dict(kind="vehicle",id=v,external_ref=v,fleet_id=provider,service_class="comfort",passenger_seats=4,wheelchair_accessible=False))
                call("/v1/fleet/sessions",dict(id=s,fleet_id=provider,driver_id=d,vehicle_id=v),201)
                fix(v,lon)
                return d,v,s,lon
            def fix(v,lon):
                call("/v1/telemetry/fixes",dict(vehicle_id=v,fixes=[dict(sample_id=uid(),recorded_at_ms=int(time.time()*1000)-25,coordinate=dict(lon=lon,lat=24.7),accuracy_m=3)]),201)
            cars=[car(46.6702),car(46.6703)]
            street=car(46.6701)
            call("/v1/fleet/sessions/"+street[2]+"/channel-events",dict(schema_version=1,event_id=uid(),expected_revision=0,source="operator_attested" if args.production_role else "synthetic",source_id="fixture",observed_at_ms=int(time.time()*1000)-10,action=dict(kind="available")),201)
            call("/v1/fleet/sessions/"+street[2]+"/channel-events",dict(schema_version=1,event_id=uid(),expected_revision=1,source="operator_attested" if args.production_role else "synthetic",source_id="fixture",observed_at_ms=int(time.time()*1000)-1,action=dict(kind="claim",claim_id=uid(),channel="street_hail")),201)
            def trip():
                rid=uid()
                call("/v1/trips",dict(id=rid,external_ref=rid,pickup=dict(lon=46.6702,lat=24.7),dropoff=dict(lon=46.6718,lat=24.7),service_class="comfort",passenger_count=1,wheelchair_accessible=False),201)
                return rid
            # At least five recent pickup/destination requests for privacy-reduced flows.
            current=[trip() for _ in range(5)]
            for rid in current:call("/v1/trips/"+rid+"/commands",dict(command_id=uid(),expected_revision=1,transition=dict(action="cancel",reason="rider_cancelled")))
            snap=call(prefix+"/snapshot",ref,key=ro)
            west,east=snap["zones"];f=east["planning"]
            assert west["available_vehicles"]==2 and west["conservative_donor_budget"]==2,snap
            assert east["available_vehicles"]==0 and east["conservative_recipient_need"]==5
            assert f["method"]=="weekly_median" and f["heldout_baseline"]["mae_milli"]==19000 and f["heldout_selected"]["mae_milli"]==0 and f["quality_gate_passed"]
            assert east["previous_offline"]["coverage"]=="served_only" and east["offline"]["expected_requests_milli"] is None
            assert snap["current_destination_flows"]["flows"]==[dict(from_zone="west",to_zone="east",requests=5)],snap
            before=sql(f"SELECT count(*) FROM spector_trips WHERE tenant_id='{t}' AND state='assigned'")
            for car_ in cars:fix(car_[1],car_[3])
            plan=call(prefix+"/positioning",ref,key=ro)
            # At the half-hour cutoff a relocation might not arrive in time;
            # test fixture should be run away from cutoff for routed assertion.
            assert plan["status"]=="advisory",plan
            assert len(plan["recommendations"])==2 and {r["session_id"] for r in plan["recommendations"]}=={c[2] for c in cars},plan
            assert plan["comparison"]["no_relocation_point_deficit_vehicles"]==5 and plan["comparison"]["advisory_point_deficit_vehicles"]==3
            assert plan["comparison"]["advisory_deadhead_distance_m"]>0 and plan["comparison"]["scenario_move_cost_halalas"]>0
            assert plan["route_evaluation"]["graph_sha256"]==sha and plan["route_evaluation"]["traffic_status"]=="missing"
            assert len(plan["transfers"])==1 and plan["transfers"][0]["vehicle_count"]==2
            assert sql(f"SELECT count(*) FROM spector_trips WHERE tenant_id='{t}' AND state='assigned'")==before
            assert "coordinate" not in plan["recommendations"][0] and "driver_id" not in plan["recommendations"][0]
            # Outstanding local requests prevent moving supply away irrespective of historical surplus.
            waiting=trip()
            blocked=call(prefix+"/positioning",ref)
            assert blocked["snapshot"]["zones"][0]["pending_requests"]==1 and blocked["snapshot"]["zones"][0]["conservative_donor_budget"]==0
            assert blocked["recommendations"]==[]
            # Existing atomic claim immediately excludes one donor; no movement was applied.
            call("/v1/trips/"+waiting+"/commands",dict(command_id=uid(),expected_revision=1,transition=dict(action="assign",session_id=cars[0][2],expected_session_revision=1,max_pickup_distance_m=1000)))
            plan=call(prefix+"/positioning",ref)
            assert plan["status"]=="advisory" and [r["session_id"] for r in plan["recommendations"]]==[cars[1][2]],plan
            # Explicit external policy lack of graph pin does not produce estimates.
            wrong_ref=dict(policy_id="other-graph",version=1);publish({**policy,"reference":wrong_ref,"graph_sha256":"a"*64})
            assert call(prefix+"/positioning",wrong_ref)["status"]=="graph_changed"
            # Offline combined scope requires aligned complete counts, served_only never supplies them.
            combined_ref=dict(policy_id="comb",version=1);publish({**policy,"reference":combined_ref,"demand_scope":"online_and_offline"})
            combo=call(prefix+"/snapshot",combined_ref)
            assert combo["zones"][1]["online"]["expected_requests_milli"]==5000 and combo["zones"][1]["planning"]["expected_requests_milli"] is None
            assert call(prefix+"/positioning",combined_ref)["recommendations"]==[]
            # Complete, disjoint offline requests are included only for aligned slots.
            for week in range(1,5):
                for zone_id,count in (("west",0),("east",3)):
                    o=dict(policy=combined_ref,zone_id=zone_id,slot_start_ms=target-week*WEEK,coverage="complete_requests",count=count,evidence_ref="fixture-disjoint-offline")
                    assert not call(prefix+"/offline-observations",o,201)["replayed"]
            combo=call(prefix+"/snapshot",combined_ref)
            assert combo["zones"][1]["offline"]["expected_requests_milli"]==3000
            assert combo["zones"][1]["planning"]["comparable_requests"]==[8,8,8,103]
            assert combo["zones"][1]["planning"]["expected_requests_milli"]==17500
            assert not combo["zones"][1]["planning"]["quality_gate_passed"]
            assert not call(prefix+"/positioning",combined_ref)["recommendations"]
            # A staging point away from the routable fixture has no invented direct distance ETA.
            far_ref=dict(policy_id="off-road",version=1)
            publish({**policy,"reference":far_ref,"staging":[dict(zone_id="east",coordinate=dict(lon=46.6724,lat=24.7009),approval_ref="fixture-off-road")]})
            assert call(prefix+"/positioning",far_ref)["recommendations"]==[]
            # Operator-economic limits prohibit unprofitable scenario movement.
            costly_ref=dict(policy_id="cost-cap",version=1)
            publish({**policy,"reference":costly_ref,"economics":{**policy["economics"],"max_move_cost_halalas":1}})
            assert call(prefix+"/positioning",costly_ref)["recommendations"]==[]

            # Approved airport pickup and staging circles conservatively protect overlapping zones.
            ap=dict(id=uid(),code="ruh-fixture-"+uid(),version=1,graph_sha256=sha,source=source,approval_ref="fixture-only",valid_from_ms=now-60000,valid_until_ms=now+600000,
                service=dict(kind="airport_queue",airport_iata="RUH",terminal="Fixture",pickup=dict(center=dict(lon=46.6718,lat=24.7),radius_m=30),staging=dict(center=dict(lon=46.6703,lat=24.7),radius_m=30),fleet_ids=[provider],service_class="comfort",capacity=10,ticket_ttl_seconds=300,max_pickup_radius_m=1000,max_pickup_seconds=300,avoid_tolls=True))
            call("/v1/mobility/policies",ap,201)
            protected=call(prefix+"/positioning",ref)
            assert protected["snapshot"]["zones"][1]["protected"] and not protected["recommendations"]
            # Version supersession and operator-restriction handling.
            new=dict(policy_id=ref["policy_id"],version=2)
            publish({**policy,"reference":new,"restricted_areas":[zones[0]],"staging":[]})
            call(prefix+"/snapshot",ref,409)
            assert call(prefix+"/snapshot",new)["zones"][0]["protected"]
            print("CORE-06 actual HTTP / PostgreSQL / directed fixture: independent holdout, immutable offline aggregate, privacy-reduced OD, routed relocation 2 of 5 deficit -> 3, no trip writes, busy/street/airport exclusion, graph pin, scopes, versions PASS")
            if args.production_role:print("CORE-06 restricted production-mode role + pinned fixture PASS")
            if args.previous_binary:print("CORE-05 native binary -> CORE-06 migration 16->17, immutable coverage receipt preserved PASS")
        finally:stop(p)
if __name__=="__main__":main()
