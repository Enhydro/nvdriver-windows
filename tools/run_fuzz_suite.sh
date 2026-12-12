#!/usr/bin/env bash
# Deterministic decoder/model fuzz suites (P-Muse-5, P-Muse-6).
# Runs the release-mode integration suites under one hard 600 s bound.
# Offline only; never run with sudo.
set -euo pipefail

cd "$(dirname "$0")/.."

timeout 600 bash -c '
  cargo test --release -p nv-win-abi --test fuzz_wire --test escape_diff \
    -p nv-win-core --test fuzz_decoders --test fuzz_models --test fuzz_vm_evidence \
    --test fuzz_vblank_chain --test flip_fold_seqlock \
    --test fuzz_coverage_closers --test fuzz_stop_budget --test fuzz_evo_gate_model \
    --test fuzz_flip_mutation_pins \
    --test fuzz_flip_completion --test fuzz_proof_readiness && \
    --test fuzz_gate5_inputs && \
    --test fuzz_flip_chain_drains && \
  cargo test --release --manifest-path umd/nvdriver-umd/Cargo.toml --test fuzz_cmdstream
'
