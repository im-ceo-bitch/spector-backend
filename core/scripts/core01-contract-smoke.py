#!/usr/bin/env python3
"""Real HTTP contract checks, with and without a synthetic graph (local test DB only)."""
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
BASE = "http://127.0.0.1:18110"
OPENER = build_opener(ProxyHandler({}))


def fetch(path, token=None):
    headers = {"Authorization": "Bearer " + token} if token else {}
    try:
        with OPENER.open(Request(BASE + path, headers=headers), timeout=2) as response:
            return response.status, response.headers, json.load(response)
    except HTTPError as e:
        with e:
            return e.code, e.headers, json.load(e)


def run_case(env, graph_sha):
    token = secrets.token_urlsafe(32)
    env["SPECTOR_API_KEYS_JSON"] = json.dumps([{
        "tenant_id": str(uuid.uuid4()), "token": token, "scope": "read_only",
    }])
    with tempfile.TemporaryFile() as log:
        server = subprocess.Popen(
            [str(ROOT / "target/debug/spector-backend")],
            stdout=log, stderr=log, cwd=ROOT, env=env,
        )
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                if server.poll() is not None:
                    raise RuntimeError("backend exited before ready")
                try:
                    if fetch("/health/ready")[0] == 200:
                        break
                except (URLError, TimeoutError, OSError):
                    pass
                time.sleep(0.2)
            else:
                raise RuntimeError("backend did not become ready")
            assert fetch("/v1/contracts")[0] == 401
            status, headers, body = fetch("/v1/contracts", token)
            assert status == 200 and headers["Cache-Control"] == "private, no-store"
            assert body["schema_version"] == 1
            assert body["runtime_mode"] == "sandbox"
            assert body["graph_sha256"] == graph_sha
            assert body["business_time_zone"] == "Asia/Riyadh"
            assert body["currency"] == "SAR" and body["money_unit"] == "halala"
            assert body["coordinate_order"] == ["lon", "lat"]
            assert "ready" not in body and "token" not in body
            info = fetch("/v1/info", token)
            assert info[0] == 200 and "unified_contracts_rest_v1" in info[2]["capabilities"]
            assert server.poll() is None
        finally:
            if server.poll() is None:
                server.terminate()
            try:
                server.wait(timeout=20)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
                raise
        assert server.returncode == 0, "backend did not shut down cleanly"


def main():
    dsn = os.environ["TEST_DATABASE_URL"]
    u = urlsplit(dsn)
    if (u.scheme not in ("postgres", "postgresql") or u.hostname not in ("127.0.0.1", "::1")
            or not re.fullmatch(r"spector_(test|ci|core01_test)(_[A-Za-z0-9]+)?", u.path.lstrip("/"))
            or u.query or u.fragment or not u.username):
        raise SystemExit("Set a dedicated disposable loopback TEST_DATABASE_URL")
    env = {k: v for k, v in os.environ.items() if not k.startswith("SPECTOR_")}
    env.update(DATABASE_URL=dsn, SPECTOR_RUNTIME_MODE="sandbox",
               SPECTOR_AUTO_MIGRATE="true", SPECTOR_ALLOW_INSECURE_BIND="false",
               SPECTOR_HTTP_ADDR="127.0.0.1:18110", SPECTOR_GRPC_ADDR="127.0.0.1:15110")
    run_case(env.copy(), None)
    with tempfile.TemporaryDirectory() as directory:
        maps = directory + "/maps"
        graph = directory + "/graph.json"
        for args in (
            ["spector-map-data", "--root", maps, "sync", "maps/examples/road-graph/manifest.json", "--activate"],
            ["spector-road-graph", "build", "--map-root", maps, "--region", "saudi-synthetic",
             "--release", "v1", "--dataset", "osm", "--output", graph],
        ):
            subprocess.run([str(ROOT / "target/debug" / args[0]), *args[1:]],
                           cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL)
        sha = json.loads(Path(graph).read_text())["sha256"]
        env["SPECTOR_TRAFFIC_GRAPH_PATH"] = graph
        run_case(env.copy(), sha)
    print("CORE-01 contract HTTP smoke: authenticated metadata, absent/pinned synthetic graph, capability, graceful shutdown passed")


if __name__ == "__main__":
    main()
