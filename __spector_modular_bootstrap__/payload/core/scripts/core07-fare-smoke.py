#!/usr/bin/env python3
"""CORE-07 real HTTP, directed synthetic map graph and disposable PostgreSQL.
No payments or real driver/user data. Supports schema-17 upgrade and restricted role.
"""
import argparse, hashlib, json, os, re, secrets, subprocess, tempfile, time, uuid
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit, urlunsplit
from urllib.request import build_opener, ProxyHandler, Request
ROOT=Path(__file__).resolve().parents[2]
BASE="http://127.0.0.1:18118"; OPEN=build_opener(ProxyHandler({}))
from concurrent.futures import ThreadPoolExecutor
def uid(): return str(uuid.uuid4())
def main():
    pa=argparse.ArgumentParser(description=__doc__)
    pa.add_argument("--previous-binary",type=Path)
    pa.add_argument("--production-role",choices=["spector_runtime"])
    args=pa.parse_args()
    dsn=os.environ["TEST_DATABASE_URL"];u=urlsplit(dsn)
    if u.scheme not in ("postgres","postgresql") or u.hostname not in ("127.0.0.1","::1") or not re.fullmatch(r"spector_core07_(test|upgrade)(_[A-Za-z0-9]+)*",u.path.lstrip("/")) or u.query or u.fragment or not u.username:
        raise SystemExit("Use a fresh disposable loopback CORE-07 TEST_DATABASE_URL")
    if args.previous_binary and args.production_role:raise SystemExit("Choose one fixture")
    t,other=uid(),uid();token,ro,other_token=(secrets.token_urlsafe(32) for _ in range(3))
    keys=[dict(tenant_id=t,token=token,scope="read_write"),dict(tenant_id=t,token=ro,scope="read_only"),dict(tenant_id=other,token=other_token,scope="read_write")]
    binary=ROOT/"target/debug/spector-backend"
    env={k:v for k,v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn,SPECTOR_RUNTIME_MODE="sandbox",SPECTOR_AUTO_MIGRATE="true",SPECTOR_ALLOW_INSECURE_BIND="false",
        SPECTOR_HTTP_ADDR="127.0.0.1:18118",SPECTOR_GRPC_ADDR="127.0.0.1:15118",SPECTOR_API_KEYS_JSON=json.dumps(keys))
    def sql(query):
        return subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",query],text=True).strip()
    def call(path,body=None,expect=200,key=token):
        h={"Content-Type":"application/json"}
        if key: h["Authorization"]="Bearer "+key
        try:
            with OPEN.open(Request(BASE+path,data=json.dumps(body).encode() if body is not None else None,headers=h),timeout=12) as r:
                assert r.status==expect,(path,r.status,expect)
                if path.startswith(("/v1/trips","/v1/fare","/v1/demand")):assert r.headers.get("Cache-Control")=="private, no-store"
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
        source="operator_attested" if args.production_role else "synthetic"
        pol="/v1/fare/tariffs"
        now_ms=lambda:int(time.time()*1000)
        def tariff(**changes):
            n=now_ms()
            return dict(id=uid(),code="fixture-"+uid(),version=1,market="riyadh",service_class="comfort",kind="app_upfront",source=source,
                approval_ref="fixture-only",graph_sha256=sha,valid_from_ms=n-60000,valid_until_ms=n+600000,quote_ttl_seconds=120,
                base_halalas=500,per_km_halalas=200,per_minute_halalas=60,booking_halalas=100,fixed_discount_halalas=0,
                multiplier_bps=10000,max_multiplier_bps=10000,min_halalas=0,max_halalas=5000,
                tax=dict(mode="inclusive",vat_bps=1500,treatment_ref="fixture-vat"),platform_share_bps=1500,avoid_tolls=False,**{})|changes
        def trip(reverse=False):
            a=dict(lon=46.6705,lat=24.7);b=dict(lon=46.6718,lat=24.7)
            if reverse:a,b=b,a
            rid=uid();call("/v1/trips",dict(id=rid,external_ref=rid,pickup=a,dropoff=b,service_class="comfort",passenger_count=2,wheelchair_accessible=False),201)
            return "/v1/trips/"+rid
        def quote(loc,p,expect=201):
            r=dict(quote_id=uid(),tariff_id=p["id"],expected_revision=1)
            out=call(loc+"/fare/quotes",r,expect)
            if expect==201:
                assert not out["replayed"]
                assert call(loc+"/fare/quotes",r)["replayed"]
                return out["item"]
        def accept(loc,q):
            r=dict(quote_id=q["request"]["quote_id"],expected_revision=1)
            with ThreadPoolExecutor(max_workers=2) as pool:
                a,b=list(pool.map(lambda _:call(loc+"/fare/accept",r),range(2)))
            assert a["replayed"]!=b["replayed"] and a["item"]==b["item"]
        def statement_request(q,rev=6,meter=None):
            return dict(expected_revision=rev,quote_id=q["request"]["quote_id"],meter=meter)
        def statement(loc,q,rev=6,meter=None,expect=201):
            return call(loc+"/fare/v2/statement",statement_request(q,rev,meter),expect)
        legacy=None
        if args.previous_binary:
            p=start(args.previous_binary)
            try:
                assert sql("SELECT max(version) FROM _sqlx_migrations")=="17"
                old=tariff()
                assert call(pol,old,201)["item"]["tariff"]==old
                loc=trip();q=quote(loc,old);accept(loc,q)
                assert q["schema_version"]==1 and "terms" not in q["tariff"] and "snaps" not in q["evidence"]
                legacy=(loc,q,old)
            finally:stop(p)
        p=start()
        try:
            assert sql("SELECT max(version) FROM _sqlx_migrations")=="18"
            assert "pricing_fare_intelligence_rest_v2" in call("/v1/info")["capabilities"]
            provider,dog,vehicle,session=uid(),uid(),uid(),uid()
            for r in [dict(kind="provider",id=provider,external_ref=provider,label="Fixture",provider_kind="partner"),
                      dict(kind="driver",id=dog,external_ref=dog,fleet_id=provider),
                      dict(kind="vehicle",id=vehicle,external_ref=vehicle,fleet_id=provider,service_class="comfort",passenger_seats=4,wheelchair_accessible=True)]:
                call("/v1/fleet/registry",r,201);call("/v1/fleet/registry/"+r["kind"]+"/"+r["id"]+"/status",dict(expected_revision=1,enabled=True))
            call("/v1/fleet/sessions",dict(id=session,fleet_id=provider,driver_id=dog,vehicle_id=vehicle),201)
            def advance(loc,last="complete",wait=False):
                call("/v1/telemetry/fixes",dict(vehicle_id=vehicle,fixes=[dict(sample_id=uid(),recorded_at_ms=now_ms()-25,coordinate=dict(lon=46.6702,lat=24.7),accuracy_m=3)]),201)
                dispatch=call(loc+"/dispatch",dict(dispatch_id=uid(),expected_revision=1,graph_sha256=sha,radius_m=1000))
                assert dispatch["decision"]["trip"]["state"]=="assigned",dispatch
                def command(rev,action,reason=None):
                    trans=dict(action=action)
                    if reason:trans["reason"]=reason
                    return call(loc+"/commands",dict(command_id=uid(),expected_revision=rev,transition=trans))["trip"]
                command(2,"accept");command(3,"arrive")
                if wait:time.sleep(1.15)
                if last=="cancel":return command(4,"cancel","rider_cancelled")
                if last=="driver_cancel":return command(4,"cancel","driver_unavailable")
                command(4,"start")
                return command(5,last,"service_interrupted" if last=="abort" else None)
            if legacy:
                loc,q,old=legacy
                assert call(loc+"/fare/quotes/"+q["request"]["quote_id"])==q
                assert call(pol+"/"+old["id"])["tariff"]==old
                advance(loc)
                s=statement(loc,q)["item"]
                assert s["basis"]=="accepted_upfront" and s["charge"]["total_halalas"]==q["breakdown"]["total_halalas"]
                assert call(loc+"/fare")["finalized"]["breakdown"]==q["breakdown"]
            # Backward compatible v1 JSON, no new fields in prior tariff or quote.
            old=tariff();call(pol,old,201)
            lv=trip();lq=quote(lv,old)
            assert lq["schema_version"]==1 and "terms" not in lq["tariff"] and "snaps" not in lq["evidence"]
            call(lv+"/commands",dict(command_id=uid(),expected_revision=1,transition=dict(action="cancel",reason="rider_cancelled")))
            assert statement(lv,lq,2)["item"]["charge"]["total_halalas"]==0
            zone=lambda lon,radius:dict(lon_e6=lon,lat_e6=24700000,radius_m=radius)
            terms=dict(schema_version=2,currency="SAR",scope=dict(kind="airport",airport_iata="RUH",pickup=zone(46670500,35),dropoff=zone(46671800,35)),
                price_model="fixed",max_route_m=10000,max_route_seconds=600,max_snap_m=30,rider_ceiling_halalas=6000,
                fees=[dict(code="booking",amount_halalas=100,approval_ref="fixture-fee")],adjustment=None,
                waiting_grace_seconds=0,waiting_per_minute_halalas=120,cancellation_grace_seconds=1,cancellation_nominal_halalas=350,
                adapters=[dict(id="cash-fixture",kind="cash",approval_ref="fixture"),dict(id="psp-fixture",kind="psp",approval_ref="fixture")])
            fixed=tariff(base_halalas=2500,per_km_halalas=0,per_minute_halalas=0,terms=terms)
            call(pol,fixed,403,key=ro)
            call(pol,{**fixed,"terms":{**terms,"currency":"USD"}},400)
            call(pol,{**fixed,"source":"synthetic" if args.production_role else "operator_attested"},403)
            call(pol,{**fixed,"terms":{**terms,"fees":[]}},400)
            call(pol,fixed,201);assert call(pol,fixed)["replayed"]
            call(pol,{**fixed,"base_halalas":2600},409)
            reverse=trip(True);quote(reverse,fixed,409)
            loc=trip();q=quote(loc,fixed)
            assert q["schema_version"]==2 and q["breakdown"]["total_halalas"]==2600 and q["evidence"]["distance_m"]>0 and q["evidence"]["snaps"]
            assert q["tariff"]["terms"]==terms
            call(loc+"/fare/v2/statement",statement_request(q,1),409)
            # CORE-06 live aggregate context, no fabricated demand and no change to original price.
            ref=dict(policy_id="ruh-fare-demo",version=1)
            dp=dict(schema_version=2,reference=ref,graph_sha256=sha,source="operator_approved" if args.production_role else "synthetic",approval_ref="fixture-only",
                valid_from_ms=now_ms()-60000,valid_until_ms=now_ms()+600000,analysis=dict(market="ruh-fixture",service_class="comfort",
                zones=[dict(id="west",west=46.669,east=46.6707,south=24.699,north=24.701)],trips_per_vehicle=1,reserve_vehicles_per_zone=0),
                demand_scope="online_only",staging=[],restricted_areas=[],max_relocations=1,max_deadhead_seconds=300,max_deadhead_meters=1000,
                economics=dict(fuel_and_vehicle_halalas_per_km=100,driver_time_halalas_per_minute=100,assumed_incremental_trip_margin_halalas=2000,max_move_cost_halalas=1000,min_net_benefit_halalas=100))
            call("/v1/demand/v2/policies",dp,201)
            scenario=call(loc+"/fare/v2/scenario",dict(quote_id=q["request"]["quote_id"],demand_policy=ref),key=ro)
            assert scenario["price"]["difference_total_halalas"]==0 and scenario["price"]["automatic_demand_adjustment"] is False
            assert scenario["demand_context"]["advisory"]=="insufficient_forecast_evidence"
            assert call(loc+"/fare/quotes/"+q["request"]["quote_id"])==q
            accept(loc,q)
            # Finalize after retirement, original money survives. Simultaneous terminal requests replay.
            call(pol+"/"+fixed["id"]+"/retire",{})
            advance(loc,wait=True)
            call(loc+"/fare/v2/statement",statement_request(q),403,key=ro)
            def create_concurrent(_):
                # call helper requires exact status; for concurrent result read via own request.
                req=Request(BASE+loc+"/fare/v2/statement",data=json.dumps(statement_request(q)).encode(),headers={"Content-Type":"application/json","Authorization":"Bearer "+token})
                with OPEN.open(req,timeout=10) as result:return result.status,json.load(result)
            with ThreadPoolExecutor(max_workers=2) as pool:
                a,b=list(pool.map(create_concurrent,range(2)))
            assert sorted([a[0],b[0]])==[200,201] and a[1]["item"]==b[1]["item"]
            s=a[1]["item"];assert s["basis"]=="accepted_upfront" and s["waiting"]["observed_seconds"]>=1 and s["waiting"]["indicative_halalas"]>=2
            assert s["charge"]["total_halalas"]==2600 and not s["fiscal_receipt_issued"]
            f=call(loc+"/fare")["finalized"];assert f["breakdown"]==q["breakdown"]
            assert call(loc+"/fare/finalize",dict(expected_revision=6))["item"]==f
            call(loc+"/fare/v2/reconciliation",key=other_token,expect=404)
            def receipt(amount,adapter="psp-fixture",kind="psp",action=None):
                return dict(event_id=uid(),adapter_id=adapter,adapter_kind=kind,external_ref="fixture-"+uid(),currency="SAR",source=source,
                    amount_halalas=amount,observed_at_ms=now_ms(),action=action or dict(kind="received"))
            rp=loc+"/fare/v2/settlements";view=loc+"/fare/v2/reconciliation"
            r=receipt(1300);call(rp,r,403,key=ro);call(rp,{**r,"currency":"USD"},400);call(rp,{**r,"amount_halalas":0},400)
            call(rp,{**r,"adapter_id":"unknown"},403)
            assert call(rp,r,201)["item"]["sequence"]==1;assert call(rp,r)["replayed"]
            call(rp,{**r,"amount_halalas":1301},409);call(rp,{**r,"event_id":uid()},409)
            assert call(view,key=ro)["status"]=="partial"
            second=receipt(1400);call(rp,second,201)
            assert call(view)["status"]=="overpaid"
            refund=receipt(100,action=dict(kind="refunded",original_event_id=second["event_id"]));call(rp,refund,201)
            report=call(view);assert report["status"]=="matched" and report["net_received_halalas"]==2600 and report["refunded_halalas"]==100
            call(rp,receipt(1400,action=dict(kind="refunded",original_event_id=second["event_id"])),409)
            # Cancellation based only on the actual journal and agreed grace period.
            cancel_tariff={**fixed,"id":uid(),"code":"cancel-"+uid()}
            call(pol,cancel_tariff,201)
            can=trip();cq=quote(can,cancel_tariff);accept(can,cq);advance(can,last="cancel",wait=True)
            cs=statement(can,cq,5)["item"];assert cs["basis"]=="cancellation_fee" and cs["charge"]["total_halalas"]==350
            call(can+"/fare/v2/settlements",r,409) # same tenant event reused across trips
            call(can+"/fare/v2/settlements",{**r,"event_id":uid(),"observed_at_ms":now_ms()},409) # duplicate external PSP reference
            drv=trip();dq=quote(drv,cancel_tariff);accept(drv,dq);advance(drv,last="driver_cancel",wait=True)
            assert statement(drv,dq,5)["item"]["charge"]["total_halalas"]==0
            ab=trip();aq=quote(ab,cancel_tariff);accept(ab,aq);advance(ab,last="abort")
            assert statement(ab,aq)["item"]["basis"]=="aborted_review"
            assert call(ab+"/fare/v2/reconciliation")["status"]=="review_required"
            # Meter reading is an attested gross reading, not a charge or payment.
            meter_terms={**terms,"scope":dict(kind="local",area=zone(46671000,2000)),"price_model":"distance_time",
                "fees":[],"waiting_per_minute_halalas":60,"cancellation_nominal_halalas":0,
                "adapters":terms["adapters"]+[dict(id="meter-fixture",kind="meter",approval_ref="fixture")]}
            mt=tariff(kind="meter_estimate",booking_halalas=0,platform_share_bps=0,terms=meter_terms)
            call(pol,mt,201)
            def meter_trip(amount,external_ref=None):
                ml=trip();mq=quote(ml,mt)
                assert not mq["binding_upfront"] and mq["breakdown"]["time_halalas"]==0
                call(ml+"/fare/accept",dict(quote_id=mq["request"]["quote_id"],expected_revision=1),422)
                end=advance(ml)
                m=dict(adapter_id="meter-fixture",external_ref=external_ref or "meter-"+uid(),currency="SAR",source=source,total_halalas=amount,
                    observed_at_ms=max(now_ms(),end["updated_at_ms"]),distance_m=800,waiting_seconds=2)
                return ml,mq,m
            ml,mq,m=meter_trip(3100)
            call(ml+"/fare/v2/statement",statement_request(mq,meter={**m,"adapter_id":"unapproved"}),403)
            ms=statement(ml,mq,meter=m)["item"];assert ms["basis"]=="external_meter" and ms["charge"] is None
            assert call(ml+"/fare/v2/reconciliation")["status"]=="unpaid"
            call(ml+"/fare/v2/settlements",receipt(3100,adapter="meter-fixture",kind="meter"),400)
            call(ml+"/fare/v2/settlements",receipt(3100,adapter="cash-fixture",kind="cash"),201)
            assert call(ml+"/fare/v2/reconciliation")["status"]=="matched"
            ml2,mq2,m2=meter_trip(6001,m["external_ref"])
            statement(ml2,mq2,meter=m2,expect=409)
            m2["external_ref"]="meter-"+uid()
            assert statement(ml2,mq2,meter=m2)["item"]["basis"]=="meter_ceiling_review"
            assert call(ml2+"/fare/v2/reconciliation")["status"]=="review_required"
            assert sql(f"SELECT count(*) FROM spector_enterprise_events WHERE tenant_id='{t}' AND entity_id='{loc.rsplit('/',1)[-1]}' AND kind='fare.statement_v2'")=="1"
            assert sql(f"SELECT count(*) FROM spector_enterprise_events WHERE tenant_id='{t}' AND entity_id='{loc.rsplit('/',1)[-1]}' AND kind='fare.settlement_observed_v2'")=="3"
            assert sql(f"SELECT count(*) FROM spector_enterprise_events WHERE tenant_id='{t}' AND kind IN ('fare.statement_v2','fare.settlement_observed_v2') AND (payload ? 'external_ref' OR payload ? 'adapter_id' OR payload ? 'request')")=="0"
            if args.production_role:
                for table in ("spector_fare_quotes","spector_fare_statements","spector_fare_settlements"):
                    assert sql(f"SELECT has_table_privilege('spector_runtime','{table}','UPDATE') OR has_table_privilege('spector_runtime','{table}','DELETE')")=="f"
            print("CORE-07 HTTP/PG/graph: v1 compatibility, directed fixed fare, neutral demand advice, concurrent acceptance/statements, retirement, waiting/cancellation, external meter review, cash/PSP/refund idempotency and tenant scope PASS")
        finally:stop(p)
        if args.previous_binary:print("CORE-06 schema 17 -> CORE-07 schema 18; original accepted quote and v1 JSON retained PASS")
        if args.production_role:print("Restricted production-mode role, synthetic fixture, immutable financial records PASS")
if __name__=="__main__":main()
