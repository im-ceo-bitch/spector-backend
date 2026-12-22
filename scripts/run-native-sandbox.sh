#!/usr/bin/env bash
# Run an already-built native Rust server with an explicitly configured local DB.
set -euo pipefail
: "${DATABASE_URL:?Set a local, dedicated Sandbox PostgreSQL URL}"
: "${SPECTOR_API_KEYS_JSON:?Set private Sandbox operator credentials}"
python3 - <<'PY'
import os
from urllib.parse import urlsplit
url = urlsplit(os.environ["DATABASE_URL"])
if url.scheme not in ("postgres", "postgresql") or url.hostname not in ("127.0.0.1", "::1", "localhost"):
    raise SystemExit("Native Sandbox requires a loopback PostgreSQL URL")
if not url.path or url.path == "/":
    raise SystemExit("Specify a dedicated local Sandbox database")
PY
export SPECTOR_RUNTIME_MODE=sandbox
export SPECTOR_HTTP_ADDR=127.0.0.1:8080 SPECTOR_GRPC_ADDR=127.0.0.1:50051
export SPECTOR_ALLOW_INSECURE_BIND=false SPECTOR_AUTO_MIGRATE=true
binary="${SPECTOR_NATIVE_BINARY:-target/release/spector-backend}"
if [ ! -x "$binary" ]; then
    echo 'Build the native binary first: CARGO_BUILD_JOBS=2 cargo build --release --locked -p spector-server' >&2
    exit 1
fi
exec "$binary"
