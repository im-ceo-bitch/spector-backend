#!/usr/bin/env python3
"""Disposable real-server restart: a street claim cannot disappear on reboot."""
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

ROOT = Path(__file__).resolve().parents[2]
BASE = "http://127.0.0.1:18112"
OPENER = build_opener(ProxyHandler({}))


def uid():
    return str(uuid.uuid4())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--previous-binary", type=Path, help="Trusted Block 20 native binary for actual 12 -> 13 migration test")
    args = parser.parse_args()
    dsn = os.environ["TEST_DATABASE_URL"]
    u = urlsplit(dsn)
    if (u.scheme not in ("postgres", "postgresql") or u.hostname not in ("127.0.0.1", "::1")
            or not re.fullmatch(r"spector_(test|ci|core02_test|core02_upgrade)(_[A-Za-z0-9]+)?", u.path.lstrip("/"))
            or u.query or u.fragment or not u.username):
        raise SystemExit("Use dedicated disposable loopback TEST_DATABASE_URL")
    token = secrets.token_urlsafe(32)
    env = {k: v for k, v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn, SPECTOR_RUNTIME_MODE="sandbox",
               SPECTOR_AUTO_MIGRATE="true", SPECTOR_ALLOW_INSECURE_BIND="false",
               SPECTOR_HTTP_ADDR="127.0.0.1:18112", SPECTOR_GRPC_ADDR="127.0.0.1:15112",
               SPECTOR_API_KEYS_JSON=json.dumps([dict(tenant_id=uid(), token=token, scope="read_write")]))

    def call(path, body=None, expect=200):
        data = json.dumps(body).encode() if body is not None else None
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        try:
            with OPENER.open(Request(BASE + path, data=data, headers=headers), timeout=3) as r:
                assert r.status == expect, (r.status, expect, path)
                return json.load(r)
        except HTTPError as e:
            with e:
                assert e.code == expect, (e.code, expect, path, e.read())
                return json.load(e)

    def run_phase(phase, binary=ROOT / "target/debug/spector-backend"):
        with tempfile.TemporaryFile() as log:
            proc = subprocess.Popen([str(binary.resolve(strict=True))],
                                    stdout=log, stderr=log, cwd=ROOT, env=env)
            try:
                deadline = time.monotonic() + 30
                while time.monotonic() < deadline:
                    if proc.poll() is not None:
                        raise RuntimeError("server exited before readiness")
                    try:
                        if call("/health/ready").get("ready"):
                            break
                    except (URLError, TimeoutError, OSError, AssertionError):
                        pass
                    time.sleep(0.2)
                else:
                    raise RuntimeError("server did not become ready")
                phase()
            finally:
                if proc.poll() is None:
                    proc.terminate()
                try:
                    proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                    raise
            assert proc.returncode == 0

    p, d, v, s, claim = (uid() for _ in range(5))
    path = "/v1/fleet/sessions/" + s
    q = "/v1/fleet/candidates?lon=46.67&lat=24.7&radius_m=1000"
    saved = {}

    def event(rev, kind, **fields):
        return dict(schema_version=1,event_id=uid(),expected_revision=rev,source="synthetic",
                    source_id="restart-fixture", observed_at_ms=int(time.time()*1000)-100,
                    action=dict(kind=kind,**fields))

    def seed():
        for item in [dict(kind="provider",id=p,external_ref=p,label="Riyadh fixture",provider_kind="partner"),
                     dict(kind="driver",id=d,external_ref=d,fleet_id=p),
                     dict(kind="vehicle",id=v,external_ref=v,fleet_id=p,service_class="comfort",passenger_seats=4)]:
            call("/v1/fleet/registry",item,201)
            call("/v1/fleet/registry/"+item["kind"]+"/"+item["id"]+"/status",dict(expected_revision=1,enabled=True))
        call("/v1/fleet/sessions",dict(id=s,fleet_id=p,driver_id=d,vehicle_id=v),201)
        call("/v1/telemetry/fixes",dict(vehicle_id=v,fixes=[dict(sample_id=uid(),recorded_at_ms=int(time.time()*1000)-100,coordinate=dict(lon=46.67,lat=24.7),accuracy_m=3)]),201)
    def before():
        seed()
        call(path+"/channel-events",event(0,"available"),201)
        time.sleep(0.01)
        saved["event"]=event(1,"claim",claim_id=claim,channel="street_hail")
        saved["receipt"]=call(path+"/channel-events",saved["event"],201)["item"]
        assert call(path+"/availability")["reason"]=="external_claim"
        assert not call(q)["candidates"]

    def after():
        assert call(path+"/availability")["external"]==saved["receipt"]
        assert not call(q)["candidates"]
        r=call(path+"/channel-events",saved["event"])
        assert not r["created"] and r["item"]==saved["receipt"]
        call(path+"/channel-events",event(2,"release",claim_id=claim),201)
        assert call(path+"/availability")["reason"]=="external_unknown"
        time.sleep(0.01)
        call(path+"/channel-events",event(3,"available"),201)
        assert call(path+"/availability")["eligible_for_digital"]
        assert call(q)["candidates"][0]["vehicle_id"]==v

    if args.previous_binary is None:
        run_phase(before)
        run_phase(after)
        print("CORE-02 real process stop/restart: persisted claim, replay, release and restored eligibility PASS")
        return

    def versions():
        output = subprocess.check_output(["psql",dsn,"-X","-At","-v","ON_ERROR_STOP=1","-c",
            "SELECT string_agg(version::text,',' ORDER BY version) FROM _sqlx_migrations WHERE success"],text=True)
        return output.strip()

    trip = uid()
    trip_path = "/v1/trips/" + trip
    def old_phase():
        assert versions() == ",".join(map(str, range(1, 13)))
        seed()
        call("/v1/trips",dict(id=trip,external_ref=trip,pickup=dict(lon=46.67,lat=24.7),
            dropoff=dict(lon=46.68,lat=24.71),service_class="comfort",passenger_count=2,wheelchair_accessible=False),201)
        assigned=call(trip_path+"/commands",dict(command_id=uid(),expected_revision=1,
            transition=dict(action="assign",session_id=s,expected_session_revision=1,max_pickup_distance_m=1000)))
        assert assigned["trip"]["state"]=="assigned"

    def upgraded_phase():
        assert versions() == ",".join(map(str, range(1, 14)))
        assert call(path+"/availability")["reason"]=="digital_trip"
        call(path+"/channel-events",event(0,"available"),201)
        time.sleep(0.01)
        call(path+"/channel-events",event(1,"claim",claim_id=claim,channel="street_hail"),409)
        assert call(path+"/availability")["digital_trip_id"]==trip
        assert not call(q)["candidates"]

    run_phase(old_phase,args.previous_binary)
    run_phase(upgraded_phase)
    print("CORE-02 real native upgrade: original 12 migrations + active legacy trip survived migration 13; external claim rejected PASS")


if __name__ == "__main__":
    main()
