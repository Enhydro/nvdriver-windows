#!/usr/bin/env bash
# Lane fast-gate helper (docs/OFFLINE_TESTING.md fast gate rule).
#
# Runs `cargo fmt --check`, clippy `-D warnings`, and `cargo test --workspace`,
# followed by audits only for the files touched relative to --base (default
# HEAD). `--skip-cargo` skips the three cargo steps and runs only the touched
# audits (documented passthrough for hosts/lanes without a cargo run).
set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
SCRIPT_REPO="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$SCRIPT_REPO"
BASE="${FAST_GATE_BASE:-HEAD}"
SKIP_CARGO=0
DRY_RUN=0

usage() {
    cat <<'EOF'
Usage: tools/check_fast_gate.sh [--skip-cargo] [--base REF] [--root DIR]
       [--dry-run]

Steps:
  1. cargo fmt --all -- --check
  2. cargo clippy --workspace --all-targets -- -D warnings
  3. cargo test --workspace
  4. touched audits (changed files vs --base, default HEAD/FAST_GATE_BASE):
     - *.md: check_docs_links, audit_docs_metadata --strict,
       audit_generated_docs_fresh
     - core Rust (src/nvidia, src/common/abi): audit_test_coverage_matrix
       --baseline, audit_generated_docs_fresh (coverage-matrix freshness)
     - display Rust (src/nvidia/src/gpu/display): audit_display_test_coverage
       --strict
     - core/kernel sources: audit_clean_room_sources --strict

--skip-cargo passthrough skips steps 1-3 and runs only the touched audits.
Exit code is non-zero on the first failing fmt/clippy/test/audit step.
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --skip-cargo) SKIP_CARGO=1; shift ;;
        --base)
            [[ $# -ge 2 ]] || { usage >&2; exit 2; }
            BASE="$2"; shift 2 ;;
        --root)
            [[ $# -ge 2 ]] || { usage >&2; exit 2; }
            ROOT="$2"; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
    esac
done

ROOT="$(cd "$ROOT" && pwd)"

run_step() {
    local name="$1"
    shift
    echo "=== [FAST-GATE] $name ==="
    if [[ "$DRY_RUN" -eq 1 ]]; then
        printf '  (cd %s && %s)\n' "$ROOT" "$*"
        return 0
    fi
    ( cd "$ROOT" && "$@" )
    local rc=$?
    if [[ "$rc" -ne 0 ]]; then
        echo "fast gate FAILED: $name (exit $rc)" >&2
        exit "$rc"
    fi
}

if [[ "$SKIP_CARGO" -eq 0 ]]; then
    run_step "cargo fmt --check" cargo fmt --all -- --check
    run_step "cargo clippy -D warnings" cargo clippy --workspace --all-targets -- -D warnings
    run_step "cargo test --workspace" cargo test --workspace
else
    echo "=== [FAST-GATE] --skip-cargo: cargo steps skipped ==="
fi

if [[ "$DRY_RUN" -eq 0 ]] && ! git -C "$ROOT" rev-parse --verify --quiet "${BASE}^{commit}" >/dev/null; then
    echo "error: base ref not found in $ROOT: $BASE" >&2
    exit 2
fi
mapfile -t CHANGED < <(
    git -C "$ROOT" diff --name-only "$BASE" 2>/dev/null || true
    git -C "$ROOT" ls-files --others --exclude-standard 2>/dev/null || true
)

matches_changed() {
    local pattern="$1" file
    for file in "${CHANGED[@]}"; do
        [[ -n "$file" ]] || continue
        case "$file" in
            $pattern) return 0 ;;
        esac
    done
    return 1
}

if [[ ${#CHANGED[@]} -eq 0 ]]; then
    echo "=== [FAST-GATE] touched audits: no changed files vs $BASE ==="
    echo "=== [FAST-GATE] PASS (base=$BASE, changed=0) ==="
    exit 0
fi

if matches_changed '*.md'; then
    run_step "docs links" python3 "$SCRIPT_REPO/tools/check_docs_links.py" --root "$ROOT"
    run_step "docs metadata" python3 "$SCRIPT_REPO/tools/audit_docs_metadata.py" --root "$ROOT" --strict
    run_step "docs freshness" python3 "$SCRIPT_REPO/tools/audit_generated_docs_fresh.py" --root "$ROOT"
fi

if matches_changed 'src/nvidia/*' || matches_changed 'src/common/abi/*'; then
    run_step "coverage matrix baseline" python3 "$SCRIPT_REPO/tools/audit_test_coverage_matrix.py" \
        --root "$ROOT" --baseline tools/test_coverage_baseline.json
    run_step "coverage matrix freshness" python3 "$SCRIPT_REPO/tools/audit_generated_docs_fresh.py" \
        --root "$ROOT"
fi

if matches_changed 'src/nvidia/src/gpu/display/*'; then
    run_step "display test coverage" python3 "$SCRIPT_REPO/tools/audit_display_test_coverage.py" \
        --root "$ROOT" --strict
fi

if matches_changed 'src/*' || matches_changed 'kernel-wddm/*' || matches_changed 'tools/*'; then
    run_step "clean-room sources" python3 "$SCRIPT_REPO/tools/audit_clean_room_sources.py" \
        --root "$ROOT" --strict
fi

echo "=== [FAST-GATE] PASS (base=$BASE, changed=${#CHANGED[@]}) ==="
exit 0
