# INF PCI-ID Coverage

Evidence tags: `[A]` static audit/generator output, `[V]` offline
test verification. Generated mechanically by
`tools/gen_inf_pci_ids.py` (core IDs from `src/nvidia/` via the
same sources `audit_arch_matrix.py` uses; INF lines from the
tracked template). This document is hand-written prose around
those numbers; the `.inc` block itself is never hand-edited.

## Current coverage (measured)

| Metric | Count |
|---|---:|
| PCI IDs in core (`in_core`) | 95 |
| PCI IDs in INF (`in_inf`) | 95 |
| Missing in INF | 0 |
| Extra in INF | 0 |
| Duplicate device IDs | 0 |

Equality here is admission-table parity between the INF and the
core product table; it does not by itself claim per-device tested
support. Only GA104 `10DE:2484` is display-modelled (see
`docs/INF_PACKAGING_REVIEW.md` F3).

The gap this tool was ticketed against (16/95 INF IDs, 79 missing)
was already closed in P4-2, which added the 79 missing entries to
the template. `gen_inf_pci_ids.py --check` now guards against
regression: it fails on any dropped INF ID, duplicate device ID,
core ID missing from the INF, or INF ID unknown to the core.

## Regenerating the proposed block

```text
python3 tools/gen_inf_pci_ids.py            # writes packaging/inf/generated/pci_ids.proposed.inc
python3 tools/gen_inf_pci_ids.py --check    # gate only, no write (scorecard check)
python3 tools/gen_inf_pci_ids.py --json     # {in_inf, in_core, missing_in_inf, extra_in_inf, ...}
```

The proposed block preserves the template's exact models section
(`[NvDriverModels.NTamd64.10.0...17763]`), install section
(`NvDriver_WDDM_Install`), existing model lines verbatim, and
`[Strings]` definitions; new IDs get keys/descriptions in the
same `%NV_..._DESC%` scheme (product names from
`src/nvidia/src/hardware.rs`, otherwise the neutral
`NVIDIA Graphics Device 10DE:xxxx`).

## Apply procedure (orchestrator, after Claude's current gate)

1. Wait until Claude's in-flight gate/build is committed; never
   apply mid-gate.
2. Regenerate: `python3 tools/gen_inf_pci_ids.py`
3. Review `packaging/inf/generated/pci_ids.proposed.inc` against
   the template (existing lines must be verbatim; only additions
   for genuinely missing IDs).
4. Merge the block's model lines and `[Strings]` entries into
   `packaging/inf/nvdriver_wddm.inf` (the tracked template stays
   untouched by the generator itself).
5. Re-verify: `python3 tools/check_inf_hygiene.py` (5/5),
   `python3 tools/audit_arch_matrix.py --json` (PCI 95/95),
   `python3 tools/gen_inf_pci_ids.py --check` (exit 0), and the
   full parity suite.

Until a future core/INF drift reopens a gap, step 4 is a no-op:
the proposed block equals the template's current ID set.
