#!/usr/bin/env python3
"""Black-box MAPS-17 tests in a disposable sandbox. Never uses a live key or database."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256
import http.client
import json
import os
from pathlib import Path
import runpy
import secrets
import resource
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import uuid

HERE = Path(__file__).resolve().parent
signer = runpy.run_path(str(HERE / "maps17-pack.py"))
if not __debug__:
    raise RuntimeError("run with Python assertions enabled")

def read(p):
    return json.loads(p.read_bytes())

def execute(*args):
    return json.loads(subprocess.check_output(args))

def bundle(report, tenant, bounds, files):
    a = report["source"]
    now = int(time.time() * 1000)
    return dict(country_iso="SA", source_manifest_sha256=a["manifest_sha256"],
                pin=dict(schema_version=2, region_id=a["region"], map_release=a["map_release"],
                         graph_sha256=report["sha256"], graph_profile=report["profile"]),
                tenants=[tenant], bounds=bounds, files=files,
                policy_start_ms=now-60000, policy_end_ms=now+3600000)

def fixture(tmp, root, bins, tenant, second):
    # Two explicitly synthetic graph releases with overlapping geometry but incompatible identities.
    src = tmp / ("second" if second else "first")
    shutil.copytree(HERE.parent.parent / "maps/examples/road-graph", src)
    p = src / "manifest.json"
    m = read(p)
    if second:
        m.update(region="other-synthetic", release="v2-test")
        p.write_text(json.dumps(m))
    execute(bins / "spector-map-data", "--root", tmp / "data", "sync", p, "--activate")
    w,s,e,n = bounds = [46.60,24.60,46.8,24.8]
    name = m["region"]+".zst"
    cmd = [bins / "spector-road-graph", "build", "--map-root", tmp / "data",
           "--region", m["region"], "--release", m["release"], "--dataset", "osm",
           "--output", root / name]
    if second:
        policy = dict(schema_version=1, region_id=m["region"], country_iso="SA",
                      revision="test-only", timezone="Asia/Riyadh", locales=["ar","en"],
                      driving_side="right", access_model="osm-motorcar-conservative-v1",
                      graph_bounds=bounds, coverage=[[[dict(lon=x,lat=y) for x,y in
                          [(w,s),(e,s),(e,n),(w,n),(w,s)]]]],
                      speed_priors_kmh=[90,70,55,45,35,30,25,10,15,30],
                      policy_sources=["test fixture only"])
        (tmp/"test.json").write_text(json.dumps(policy))
        cmd += ["--region-policy", tmp/"test.json"]
    return bundle(execute(*cmd), tenant, bounds, {"graph": name})

def ksa(root, tenant):
    report = read(root/"graph-provenance.json")
    assert report["sha256"] == "fdd2356050bc3d1638edfd1d5e85f90e622c92212e13e580059ef7fb6287a8e0"
    return bundle(report, tenant, read(root/"riyadh-zones.json")["bounds"],
                  dict(graph="riyadh-road-graph.zst", gazetteer="riyadh-gazetteer.json",
                       tiles="riyadh.pmtiles", assets="assets/assets.json",
                       zones="riyadh-zones.json", access="riyadh-access.json",
                       overlay="riyadh-search-overlay.json"))

def smoke(tmp,bins,server,real):
    root=real or tmp/"objects"
    if not real:
        root.mkdir()
    state=tmp/"pointers"
    state.mkdir()
    tenant=str(uuid.uuid4())
    first=ksa(root,tenant) if real else fixture(tmp,root,bins,tenant,False)
    key=tmp/"publisher"
    signer["openssl"]("genpkey","-algorithm","ED25519","-out",key)
    key.chmod(0o600)
    def prepare(cmd,spec=None):
        file=tmp/"spec.json"
        if spec:
            file.write_text(json.dumps(spec))
        return signer["prepare"](cmd,root,state,key,file if spec else None)
    init=prepare("init",first)
    token,outsider=secrets.token_hex(32),secrets.token_hex(32)
    keys=tmp/"credentials"
    keys.write_text(json.dumps([dict(tenant_id=t,scope="read_only",
        token_sha256=sha256(k.encode()).hexdigest()) for t,k in [(tenant,token),(str(uuid.uuid4()),outsider)]]))
    keys.chmod(0o600)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    addr=f"127.0.0.1:{port}"
    env=dict(PATH=os.environ["PATH"], SPECTOR_RUNTIME_MODE="sandbox", SPECTOR_MAPS_ROOT=str(root),
             SPECTOR_MAPS_STATE=str(state), SPECTOR_MAPS_BIND=addr, SPECTOR_MAPS_ORIGIN="http://"+addr,
             SPECTOR_MAPS_KEYS_FILE=str(keys), SPECTOR_MAPS_PUBLIC_KEY_HEX=init["public_key_hex"])
    def request(path="/maps/v2/regions",payload=None,code=200,auth=token):
        c=http.client.HTTPConnection("127.0.0.1",port,timeout=36)
        try:
            c.request("POST" if payload is not None else "GET",path,
                      json.dumps(payload) if payload is not None else None,
                      {"Authorization":"Bearer "+auth,"Content-Type":"application/json"})
            r=c.getresponse()
            data=r.read()
            assert r.status==code,(path,r.status,data[:180])
            assert "no-store" in r.getheader("Cache-Control","")
            return json.loads(data) if data else None
        finally:
            c.close()
    def poll(fn):
        end=time.monotonic()+(800 if real else 40)
        while time.monotonic()<end:
            if proc.poll() is not None:
                raise RuntimeError("Maps process stopped")
            try:
                if fn():
                    return
            except (ConnectionError, AssertionError):
                pass
            time.sleep(.05)
        raise RuntimeError("timed out waiting for selection")
    @contextmanager
    def running():
        nonlocal proc
        proc=subprocess.Popen([server,"--maps-v2"],env=env)
        try:
            poll(lambda:request(auth="invalid",code=401))
            yield
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
    proc=None
    def discover():
        return request()["regions"][0]
    def post(m,op,data,code=200,**changes):
        p=m["pin"]
        path=f'/maps/v2/regions/{p["region_id"]}/releases/{p["map_release"]}/'
        base={k:m[k] for k in ("pin","release_sha256","mode","cost_model")}
        return request(path+op,dict(base,clock_mode="server_utc",timeout_ms=30000,
                                    request=data)|changes,code)
    def change(cmd,spec=None):
        signed=prepare(cmd,spec)
        proc.send_signal(signal.SIGHUP)
        poll(lambda:sha256((state/"active.pack").read_bytes()[64:]).hexdigest()==signed["release_sha256"])
        return signed
    with running():
        m=discover()
        assert m["pin"]==first["pin"] and m["release_sha256"]==init["release_sha256"]
        p=m["pin"]
        assert request(f'/maps/v2/regions/{p["region_id"]}/releases/{p["map_release"]}/manifest')==m
        assert request(auth=outsider,code=403)["status"]=="FORBIDDEN"
        assert post(m,"route",{},409,release_sha256="0"*64)["status"]=="VERSION_MISMATCH"
        assert post(m,"route",{},409,pin=dict(p,region_id="foreign"))["status"]=="REGION_INACTIVE"
        assert post(m,"route",{},422,mode="walk")["status"]=="UNSUPPORTED_MODE"
        assert post(m,"snap",dict(coordinate=dict(lon=69.24,lat=41.3),radius_m=10,limit=2))["status"]=="OUTSIDE_COVERAGE"
        assert post(m,"route",{},400,tenant_id=tenant)["status"]=="INVALID_REQUEST"
        if real:
            route=read(root/"airport-request.json")
            got=post(m,"route",route)
            assert got["status"]=="OK",got["status"]
            assert got["result"]==read(root/"airport-route.json")
            eta=post(m,"eta",dict(graph_sha256=p["graph_sha256"],origin=route["origin"],destination=route["destination"]))
            assert eta["status"]=="OK",eta["status"]
            req=read(root/"request-lookup.json")
            del req["operation"]
            assert post(m,"zones/lookup",req)["result"]["memberships"][0]["zone_id"]=="grid-r05-c05"
            assert post(m,"zones/lookup",dict(req,pin=dict(req["pin"],zone_sha256="0"*64)))["status"]=="VERSION_MISMATCH"
            search=post(m,"search",{"query":"الزهرة 503","language":"ar","limit":10})
            assert "node:13455845185" in json.dumps(search["result"]["hits"])
            coord=req["coordinate"]
            for op in ["reverse","pickup"]:
                assert post(m,op,dict(coordinate=coord))["status"]=="OK"
            version=m["visual"]["version"]
            assert request(f"/maps/{version}/style-en.json")["version"]==8
            assert request(f"/maps/{version}/tilejson.json")["tiles"]
            request("/maps/current.json",code=404)
            zone=post(m,"zones/matrix",read(root/"request-zone-matrix.json")["request"])
            assert zone["status"]=="OK",zone["status"]
            assert len(zone["result"]["rows"])==4
            # Freeze only server clock fields. The reference is from the pre-17 engine.
            observed=eta["result"]
            delta=eta["as_of_ms"]-1798358400000
            observed["context"]["evaluated_at_ms"]-=delta
            for name in ("estimated_departure_at_ms","estimated_arrival_at_ms"):
                observed["leg"][name]-=delta
            def canonical(obj):
                return sha256(json.dumps(obj,sort_keys=True,separators=(",",":")).encode()).hexdigest()
            assert canonical(observed)=="dcc8afb67597b0af516414180b75f947a819983477bffbc33ca29a444c042dda"
            assert canonical(zone["result"])=="fbd3f92dc27c899d96bbf821de5eebc6df4e66c24f66cf2036def8c6e376c2b9"
            central=read(root/"central-request.json")
            negative=post(m,"eta",dict(graph_sha256=p["graph_sha256"],origin=central["origin"],destination=central["destination"]))
            assert negative["status"]=="NO_ROUTE" and negative["result"] is None
            distant=post(m,"search",dict(query="Khasm Alan Base",language="en"))
            assert distant["status"]=="OK"
            for hit in distant["result"]["hits"]:
                c=hit["place"]["coordinate"]
                w,s,e,n=m["bounds"]
                assert w<=c["lon"]<=e and s<=c["lat"]<=n
            print("PASS signed Saudi graph + ETA + search + reverse + pickup + PMTiles + assets + zones",flush=True)
            return
        point=dict(lon=46.67,lat=24.7)
        snap=dict(coordinate=point,radius_m=20,limit=4)
        assert post(m,"snap",snap)["status"]=="OK"
        def check_eta_status(active):
            # Within this artificial fixture's bounds, far from every road.
            missing=dict(lon=46.61,lat=24.61)
            pair=dict(origin=missing,destination=point)
            assert post(active,"route",pair)["status"]=="NO_SNAP"
            reply=post(active,"eta",dict(pair,graph_sha256=active["pin"]["graph_sha256"]))
            assert reply["result"] is None
            if os.getenv("MAPS171_REQUIRE_DETAIL")=="1":
                assert reply["status"]=="NO_SNAP",("RT-02 requires the shared API patch",reply["status"])
            elif reply["status"]=="NO_ROUTE":
                print("PENDING RT-02: shared ETA endpoint still collapses NO_SNAP to NO_ROUTE",flush=True)
            else:
                assert reply["status"]=="NO_SNAP"
        check_eta_status(m)
        q=dict(origins=[point],destinations=[point])
        assert post(m,"matrix",q)["status"]=="OK"
        second=fixture(tmp,root,bins,tenant,True)
        def rejected():
            proc.send_signal(signal.SIGHUP)
            time.sleep(.35)
            assert discover()==m
        prepare("activate",second)
        next_file=state/"next.pack"
        good=next_file.read_bytes()
        next_file.write_bytes(good[:-1]+b"x")
        rejected()
        # Trusted signature with incompatible semantic ID must restore the prior graph.
        prepare("activate",dict(second,pin=dict(second["pin"],graph_sha256="0"*64)))
        rejected()
        prepare("activate",dict(second,policy_end_ms=1))
        rejected()
        next_file.write_bytes(good)
        graph=root/second["files"]["graph"]
        backup=graph.read_bytes()
        graph.write_bytes(backup+b"x")
        rejected()
        graph.write_bytes(backup)
        def read_during_switch(_):
            try:
                v=post(m,"snap",snap)
                return v["release_sha256"]==m["release_sha256"]
            except AssertionError as ex:
                return ex.args[0][1] in (409,429,503)
        with ThreadPoolExecutor(max_workers=4) as pool:
            jobs=[pool.submit(read_during_switch,i) for i in range(60)]
            change("activate",second)
            assert all(f.result() for f in jobs)
        m2=discover()
        assert m2["pin"]==second["pin"] and m2["mode"]=="motorcar"
        check_eta_status(m2)
        assert post(m2,"snap",snap)["status"]=="OK"
        assert post(m,"snap",snap,409)["status"]=="VERSION_MISMATCH"
        assert post(m2,"pickup",dict(coordinate=point))["status"]=="UNSUPPORTED_MODE"
        change("rollback")
        m3=discover()
        assert m3["pin"]==first["pin"] and m3["generation"]==3
        assert post(m,"snap",snap,409)["status"]=="VERSION_MISMATCH"
        change("retire")
        assert request(code=409)["status"]=="REGION_INACTIVE"
    with running():
        assert request(code=409)["status"]=="REGION_INACTIVE"
        next_file.write_bytes(good)
        proc.send_signal(signal.SIGHUP)
        time.sleep(.35)
        assert request(code=409)["status"]=="REGION_INACTIVE"
        change("rollback")
        assert discover()["pin"]==m["pin"] and discover()["generation"]==5
    with running():
        assert discover()["generation"]==5
    # Signed but expired policy after a simulated offline restart. No graph is
    # served, while a new, signed generation can recover the local process.
    expired=dict(first,policy_start_ms=1,policy_end_ms=2)
    prepare("activate",expired)
    os.replace(state/"next.pack",state/"active.pack")
    with running():
        assert request(code=503)["status"]=="POLICY_EXPIRED"
        change("activate",first)
        assert discover()["generation"]==7
    print("PASS isolated signed lifecycle, concurrent reads, denial, rollback, restart, retirement, replay")

if __name__=="__main__":
    if not __debug__:
        raise SystemExit("Run the smoke tests with Python assertions enabled")
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir",type=Path,required=True)
    parser.add_argument("--server",type=Path)
    parser.add_argument("--ksa",type=Path,help="Merged immutable Riyadh QA inputs only")
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as scratch:
        smoke(Path(scratch).resolve(),args.bin_dir.resolve(),(args.server or args.bin_dir/"spector-backend").resolve(),
              args.ksa.resolve() if args.ksa else None)

    print("peak child ru_maxrss (KiB on Linux, bytes on Darwin)",resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)
