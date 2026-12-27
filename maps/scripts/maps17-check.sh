#!/usr/bin/env bash
# Local gate, never deploys. Pass only disposable test databases.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
target="${CARGO_TARGET_DIR:-target}"
python3 maps/scripts/maps17-hardcode-audit.py
python3 maps/scripts/maps-region-test.py
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
if [[ -n "${TEST_DATABASE_URL:-}" ]]; then
  cargo test --locked --workspace --exclude spector-lab -- --ignored
  if [[ -n "${SPECTOR_LAB_TEST_DATABASE_URL:-}" ]]; then
    cargo test --locked -p spector-lab -- --ignored
  else
    echo "Dedicated Lab PostgreSQL test skipped." >&2
  fi
else
  echo "PostgreSQL integration suite skipped. Use a disposable TEST_DATABASE_URL." >&2
fi
cargo build --locked --workspace
bash maps/scripts/maps13-check.sh
python3 maps/scripts/maps17-smoke.py --bin-dir "$target/debug"
if [[ -n "${MAPS17_RIYADH_ARCHIVES:-}" ]]; then
  export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_OPT_LEVEL=2
  cargo build --locked --release -p spector-server -p spector-road-graph -p spector-map-data \
    -p spector-route-matrix -p spector-routing -p spector-geocoding -p spector-maps-delivery --bins --examples
  python3 maps/scripts/maps17-riyadh.py --input "$MAPS17_RIYADH_ARCHIVES" --bin-dir "$target/release"
else
  echo 'Real Saudi comparison skipped. Set MAPS17_RIYADH_ARCHIVES to the directory with the five pinned data ZIPs.' >&2
fi
if [[ -n "${TEST_DATABASE_URL:-}" && -n "${MAPS17_RIYADH_ARCHIVES:-}" ]]; then
  echo 'MAPS-17 backend checks passed with PostgreSQL and Riyadh replay.'
else
  echo 'MAPS-17 local subset passed. This is not the full backend gate.'
fi
