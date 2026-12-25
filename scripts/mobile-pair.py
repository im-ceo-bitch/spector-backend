#!/usr/bin/env python3
"""Provision one private sandbox passenger pairing. No cloud account required."""
import argparse
import hashlib
import json
import os
import pathlib
import secrets
import time
import urllib.request
import uuid

def identifier(value):
    value = uuid.UUID(value)
    if not value.int:
        raise ValueError("nil UUID")
    return str(value)

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--tenant", help="Sandbox tenant UUID (auto-select only if one read-write tenant)")
    p.add_argument("--session", help="Reuse the same passenger session UUID when rotating its code")
    p.add_argument("--tariff", action="append", help="Existing synthetic app-upfront tariff UUID, up to four. If absent, publish demo tariffs via loopback.")
    p.add_argument("--mobility-policy", action="append", help="Synthetic airport/corridor policy UUID (up to 16)")
    p.add_argument("--demo", action="store_true", help="Allow owned sandbox driver transitions and simulation runs")
    p.add_argument("--hours", type=int, default=24, choices=range(1,169), metavar="1..168")
    p.add_argument("--out", required=True, type=pathlib.Path, help="New private directory under secrets/")
    args = p.parse_args()
    if args.out.exists():
        p.error("Output directory already exists; choose a new one to avoid overwriting credentials")
    keys = json.loads(os.environ.get("SPECTOR_API_KEYS_JSON", "[]"))
    rw = {identifier(k["tenant_id"]):k["token"] for k in keys if k.get("scope")=="read_write"}
    tenant = identifier(args.tenant) if args.tenant else (next(iter(rw)) if len(rw)==1 else None)
    if tenant is None:
        p.error("Specify --tenant or configure one local read-write operator in SPECTOR_API_KEYS_JSON")
    session = identifier(args.session) if args.session else str(uuid.uuid4())
    now = int(time.time()*1000)
    expiry = now + args.hours*3_600_000
    tariffs = [identifier(t) for t in args.tariff or []]
    if tariffs and (not 1<=len(tariffs)<=4 or len(set(tariffs))!=len(tariffs)):
        p.error("Specify 1–4 distinct tariff UUIDs")
    if not tariffs:
        token = rw.get(tenant)
        if not token:
            p.error("A matching local Sandbox operator credential is required to publish synthetic tariffs")
        if os.environ.get("SPECTOR_RUNTIME_MODE","sandbox")!="sandbox":
            p.error("Refusing to publish test tariffs outside sandbox")
        graph_path = os.environ.get("SPECTOR_TRAFFIC_GRAPH_PATH")
        if not graph_path:
            p.error("Set SPECTOR_TRAFFIC_GRAPH_PATH to the graph loaded by the running local backend")
        graph = json.loads(pathlib.Path(graph_path).read_text())["sha256"]
        # Explicitly synthetic demonstration amounts, not legal/market tariffs.
        for name, base, km, minute in [("economy",400,150,35),("comfort",600,210,50),("business",900,300,70),("xl",1000,320,80)]:
            tid=str(uuid.uuid4())
            tariff=dict(id=tid,code="mobile-demo-"+tid,version=1,market="saudi_national",service_class=name,
                kind="app_upfront",source="synthetic",approval_ref="sandbox-only",graph_sha256=graph,
                valid_from_ms=now-60_000,valid_until_ms=expiry+3_600_000,quote_ttl_seconds=120,
                base_halalas=base,per_km_halalas=km,per_minute_halalas=minute,booking_halalas=100,
                fixed_discount_halalas=0,multiplier_bps=10000,max_multiplier_bps=10000,min_halalas=500,
                max_halalas=200000,tax=dict(mode="not_charged",vat_bps=0,treatment_ref="sandbox-only"),
                platform_share_bps=0,avoid_tolls=True)
            req=urllib.request.Request("http://127.0.0.1:8080/v1/fare/tariffs",
                data=json.dumps(tariff).encode(),
                headers={"Content-Type":"application/json","Authorization":"Bearer "+token})
            # Never forward the operator token on a redirect.
            class NoRedirect(urllib.request.HTTPRedirectHandler):
                def redirect_request(self,*a,**kw): return None
            with urllib.request.build_opener(NoRedirect()).open(req,timeout=10) as response:
                if response.status not in (200,201):
                    raise RuntimeError("Tariff not published")
            tariffs.append(tid)
    mobility=[identifier(v) for v in args.mobility_policy or []]
    if len(mobility)>16 or len(set(mobility))!=len(mobility):
        p.error("Specify up to 16 distinct mobility policy UUIDs")
    secret=secrets.token_hex(32)
    entry=dict(tenant_id=tenant,session_id=session,secret_sha256=hashlib.sha256(secret.encode()).hexdigest(),expires_at_ms=expiry,tariff_ids=tariffs,mobility_policy_ids=mobility,demo_enabled=args.demo)
    os.umask(0o077)
    args.out.mkdir(mode=0o700,parents=True,exist_ok=False)
    (args.out/"sessions.json").write_text(json.dumps([entry],indent=2)+"\n")
    (args.out/"passenger-code.txt").write_text(secret+"\n")
    print("Pairing prepared. Registry: sessions.json; private iPhone code: passenger-code.txt.")
    print("Session:", session)
    print("Do not commit either file. Restart the sandbox with the new registry and use HTTPS passenger origin only.")
if __name__=="__main__":
    main()
