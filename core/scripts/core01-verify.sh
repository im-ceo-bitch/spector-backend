#!/usr/bin/env bash
# Verification only. No deployment, database provisioning or archive application.
set -euo pipefail
cd "$(dirname "$0")/../.."
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
toolchain="1.100.1"
cargo +"$toolchain" fmt --all -- --check
cargo +"$toolchain" clippy --workspace --all-targets --locked -- -D warnings
cargo +"$toolchain" test --workspace --locked
if [[ "${1:-}" == "--disposable-postgres" ]]; then
  : "${TEST_DATABASE_URL:?Set a dedicated disposable PostgreSQL test database}"
  # The ignored tests mutate database state. Refuse non-loopback or non-test DBs.
  python3 - <<'PY'
import os,re,urllib.parse
u=urllib.parse.urlsplit(os.environ["TEST_DATABASE_URL"])
if (u.scheme not in ("postgres","postgresql") or u.hostname not in ("127.0.0.1","::1")
    or not re.fullmatch(r"spector_(test|ci|core01_test)(_[A-Za-z0-9]+)?",u.path.lstrip("/"))
    or u.query or u.fragment or not u.username):
    raise SystemExit("Use an isolated disposable DB called spector_test, spector_ci or spector_core01_test on literal loopback (no URI overrides)")
PY
  cargo +"$toolchain" test --workspace --locked --exclude spector-lab -- --ignored
elif [[ $# != 0 ]]; then
  echo "Usage: bash core/scripts/core01-verify.sh [--disposable-postgres]" >&2
  exit 2
else
  echo "PostgreSQL tests not requested; use --disposable-postgres after provisioning a dedicated DB."
fi
