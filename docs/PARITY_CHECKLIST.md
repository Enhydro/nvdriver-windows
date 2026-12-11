# Prioritized DDI Stub Burn-Down Checklist

Evidence tag: `[A]` static analysis only (heuristic classification from
`tools/audit_wddm_stubs.py`), derived strictly from
[`WDDM_STUB_INVENTORY.md`](WDDM_STUB_INVENTORY.md),
[`PARITY_AND_UNLOCKS.md`](PARITY_AND_UNLOCKS.md), and
[`REA_4DRIVER_PARITY_MATRIX.md`](REA_4DRIVER_PARITY_MATRIX.md).
No handler below is claimed runtime-verified `[V]`/`[H]` by this document.

## Scope

`docs/WDDM_STUB_INVENTORY.md` audits 90 `fn dxgk_ddi_*` handlers in
`kernel-wddm/src/dxgk.rs`: 56 `implemented`, and **34 non-implemented**
(21 `trivial_noop`, 10 `logging_or_partial`, 3 `not_supported`). This
checklist is the complete burn-down list for those 34, grouped by
subsystem with the inventory's exact `file:line` references.

| Subsystem | trivial_noop | logging_or_partial | not_supported | Total |
|---|---:|---:|---:|---:|
| Display/VidPn | 12 | 4 | 1 | 17 |
| Present/Flip/MPO | 1 | 1 | 0 | 2 |
| Paging/VidMm | 3 | 2 | 1 | 6 |
| Scheduling/Power/Reset | 4 | 3 | 1 | 8 |
| Telemetry/Other | 1 | 0 | 0 | 1 |
| **Total** | **21** | **10** | **3** | **34** |

## Priorities

- **P0 — display bring-up.** `PARITY_AND_UNLOCKS.md` records WDDM display
  DDIs live-started but live monitor scanout still pending (Wave 17);
  P0 is the monitor-creation / initial-modeset path.
- **P1 — full desktop / power / TDR parity.** Present and paging core,
  plus reset/fence/interrupt/power handlers needed beyond first light.
- **P2 — optional / legacy.** Legacy pointer/palette/analog paths,
  swizzling ranges, debug-info collection, and the legacy IO dispatch.

| Priority | Count |
|---|---:|
| P0 | 6 |
| P1 | 19 |
| P2 | 9 |
| **Total** | **34** |

Burn-down note wording follows the inventory classification only:
`trivial_noop` = SUCCESS/empty with no meaningful work,
`logging_or_partial` = logs or returns a stub value only,
`not_supported` = returns `NOT_SUPPORTED` with no substantive work.
Done = real handler implementation, then re-audit with
`tools/audit_wddm_stubs.py` until the handler classifies `implemented`.

## Display/VidPn (17)

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_query_child_relations` | `kernel-wddm/src/dxgk.rs:2129` | logging_or_partial | P0 | Connector enumeration on the monitor-creation path is log-only. |
| `dxgk_ddi_update_active_vid_pn_present_path` | `kernel-wddm/src/dxgk.rs:2355` | trivial_noop | P0 | Null-check + SUCCESS only on the active VidPn path update. |
| `dxgk_ddi_system_display_enable` | `kernel-wddm/src/dxgk.rs:5087` | not_supported | P0 | System-display enable returns `NOT_SUPPORTED`. |
| `dxgk_ddi_system_display_write` | `kernel-wddm/src/dxgk.rs:5098` | trivial_noop | P0 | Empty body; system-display writes are dropped. |
| `dxgk_ddi_query_connection_change` | `kernel-wddm/src/dxgk.rs:5327` | logging_or_partial | P0 | Connection-change query is log/stub only. |
| `dxgk_ddi_update_monitor_link_info` | `kernel-wddm/src/dxgk.rs:5374` | logging_or_partial | P0 | Monitor link-info update is log-only on the monitor-creation path. |
| `dxgk_ddi_query_vid_pn_hw_capability` | `kernel-wddm/src/dxgk.rs:5065` | logging_or_partial | P1 | VidPn hardware-capability query is log-only. |
| `dxgk_ddi_recommend_vid_pn_topology` | `kernel-wddm/src/dxgk.rs:5054` | trivial_noop | P1 | Topology recommendation returns SUCCESS with no work. |
| `dxgk_ddi_set_target_gamma` | `kernel-wddm/src/dxgk.rs:5294` | trivial_noop | P1 | Gamma programming is a no-op. |
| `dxgk_ddi_set_target_content_type` | `kernel-wddm/src/dxgk.rs:5298` | trivial_noop | P1 | Content-type programming is a no-op. |
| `dxgk_ddi_set_target_adjusted_colorimetry` | `kernel-wddm/src/dxgk.rs:5312` | trivial_noop | P1 | Adjusted colorimetry programming is a no-op. |
| `dxgk_ddi_display_detect_control` | `kernel-wddm/src/dxgk.rs:5320` | trivial_noop | P1 | Display detect control is a no-op. |
| `dxgk_ddi_set_palette` | `kernel-wddm/src/dxgk.rs:5025` | trivial_noop | P2 | Legacy palette programming is a no-op. |
| `dxgk_ddi_set_pointer_position` | `kernel-wddm/src/dxgk.rs:5029` | trivial_noop | P2 | Legacy pointer positioning is a no-op. |
| `dxgk_ddi_set_pointer_shape` | `kernel-wddm/src/dxgk.rs:5036` | trivial_noop | P2 | Legacy pointer shape is a no-op. |
| `dxgk_ddi_set_target_analog_copy_protection` | `kernel-wddm/src/dxgk.rs:5305` | trivial_noop | P2 | Analog copy protection (legacy) is a no-op. |
| `dxgk_ddi_exchange_pre_start_info` | `kernel-wddm/src/dxgk.rs:5339` | trivial_noop | P2 | Pre-start info exchange is a no-op. |

The REA matrix records Display/VidPn/MPO3 subsystem support as
implemented + unit tested at core level `[V]` (`REA_4DRIVER_PARITY_MATRIX.md`
§2); the rows above are the residual DDI-level stubs under that core.
Multi-plane overlay present paths (`..._mpo3`) already classify
`implemented` in the inventory and are not on this list.

## Present/Flip/MPO (2)

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_render` | `kernel-wddm/src/dxgk.rs:3265` | logging_or_partial | P1 | Render entry is log-only; completion of the present path. |
| `dxgk_ddi_present_to_hw_queue` | `kernel-wddm/src/dxgk.rs:3304` | trivial_noop | P1 | Null-check + SUCCESS; hardware-queue present does no work. |

`dxgk_ddi_present` and the MPO3 source-address path classify
`implemented` in the inventory; these two rows are the remaining
present-path stubs.

## Paging/VidMm (6)

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_patch` | `kernel-wddm/src/dxgk.rs:5021` | trivial_noop | P1 | Patch (location-list) handling is a no-op. |
| `dxgk_ddi_open_allocation` | `kernel-wddm/src/dxgk.rs:3215` | logging_or_partial | P1 | Allocation-open handling is log/partial only. |
| `dxgk_ddi_get_root_page_table_size` | `kernel-wddm/src/dxgk.rs:3374` | logging_or_partial | P1 | Root page-table size is a stub-value computation only. |
| `dxgk_ddi_close_allocation` | `kernel-wddm/src/dxgk.rs:5061` | trivial_noop | P1 | Allocation close does no teardown work. |
| `dxgk_ddi_acquire_swizzling_range` | `kernel-wddm/src/dxgk.rs:5007` | not_supported | P2 | Swizzling-range acquire returns `NOT_SUPPORTED`. |
| `dxgk_ddi_release_swizzling_range` | `kernel-wddm/src/dxgk.rs:5014` | trivial_noop | P2 | Swizzling-range release is a no-op (pair of the acquire stub). |

## Scheduling/Power/Reset (8)

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_reset_device` | `kernel-wddm/src/dxgk.rs:2458` | trivial_noop | P1 | Empty body; device reset does no work (TDR-adjacent). |
| `dxgk_ddi_query_current_fence` | `kernel-wddm/src/dxgk.rs:5044` | trivial_noop | P1 | Returns a stub fence value only. |
| `dxgk_ddi_cancel_command` | `kernel-wddm/src/dxgk.rs:5109` | trivial_noop | P1 | Command cancel is a no-op. |
| `dxgk_ddi_set_stable_power_state` | `kernel-wddm/src/dxgk.rs:5369` | trivial_noop | P1 | Empty body; stable power state is not applied. |
| `dxgk_ddi_query_dependent_engine_group` | `kernel-wddm/src/dxgk.rs:2459` | logging_or_partial | P1 | Dependent-engine-group query is log/partial only. |
| `dxgk_ddi_query_engine_status` | `kernel-wddm/src/dxgk.rs:2472` | logging_or_partial | P1 | Engine-status query is log/partial only. |
| `dxgk_ddi_interrupt_routine` | `kernel-wddm/src/dxgk.rs:4933` | logging_or_partial | P1 | Interrupt routine only counts/logs and returns a stub value. |
| `dxgk_ddi_dispatch_io_request` | `kernel-wddm/src/dxgk.rs:2121` | not_supported | P2 | Legacy IO-request dispatch returns `NOT_SUPPORTED`. |

## Telemetry/Other (1)

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_collect_dbg_info` | `kernel-wddm/src/dxgk.rs:5040` | trivial_noop | P2 | Debug-info collection is a no-op. |

## Exit criteria

- [ ] All 6 P0 handlers re-audit as `implemented`; live monitor scanout
      evidence recorded separately per `PARITY_AND_UNLOCKS.md` waves.
- [ ] All 19 P1 handlers re-audit as `implemented` (full desktop /
      power / TDR parity at DDI level).
- [ ] P2 handlers implemented, or each remaining `not_supported` kept
      only with explicit REA evidence in the inventory.
- [ ] `tools/audit_wddm_stubs.py` regenerated inventory shows the
      non-implemented total trending 34 -> 0 with counts by class.

## Phase 1 UMD & Phase 3 Control Panel Readiness

Status tags are `[A]` (static audit) / `[V]` (offline tests) only;
nothing here claims a live UMD build or VM display verification.

- **CPL ABI coverage `[A]`** (`docs/CPL_ABI_COVERAGE.md`): 9/41 `KMD_*`
  escapes fully covered (codec + kernel + CPL invoke), 12/41 with codec
  evidence, 41/41 kernel-handled. `KMD_GET_PCI_LOCATION` and
  `KMD_QUERY_NVENC_CAPS` reached full coverage in P3-3
  (`KmdPciLocation` / `KmdNvencCaps` codecs + CPL queries);
  `KMD_CUDA_GET_P2P_CAPS` still awaits its CPL query
  (`codec_missing=29`, `cpl_missing=32` mechanically).
- **UMD tooling `[V]`**: `tools/build_umd.ps1` (remote Windows build of
  `umd/nvdriver-umd` → `nvdriver_umd64.dll`),
  `tools/check_umd_module.py` (PE32+ DLL gate: `OpenAdapter10_2`
  export, ASLR/NX hardening, zero proprietary imports),
  `tools/stage_umd_inf.py` + `package_driver.ps1 -IncludeUmd`
  (staged-INF rewrite passes `check_inf_hygiene.py` 5/5 with the UMD
  allowlisted), and `tools/vfio/build-umd-and-cpl.sh`
  (sync + remote build on `vm-debugger` only) are in place and covered
  by the offline parity suite.
- **Pending, honestly**: a live `nvdriver_umd64.dll` build on
  `vm-debugger` and any VM-run verification (DWM/`D3D11CreateDevice`
  outcome, present/scanout behavior) have **not** happened yet —
  tooling readiness is not runtime evidence. The 34-stub DDI
  burn-down above remains the KMD-side prerequisite list.
