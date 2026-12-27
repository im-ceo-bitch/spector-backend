#!/usr/bin/env bash
# Run in repo root, in a Rust environment with toolchain from rust-toolchain.toml.
# This is a validation command, not a deployment or state mutation.
set -euo pipefail
cargo check --locked -p spector-route-matrix --all-targets
cargo test --locked -p spector-route-matrix -p spector-routing -p spector-road-graph
cargo clippy --locked -p spector-route-matrix --all-targets -- -D warnings
cargo check --locked -p spector-server
