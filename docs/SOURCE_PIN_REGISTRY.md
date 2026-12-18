# Source-Pin Logical Source Registry [A]

**Status:** B accepted registry commit `c799db14` / tree `f437903f`.
Implemented tooling (host-side only); no production source was moved.
REFACTOR-2 and REFACTOR-4 may use this registry for split-aware source-pin
resolution. R4 wires `src/nvidia/tests/gate5_review.rs` through the shared
`source_pins` API, with the same needles and test names; R3 does not touch it.
Evidence: `[A]` static tooling/design; `[V]` host tests.

## Problem

Many host tests statically pin source text with
`include_str!("relative/path.rs")` (27 test files, 77 call sites at base
`28381753`). After a facade split, the pinned function/needle lives in a
portion file, while the original path stays a thin `pub use` facade. A
single-file `include_str!` then silently pins the empty facade and fails (or
worse, pins less than intended). The audit tools have the same problem when
they read a fixed source path (`audit_cpl_abi.py`, `audit_display_ddis.py`).

## Registry file

`tools/source_pin_registry.tsv` is the single source of truth. It is a
UTF-8, line-oriented TSV (parsed by both Python and the Rust test helper):

```text
# logical_path<TAB>facade_path<TAB>portions
kernel-wddm/src/gsp_session.rs	kernel-wddm/src/gsp_session.rs
src/nvidia/src/rmapi/mod.rs	src/nvidia/src/rmapi/mod.rs
```

- Column 1 (`logical_path`) is the repo-relative path tests/tools ask for.
- Column 2 (`facade_path`) is the repo-relative file that remains at the
  original path (often the same as `logical_path`).
- Column 3 (optional) is a comma-separated list of repo-relative portion files
  appended **after** the facade in the listed order.
- Blank lines and `#` comments are ignored; paths must be repo-relative with
  no absolute/traversal/empty components; duplicate logical names, duplicate
  portions, a facade listed as its own portion, missing files, and one path
  owned by two logical entries are rejected by `--check`.
- Registry entries exist for every current source-pin target (source, docs,
  tool, and R4 test-monolith paths); the registry also pre-registers the
  REFACTOR-1/2/3/4 planned split facades with empty portions so a split only
  fills in its portion list.

## Resolution rule (identical in Python and Rust)

For a logical path, read the facade and each portion in listed order. Join
parts with a single `\n` only when the previous part does not already end in
`\n`. An unregistered path resolves to itself (single file), so existing
synthetic fixtures without a registry continue to work. Missing registry
files or missing entries/portions fail closed with an explicit error in the
Rust helper and in `validate_registry`; tools that only scan should call
`load_registry(root)` (absent registry -> identity) unless they are validating
the registry itself.

When a pin extracts a function block or searches for an arm sequence that
lives inside one portion, the needle and its surrounding block are still
contiguous. Keep a moved logical unit in one portion; do not split a single
pinned function across two portion files.

## Python API (`tools/source_pin_registry.py`)

```python
from source_pin_registry import load_registry, read_logical_source

registry = load_registry(root)                     # empty registry if file absent
registry.entry_for("src/nvidia/src/rmapi/mod.rs")  # SourcePinEntry | None
registry.paths_for(logical_or_path)                # (facade, *portions)
registry.resolve_paths(root, logical_or_path)      # existing Paths (fail closed)
registry.read_logical_source(root, logical_or_path) # concatenated text
registry.logical_for_path(rel_path)                # portion/facade -> logical
registry.is_portion(rel_path)                      # bool
read_logical_source(root, path)                    # module-level convenience
```

CLI:

```bash
python3 tools/source_pin_registry.py --json
python3 tools/source_pin_registry.py --check --json
```

`--check` validates the TSV, every declared path exists, no paths overlap,
and every current `include_str!` / `source_pins::source` call under
`src/nvidia/tests/**` names a registered logical source (or is an external
URL). Exit 0 only when the registry is clean.

### Audit-tool wiring already consuming the registry

- `tools/audit_test_coverage_matrix.py`: registered portion files are folded
  into the owning facade row (they do not become new module rows or grow
  `tools/test_coverage_baseline.json`); module raw text/unit-test counts come
  from facade + portions, including `tests.rs` companion portions (chunks keep
  the owning module's unit-test count), and integration-test portions inherit
  their facade's fuzz/differential classification regardless of chunk stem.
- `tools/audit_model_wiring.py`: model discovery skips registered portions and
  aggregates `public_surface()` over facade + portions, so model surface
  counts/status remain stable across a split.
- `tools/audit_cpl_abi.py` / `tools/audit_display_ddis.py`: default logical
  `kernel-wddm/src/dxgk.rs` and `src/nvidia/src/rmapi/mod.rs` scans read the
  logical source (facade + portions); explicit `--rmapi`/`--dxgk` path
  overrides still read only that file for synthetic tests.

## Rust test API (`src/nvidia/tests/support/source_pins.rs`)

Integration tests include the shared module once at the test-crate root:

```rust
#[path = "support/source_pins.rs"]
mod source_pins;
```

Available functions:

- `source(logical_path) -> &'static str` — cached logical source; panics with
  a clear message on missing registry/entry/file.
- `try_source(logical_path) -> Result<String, String>` — uncached real tree.
- `try_source_in(root, logical_path) -> Result<String, String>` — explicit
  fixture root for registry tests/offline tools.
- `resolve_paths_in(root, logical_path) -> Result<Vec<PathBuf>, String>`.
- `repo_root() -> PathBuf` — walks up from `CARGO_MANIFEST_DIR` to the
  directory holding `tools/source_pin_registry.tsv`.

Convert a single-file pin without changing any assertion/needle/test name:

```rust
// before
let src = include_str!("../src/rmapi/controls.rs");
// after
let src = source_pins::source("src/nvidia/src/rmapi/controls.rs");

// before (top-level const)
const DXGK_RS: &str = include_str!("../../../kernel-wddm/src/dxgk.rs");
// after (function; call sites use dxgk_rs())
fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}

// before (local const inside a test)
const FIRST_MODESET_RS: &str = include_str!("../src/gpu/display/first_modeset_model.rs");
// after (local variable)
let first_modeset_rs = source_pins::source("src/nvidia/src/gpu/display/first_modeset_model.rs");
```

For files split into submodules (`display_wiring_pins/*`), submodules call
`crate::source_pins::source("repo/relative/path")` because the module is
declared on the test-crate root.

All `include_str!` source pins except `gate5_review.rs` are migrated to this
API in the same commit as the registry. `src/nvidia/tests/gate5_review.rs` is
intentionally not edited by R3; R4 wires its pin sources via
`#[path = "support/source_pins.rs"] mod source_pins;` and
`source_pins::source("...")` (no separate scheme), with the same needles and
test names.

## Split procedure for REFACTOR-2 / REFACTOR-4 (and REFACTOR-3)

1. Keep the original module path as a thin facade; put production code in
   focused portions. Move tests only under a preserved test module path.
2. Add the new production portion paths to the third column of that facade's
   row in `tools/source_pin_registry.tsv` in deterministic logical order:
   `logical<TAB>facade<TAB>portion_a.rs,portion_b.rs,...`. Do not list
   `tests.rs` unless a pin intentionally targets test code. Update only this
   row, never the test needles.
3. For any pin test not yet using the shared helper (currently only
   `gate5_review.rs`, wired by R4; R3 does not touch it), declare the shared
   module and switch the source read as shown above. Keep every needle,
   assertion, test name, seed, and ignored status unchanged.
4. Run `python3 tools/source_pin_registry.py --check --json`, every affected
   source-pin test, the parity tests, both fmt checks, clippy `-D warnings`,
   and workspace tests. The reproducibility proof is: base logical source text
   is unchanged as a concatenation of facade + portions, and all source-pin
   test names/counts stay identical.

## Preconditions and ownership

- REFACTOR-2 and REFACTOR-4 may use this registry (B acceptance) but must not
  move a pinned source until they have added its portions to the registry and
  run `--check` clean; R4 wires `gate5_review.rs` via `source_pins`; R3 does
  not touch it (no separate scheme).
- REFACTOR-1's `dxgk` invariance checker stays separate; it may also consume
  this registry entry for `kernel-wddm/src/dxgk.rs` if desired.
- Generated docs are still regenerated only through their generators in ONE
  final regen commit after the moves; this registry commit does not edit
  generated docs or baselines.
- Baselines stay shrink-only; new test files/helper APIs must not grow them.
