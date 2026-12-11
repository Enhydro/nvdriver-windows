#!/usr/bin/env bash
# Deterministic decoder fuzz/robustness suite (P-Muse-5).
# Runs the release-mode integration suites with a hard 600 s bound.
# Offline only; never run with sudo.
set -euo pipefail

cd "$(dirname "$0")/.."

timeout 600 cargo test --release -p nv-win-abi --test fuzz_wire -p nv-win-core --test fuzz_decoders
