#!/usr/bin/env bash
# Deterministic mutant (RED-then-restore) harness (docs/verification spec §3.2).
#
# For each named mutant patch under tests/parity/fixtures/mutants/:
#   1. verify the patch applies cleanly to the tree;
#   2. apply it, run the owning suite and expect RED (nonzero);
#   3. restore the tree, verify the owning suite is GREEN and git diff is empty.
# A mutant whose owning suite stays GREEN is reported as SURVIVOR (exit 3)
# after restoring byte-identical source. Never commits, pushes, or touches a
# VM/GPU. --dry-run prints the plan without modifying anything.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
DEFAULT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="$DEFAULT_ROOT"
MUTANT_DIR=""
DRY_RUN=0
LIST_ONLY=0
NAMES=()
APPLIED_PATCH=""

usage() {
    cat <<'EOF'
Usage: tools/run_mutant_pins.sh [--dry-run] [--list] [--root DIR]
       [--patch-dir DIR] [MUTANT ...]

Each MUTANT is a patch stem under tests/parity/fixtures/mutants/ with a
sibling <stem>.meta carrying:
  suite=<shell command run from repo root>
  expect=KILLED|SURVIVOR   (informational; outcome is observed)

Exit codes: 0 all mutants killed + restored GREEN, 1 harness/restore error,
2 usage/missing fixture, 3 at least one SURVIVOR.
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --dry-run) DRY_RUN=1; shift ;;
        --list) LIST_ONLY=1; shift ;;
        --root)
            [[ $# -ge 2 ]] || { usage >&2; exit 2; }
            ROOT="$2"; shift 2 ;;
        --patch-dir)
            [[ $# -ge 2 ]] || { usage >&2; exit 2; }
            MUTANT_DIR="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        --all) NAMES=(); shift ;;
        --*) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
        *) NAMES+=("$1"); shift ;;
    esac
done

ROOT="$(cd "$ROOT" && pwd)"
if [[ -z "$MUTANT_DIR" ]]; then
    MUTANT_DIR="$ROOT/tests/parity/fixtures/mutants"
fi

mutant_names() {
    if [[ ${#NAMES[@]} -gt 0 ]]; then
        local n
        for n in "${NAMES[@]}"; do
            n="${n%.patch}"
            printf '%s\n' "$n"
        done
    else
        local p
        for p in "$MUTANT_DIR"/*.patch; do
            [[ -e "$p" ]] || continue
            basename "$p" .patch
        done
    fi
}

meta_value() {
    local key="$1" file="$2"
    sed -n "s/^${key}=//p" "$file" | head -n 1
}

restore_patch() {
    local patch_file="$1"
    if [[ -z "${APPLIED_PATCH:-}" ]]; then
        return 0
    fi
    if git -C "$ROOT" apply -R "$patch_file" >/dev/null 2>&1; then
        APPLIED_PATCH=""
        return 0
    fi
    # Fallback to git checkout of the touched paths if reverse-apply is
    # impossible (e.g. an interrupted edit); then clear the marker.
    local path
    while IFS= read -r path; do
        [[ -n "$path" ]] || continue
        git -C "$ROOT" checkout -- "$path" >/dev/null 2>&1 || true
    done < <(git -C "$ROOT" apply --numstat "$patch_file" 2>/dev/null | awk '{print $3}')
    APPLIED_PATCH=""
}

TMP_LOG_DIR=""
cleanup() {
    local rc=$?
    if [[ -n "${APPLIED_PATCH:-}" ]]; then
        restore_patch "$APPLIED_PATCH" || true
    fi
    if [[ -n "${TMP_LOG_DIR:-}" ]]; then
        rm -rf "$TMP_LOG_DIR" || true
    fi
    exit "$rc"
}
trap cleanup EXIT INT TERM

touched_files() {
    git -C "$ROOT" apply --numstat "$1" | awk '{print $3}'
}

diff_is_empty() {
    local patch_file="$1"
    local paths=()
    local p
    while IFS= read -r p; do
        [[ -n "$p" ]] && paths+=("$p")
    done < <(touched_files "$patch_file")
    if [[ ${#paths[@]} -eq 0 ]]; then
        return 1
    fi
    git -C "$ROOT" diff --quiet -- "${paths[@]}"
}

run_suite() {
    local suite="$1"
    local log_file="$2"
    (cd "$ROOT" && bash -c "$suite") >"$log_file" 2>&1
}

if [[ "$LIST_ONLY" -eq 1 ]]; then
    while IFS= read -r name; do
        meta="$MUTANT_DIR/$name.meta"
        suite="$(meta_value suite "$meta" 2>/dev/null || true)"
        expect="$(meta_value expect "$meta" 2>/dev/null || true)"
        printf '%s\t%s\t%s\n' "$name" "${expect:-unknown}" "$suite"
    done < <(mutant_names)
    exit 0
fi

if [[ ! -d "$ROOT/.git" ]] && ! git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1; then
    echo "error: $ROOT is not a git work tree" >&2
    exit 2
fi
if [[ ! -d "$MUTANT_DIR" ]]; then
    echo "error: mutant directory not found: $MUTANT_DIR" >&2
    exit 2
fi

TMP_LOG_DIR="$(mktemp -d "${TMPDIR:-/tmp}/mutant-pins.XXXXXX")"

survivors=0
checked=0
while IFS= read -r name; do
    patch_file="$MUTANT_DIR/$name.patch"
    meta_file="$MUTANT_DIR/$name.meta"
    if [[ ! -f "$patch_file" ]]; then
        echo "error: missing patch for mutant '$name': $patch_file" >&2
        exit 2
    fi
    if [[ ! -f "$meta_file" ]]; then
        echo "error: missing metadata for mutant '$name': $meta_file" >&2
        exit 2
    fi
    suite="$(meta_value suite "$meta_file")"
    expect="$(meta_value expect "$meta_file")"
    if [[ -z "$suite" ]]; then
        echo "error: mutant '$name' metadata has no suite= command" >&2
        exit 2
    fi

    if [[ "$DRY_RUN" -eq 1 ]]; then
        echo "DRY-RUN mutant=$name"
        echo "  patch=$patch_file"
        echo "  suite=$suite"
        echo "  expect=${expect:-KILLED}"
        if [[ "${expect:-}" == "SURVIVOR" ]]; then
            echo "  plan: git apply --check -> apply patch -> run suite (expect SURVIVOR/GREEN) -> restore/verify empty git diff"
        else
            echo "  plan: git apply --check -> apply patch -> run suite (expect RED) -> restore/verify empty git diff -> run suite (expect GREEN)"
        fi
        checked=$((checked + 1))
        continue
    fi

    echo "==> mutant $name (expect ${expect:-KILLED})"
    if ! git -C "$ROOT" apply --check "$patch_file"; then
        echo "error: patch does not apply cleanly: $patch_file" >&2
        exit 1
    fi
    git -C "$ROOT" apply "$patch_file"
    APPLIED_PATCH="$patch_file"

    mutated_log="$TMP_LOG_DIR/${name}.mutated.log"
    if run_suite "$suite" "$mutated_log"; then
        mutated_status=0
    else
        mutated_status=$?
    fi

    if [[ "$mutated_status" -eq 0 ]]; then
        restore_patch "$patch_file"
        if ! diff_is_empty "$patch_file"; then
            echo "error: tree not restored for $name after survivor run" >&2
            exit 1
        fi
        echo "SURVIVOR $name: owning suite stayed GREEN under mutation"
        echo "  restored; git diff empty"
        survivors=$((survivors + 1))
        checked=$((checked + 1))
        continue
    fi

    # RED observed: restore and require the unmutated tree to be GREEN and
    # byte-identical (empty git diff) for every touched file.
    restore_patch "$patch_file"
    if ! diff_is_empty "$patch_file"; then
        echo "error: tree not restored for $name after RED run" >&2
        exit 1
    fi
    restored_log="$TMP_LOG_DIR/${name}.restored.log"
    if ! run_suite "$suite" "$restored_log"; then
        echo "error: restored owning suite is not GREEN for $name" >&2
        tail -n 40 "$restored_log" >&2 || true
        exit 1
    fi
    echo "KILLED $name: RED under mutation, GREEN restored, git diff empty"
    checked=$((checked + 1))
done < <(mutant_names)

if [[ "$checked" -eq 0 ]]; then
    echo "error: no mutants found in $MUTANT_DIR" >&2
    exit 2
fi
if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "mutant pins: $checked plan(s) (dry-run)"
    exit 0
fi
if [[ "$survivors" -gt 0 ]]; then
    echo "mutant pins: $survivors SURVIVOR(s) of $checked (exit 3)"
    exit 3
fi
echo "mutant pins: $checked killed (exit 0)"
exit 0
