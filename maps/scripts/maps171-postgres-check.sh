#!/usr/bin/env bash
# Optional Lab group. Never connect to a production or main sandbox database.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ -z "${SPECTOR_LAB_TEST_DATABASE_URL:-}" ]]; then
    echo 'Set a dedicated empty spector_lab_test PostgreSQL URL.' >&2
    exit 2
fi
python3 - <<'PY'
from urllib.parse import urlsplit
import os
uri = urlsplit(os.environ['SPECTOR_LAB_TEST_DATABASE_URL'])
if uri.scheme not in ('postgresql', 'postgres') or uri.path != '/spector_lab_test' or uri.query or uri.fragment:
    raise SystemExit("Expected a dedicated database named spector_lab_test.")
PY
log=$(mktemp)
trap 'rm -f "$log"' EXIT
cargo test --locked -p spector-lab --features external-db-tests --test postgres_lifecycle \
  -- --ignored --test-threads=1 | tee "$log"
if ! grep -Eq 'test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored;' "$log"; then
    echo 'No completed external Lab lifecycle test. Refusing to count a filtered run.' >&2
    exit 1
fi
