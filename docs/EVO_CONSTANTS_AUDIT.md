# EVO Constants Audit

Static cross-check by `tools/audit_evo_constants.py` against the open reference headers. Evidence tag: `[A]` static mechanical audit. Regenerate with: `python3 tools/audit_evo_constants.py --write-doc docs/EVO_CONSTANTS_AUDIT.md`.

Result: **PASS** — checked=15 matches=11 mismatches=0 unresolved=4

## Mismatches

None — no real mismatches found.

## Matches

| Macro | Scan site | Value | Header site |
|---|---|---|---|
| `NVCA7E_SET_SURFACE_ADDRESS_HI_ISO` | `src/nvidia/src/gpu/display/evo_window.rs:53` | 1624 | `class/clca7e.h:863` |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO` | `src/nvidia/src/gpu/display/evo_window.rs:54` | 1648 | `class/clca7e.h:865` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1467` | 3329228800 | `class/clc670.h:34` |
| `NVC67D_CORE_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1534` | 50813 | `class/clc67d.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1535` | 3329228800 | `class/clc670.h:34` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1607` | 50814 | `class/clc67e.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1608` | 3329228800 | `class/clc670.h:34` |
| `NVC67D_CORE_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1710` | 50813 | `class/clc67d.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1744` | 3329228800 | `class/clc670.h:34` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1806` | 50814 | `class/clc67e.h:32` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2074` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |

## Unresolved

| Macro | Scan site | Note |
|---|---|---|
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_ADDRESS_LO` | `src/nvidia/src/gpu/display/evo_window.rs:65` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET` | `src/nvidia/src/gpu/display/evo_window.rs:68` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET_PHYSICAL_PCI_COHERENT` | `src/nvidia/src/gpu/display/scanout_plan.rs:178` | no unambiguous paired const decl after source comment |
| `NV_USABLE_FB_SIZE_IN_MB` | `kernel-wddm/src/gsp_session.rs:58` | macro not found in searched headers |
