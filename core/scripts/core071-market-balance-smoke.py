#!/usr/bin/env python3
"""CORE-07.1: real native HTTP + PostgreSQL + directed synthetic graph.
No real passenger or fleet data. Use only a disposable loopback database.
"""
import json
import os
import re
import secrets
import subprocess
import tempfile
import time
import uuid
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import build_opener, ProxyHandler, Request

ROOT = Path(__file__).resolve().parents[2]
BASE = "http://127.0.0.1:18171"
OPEN = build_opener(ProxyHandler({}))
ENDPOINT = "/v1/demand/v3/market-balance"


def uid():
    return str(uuid.uuid4())


def main():
    dsn = os.environ["TEST_DATABASE_URL"]
    u = urlsplit(dsn)
    if (u.scheme not in ("postgres", "postgresql") or
            u.hostname not in ("127.0.0.1", "::1") or
            not re.fullmatch(r"spector_core071_test(?:_[A-Za-z0-9]+)*", u.path.lstrip("/")) or
            u.query or u.fragment):
        raise SystemExit("Use a dedicated disposable loopback CORE-07.1 TEST_DATABASE_URL")
    t, other = uid(), uid()
    token, ro, other_token = (secrets.token_urlsafe(32) for _ in range(3))
    keys = [dict(tenant_id=t, token=token, scope="read_write"),
            dict(tenant_id=t, token=ro, scope="read_only"),
            dict(tenant_id=other, token=other_token, scope="read_write")]
    env = {k:v for k,v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn, SPECTOR_RUNTIME_MODE="sandbox", SPECTOR_AUTO_MIGRATE="true",
               SPECTOR_ALLOW_INSECURE_BIND="false", SPECTOR_HTTP_ADDR="127.0.0.1:18171",
               SPECTOR_GRPC_ADDR="127.0.0.1:15171", SPECTOR_API_KEYS_JSON=json.dumps(keys))

    def call(path, body=None, expect=200, key=token):
        h = {"Content-Type":"application/json"}
        if key:
            h["Authorization"] = "Bearer " + key
        try:
            with OPEN.open(Request(BASE + path, data=json.dumps(body).encode() if body is not None else None,
                                   headers=h), timeout=12) as r:
                assert r.status == expect, (path,r.status,expect)
                if path == ENDPOINT:
                    assert r.headers["Cache-Control"] == "private, no-store"
                return json.load(r)
        except HTTPError as e:
            with e:
                assert e.code == expect, (path,e.code,expect,e.read())
                return json.load(e)

    def sql(q):
        return subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",q],text=True).strip()

    with tempfile.TemporaryDirectory() as temp:
        wd = Path(temp)
        graph = wd / "graph.json"
        subprocess.run([str(ROOT/"target/debug/spector-map-data"),"--root",str(wd/"maps"),
                        "sync","maps/examples/road-graph/manifest.json","--activate"],cwd=ROOT,
                       stdout=subprocess.DEVNULL,check=True)
        subprocess.run([str(ROOT/"target/debug/spector-road-graph"),"build","--map-root",str(wd/"maps"),
                        "--region","saudi-synthetic","--release","v1","--dataset","osm","--output",str(graph)],
                       cwd=ROOT,stdout=subprocess.DEVNULL,check=True)
        sha = json.loads(graph.read_text())["sha256"]
        env["SPECTOR_TRAFFIC_GRAPH_PATH"] = str(graph)
        with tempfile.TemporaryFile() as log:
            proc = subprocess.Popen([str(ROOT/"target/debug/spector-backend")],cwd=ROOT,
                                    env=env,stdout=log,stderr=log)
            try:
                for _ in range(150):
                    if proc.poll() is not None:
                        raise AssertionError("server exited")
                    try:
                        if call("/health/ready"):
                            break
                    except (URLError,AssertionError):
                        pass
                    time.sleep(.1)
                else:
                    raise AssertionError("readiness timeout")
                assert "market_balance_rest_v1" in call("/v1/info")["capabilities"]
                now = int(time.time()*1000)
                ref = dict(policy_id="ruh-market-fixture",version=1)
                zones = [dict(id="west",west=46.669,east=46.6707,south=24.699,north=24.701),
                         dict(id="east",west=46.6707,east=46.6725,south=24.699,north=24.701)]
                point = lambda lon: dict(lon=lon,lat=24.7)
                policy = dict(schema_version=2,reference=ref,graph_sha256=sha,source="synthetic",
                              approval_ref="fixture-only",valid_from_ms=now-60_000,valid_until_ms=now+7200000,
                              analysis=dict(market="ruh-fixture",service_class="comfort",zones=zones,
                                            trips_per_vehicle=1,reserve_vehicles_per_zone=0),
                              demand_scope="online_only",
                              staging=[dict(zone_id="east",coordinate=point(46.6718),approval_ref="fixture-staging")],
                              restricted_areas=[],max_relocations=4,max_deadhead_seconds=300,max_deadhead_meters=1000,
                              economics=dict(fuel_and_vehicle_halalas_per_km=100,driver_time_halalas_per_minute=100,
                                             assumed_incremental_trip_margin_halalas=2000,max_move_cost_halalas=1000,
                                             min_net_benefit_halalas=100))
                call("/v1/demand/v2/policies",policy,201)
                call(ENDPOINT,ref,401,key=None)
                call(ENDPOINT,ref,409,key=other_token)
                call(ENDPOINT,dict(ref,unknown=True),400)
                cold=call(ENDPOINT,ref,key=ro)
                assert cold["market_horizons"][0]["exclusive_confirmed_matches"] == 0,cold
                assert cold["status"] == "ready" and cold["zones"][0]["observed_online_arrivals_last_5m"] == 0

                def register(r):
                    call("/v1/fleet/registry",r,201)
                    call("/v1/fleet/registry/"+r["kind"]+"/"+r["id"]+"/status",
                         dict(expected_revision=1,enabled=True))
                provider=uid()
                register(dict(kind="provider",id=provider,external_ref=provider,label="Synthetic",provider_kind="partner"))
                def car(lon):
                    d,v,s=uid(),uid(),uid()
                    register(dict(kind="driver",id=d,external_ref=d,fleet_id=provider))
                    register(dict(kind="vehicle",id=v,external_ref=v,fleet_id=provider,
                                  service_class="comfort",passenger_seats=4,wheelchair_accessible=False))
                    call("/v1/fleet/sessions",dict(id=s,fleet_id=provider,driver_id=d,vehicle_id=v),201)
                    fix(v,lon)
                    return d,v,s
                def fix(v,lon):
                    call("/v1/telemetry/fixes",dict(vehicle_id=v,fixes=[dict(sample_id=uid(),
                        recorded_at_ms=int(time.time()*1000)-25,coordinate=point(lon),accuracy_m=3)]),201)
                normal=car(46.6701)
                street=car(46.6702)
                def channel(rev, action):
                    call("/v1/fleet/sessions/"+street[2]+"/channel-events",dict(schema_version=1,event_id=uid(),
                         expected_revision=rev,source="synthetic",source_id="fixture",
                         observed_at_ms=int(time.time()*1000)-1,action=action),201)
                channel(0,dict(kind="available"))
                channel(1,dict(kind="claim",claim_id=uid(),channel="street_hail"))

                def trip(lon, key=token, service_class="comfort", seats=1, wheelchair=False):
                    rid=uid()
                    call("/v1/trips",dict(id=rid,external_ref=rid,pickup=point(lon),dropoff=point(46.672),
                                         service_class=service_class,passenger_count=seats,
                                         wheelchair_accessible=wheelchair),201,key=key)
                    return rid
                west=trip(46.6703)
                east=trip(46.6718)
                trip(46.6718,seats=6,wheelchair=True)
                trip(46.6703,key=other_token)
                trip(46.6703,service_class="economy")
                fix(normal[1],46.6701)
                result=call(ENDPOINT,ref,key=ro)
                assert result["status"]=="ready",result
                assert not result["automatic_price_adjustment"] and result["advisory_only"]
                assert result["route_evaluation"]["graph_sha256"]==sha
                assert result["route_evaluation"]["traffic_status"]=="missing"
                a,b=result["zones"]
                assert a["open_online_requests"]==1 and b["open_online_requests"]==2,result
                assert a["observed_online_arrivals_last_5m"]==1 and b["observed_online_arrivals_last_5m"]==2
                assert a["observed_eligible_idle_in_zone"]==1 and b["observed_eligible_idle_in_zone"]==0
                assert a["horizons"][0]["confirmed_reachable_to_open_pickups"]==1
                assert b["horizons"][0]["confirmed_reachable_to_open_pickups"]==1
                assert b["horizons"][0]["confirmed_reachable_to_probe"]==1
                m=result["market_horizons"][0]
                assert m["unique_confirmed_reachable_to_open_pickups"]==1 and m["exclusive_confirmed_matches"]==1
                assert m["modeled_unmatched_exact"]==2,result
                assert result["diagnostics"]["attempted_cells"]==3,result
                assert result["valid_until_ms"]>result["as_of_ms"]
                public=json.dumps(result)
                for raw in (*normal,*street,west,east):
                    assert raw not in public
                assert sql(f"SELECT count(*) FROM spector_trips WHERE tenant_id='{t}' AND state='assigned'")=="0"
                # Existing lifecycle claim removes the car; no balance operation assigned it.
                call("/v1/trips/"+west+"/commands",dict(command_id=uid(),expected_revision=1,
                     transition=dict(action="assign",session_id=normal[2],expected_session_revision=1,
                                     max_pickup_distance_m=1000)))
                claimed=call(ENDPOINT,ref)
                assert claimed["market_horizons"][0]["exclusive_confirmed_matches"]==0
                assert claimed["zones"][0]["open_online_requests"]==0
                assert claimed["zones"][1]["open_online_requests"]==2
                # Graph revision guard and protected-zone separation.
                wrong=dict(policy_id="wrong-graph",version=1)
                call("/v1/demand/v2/policies",dict(policy,reference=wrong,graph_sha256="a"*64),201)
                assert call(ENDPOINT,wrong)["status"]=="graph_changed"
                airport=dict(id=uid(),code="ruh-"+uid(),version=1,graph_sha256=sha,source="synthetic",
                    approval_ref="fixture-only",valid_from_ms=now-60000,valid_until_ms=now+600000,
                    service=dict(kind="airport_queue",airport_iata="RUH",terminal="Fixture",
                        pickup=dict(center=point(46.6718),radius_m=30),
                        staging=dict(center=point(46.6718),radius_m=30),fleet_ids=[provider],
                        service_class="comfort",capacity=10,ticket_ttl_seconds=300,max_pickup_radius_m=1000,
                        max_pickup_seconds=300,avoid_tolls=True))
                call("/v1/mobility/policies",airport,201)
                protected=call(ENDPOINT,ref)
                assert protected["zones"][1]["protected"] and protected["zones"][1]["horizons"] is None,protected
                assert protected["zones"][1]["open_online_requests"]==2
                assert protected["market_horizons"][0]["open_requests_without_confirmed_match"]==0
                print("CORE-07.1 HTTP smoke PASS: graph, cross-zone contention, class/tenant/seat eligibility, street claim, lifecycle exclusion, traffic provenance, airport protection, no mutation")
            except Exception:
                log.seek(0)
                print(log.read().decode(errors="replace")[-6000:])
                raise
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


if __name__ == "__main__":
    main()
