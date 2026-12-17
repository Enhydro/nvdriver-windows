# Display wiring map — Phase A offline stores (WI-0..WI-11)

**[A][V]** Wiring map for the Phase A slices of
`/home/pepe/.t3/orders/reports/impl-spec-display.md` (commits C1–C15 on
`wt/impl30-display`). This is a store-only, caps-neutral landing: every code
path below is host-tested (`[V]` offline) or static-pinned (`[A]`), and no
hardware programming slice has landed. Caps for HDR/VRR/DSC/MPO/gamma remain
zero; `[VM]`/`[H]` evidence is **not** claimed anywhere. All unknown contracts
fail closed with OPEN questions recorded in §4.

## 1. Landed substrate consumed (no re-implementation)

| Model | Branch tip | Consumed by |
|---|---|---|
| `custom_timing_model.rs` | `impl21-timing` `c1bec30a` | WI-2 custom validation/merge entry |
| `vrr_range_model.rs` | `impl21-timing` `c1bec30a` | WI-4 VRR sink range store |
| `dsc_model.rs` + `scaler_model.rs` | `impl22-dsc` `8cc75852` | WI-5 advisory matrix column, WI-6 viewport mapping |
| `hdr_static_model.rs` + `advanced_color_model.rs` | `impl23-hdr` `e69948c5` | WI-3 sink HDR facts + `hdr10_output_allowed` |
| `child_model.rs` hotplug FSM, `gamma_csc_model.rs` | `impl25-hotplug` `3fb9756e` | WI-7 FSM wiring, WI-8 gamma/CSC store |
| `edid.rs` `validated_blocks_for_extent`, `hdmi_audio_model.rs` ELD clamp | `impl15-pins` `d5bc483c` | WI-1/WI-11 (landed substrate + WI-11 completion) |

Pre-existing seats composed unchanged: `edid::{validate_edid, validated_extent,
copy_validated_edid}`, `mode_list::{build_from_edid_blocks, mode_from_dtd}`,
`modeset_matrix_model` feasibility, `mpo_model` validators,
`dp_link_model` available/required bandwidth.

## 2. Per-WI store map (C1–C15)

| WI / C | Branch/label | Files touched | Store/seat behavior (Phase A) | Host tests |
|---|---|---|---|---|
| WI-0 / C1 | `impl-disp0-honesty` | `kernel-wddm/src/dxgk.rs` | `SetTargetGamma` / `SetTargetAdjustedColorimetry`: null guard `INVALID_PARAMETER`; well-formed `NOT_SUPPORTED` + `KdNoGam`/`KdNoCol` counter. Analog/content-type untouched (CONTENT OPEN-1/2). | `display_wiring_pins::wi0_*` source pins |
| WI-1 / C2 | `impl-disp-wi1-helper` | `src/nvidia/tests/fuzz_edid_cta_modes.rs` | `validated_blocks_for_extent` already landed from impl15; fuzz/property pins blocks×128 == extent and >u8 `TooManyBlocks` agree. | `fuzz_edid_cta_modes` |
| WI-1 / C3 | `impl-disp1-edid-retention` | `kernel-wddm/src/display_state.rs`, `lib.rs`, `dxgk.rs`, `docs/EDID_DESCRIPTOR_MODELIST_DESIGN.md` | `DisplayState.edid_retained`: fixed 384 B / 3 blocks (OPEN-Q1), prepared outside lock, atomic publish under `state_lock`; StartDevice reset+publish from validated GSP EDID; `QueryDeviceDescriptor` serves `child_model::query_descriptor` slices from retention with bounds-checked `get()` and `DescriptorExhausted` -> `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`; synthetic single-block fallback byte-identical. | `display_wiring_pins::wi1_*` golden + pins |
| WI-1b / C4 | `impl-disp1b-gspcache` | `gsp_session.rs`, `gsp_session/ampere.rs`, `edid.rs`, `display_state.rs` | `GspRuntimeSession.edid` widened `[u8; 384]`; `ampere_log_edid` copies only RPC-returned `sz` bytes through `copy_validated_edid` (whole-buffer validation, zero-filled failure destination, >3-block refusal). | `edid::tests::copy_validated_edid_*`, pins |
| WI-11 / C5 | `impl-disp11-audio-honesty` | `hdmi_audio_model.rs`, `tests.rs`, `fuzz_models.rs`, `docs/CONTENT_PROTECTION_SPEC.md` | `EldInputs::for_kmd` + encode-entry clamp force ELD header byte 3 bit 3 clear for raw and KMD inputs (rule E1); InfoFrame checksum/VIC/length tests; DRM sink gate consumes WI-3 `SinkHdrInfo`; SAD honesty (empty CTA audio => zero SADs); fuzz asserts HDCP bit always 0. | `hdmi_audio_model::tests::wi11_*`, `fuzz_models` |
| WI-3 / C6 | `impl-disp3-hdrstore` | `hdr_static_model.rs`, `tests.rs`, `display_state.rs` | `decode_edid_hdr_info_or_none` (all `Err` -> `SinkHdrInfo::NONE`), `hdr10_output_allowed` (HDR10-static AND BT.2020 AND 10/12 bpc AND Advanced-Color agreement); `sink_facts.hdr` published whole-struct per retained generation, cleared on start/disconnect. Caps stay zero; WI-0 refusal stands. | `hdr_static_model::tests::wi3_*`, pins |
| WI-4 / C7 | `impl-disp4-vrrstore` | `vrr_range_model.rs`, `display_state.rs` | `parse_vrr_range_or_none` maps `Ok(Some)` -> `Some`, `Ok(None)`/any `Err` (incl. disagreement) -> `None`; `sink_facts.vrr` whole-Option per generation, cleared on start/disconnect. No flip seat exists pre-G5 (no invented clamp wiring). | `vrr_range_model::tests::wi4_*`, pins |
| WI-5 / C8 | `impl-disp5-dscplan` | `dsc_model.rs`, `modeset_matrix_model.rs`, `display_state.rs` | `ModeFeasibility.dsc: Option<DscVerdict>` advisory column via `dsc_verdict_for_mode` -> `plan_dsc`; `feasibility_matrix` defaults to `UNSUPPORTED_DSC_CAPS` (golden diff: no base feasibility change; verdicts only `UncompressedFits`/`Infeasible(UnsupportedBySink)`); `feasibility_matrix_with_dsc` never flips base `feasible()`. `SinkFacts.dsc_caps_invalid_or_absent = true` latch. | `modeset_matrix_model::tests::wi5_*`, pins |
| WI-2 / C9 | `impl-disp2-recommend` | `modeset_matrix_model.rs`, `mode_list.rs`, `display_state.rs`, `dxgk/kmdod/vidpn.rs`, `dxgk.rs` | `collect_edid_supplemental_modes`: DTD-backed base/CTA modes gated on base matrix column (DSC never offers by itself), truthful h_total/v_total, deduped; `recommend_monitor_modes` snapshots retention under lock, preserves synthetic 1280x800 fallback byte-for-byte when no validated source, merges empty custom store (`add_custom_timing_entry` -> landed `add_custom_timing`/`validate_custom_timing`, cap 64), serializes outside lock from a pool buffer. | `display_wiring_pins::wi2_*`, landed custom-timing oracle |
| WI-6 / C10 | `impl-disp6-scaler` | `vidpn_model.rs`, `display_state.rs` | `plan_scaling_viewport`: Stretched/Centered pass-through; Identity only when source==target else `SourceExceedsTarget`; `Uninitialized`/unambiguous-integer (OPEN-Q9) -> `AspectFit` with `integer_factor: None`. `viewport_plan` store cleared on start/gen bump/disconnect. No scaler taps/MMIO constants. | `display_wiring_pins::wi6_*`, `scaler_model` landed tests |
| WI-7 / C11 | `impl-disp7-hotplug` | `display_state.rs`, `dxgk.rs` | `DisplayState.hotplug: HotplugFsm` constructed `AlwaysConnected`; generation encoded 1-based into `edid_retained.generation` (nonzero invariant); publish calls `accept_edid(stamp)` fail-closed; QDD source validates `validate_edid_stamp` (stale => no source); stable disconnect clears retention/facts/plans. QueryChildStatus derives head-0 from `connector_input` (debounce -> last stable); DisplayDetectControl keeps the liverun1-accepted poll verdict and feeds a PASSIVE AlwaysConnected `observe(LevelHigh)` tick (`KdHpdFs` on error); QueryChildRelations output unchanged. Caps unchanged. | `display_wiring_pins::wi7_*`, `child_model` landed tests |
| WI-8 / C12 | `impl-disp8-gamma` | `gamma_csc_model.rs`, `tests.rs`, `display_state.rs` | Validated plan helpers (`generate_*_lut_plan`) each run `validate_lut` monotonicity; `GammaPlan` fixed `[u16; 1024*3]` (OPEN-Q8 shape refusal), preset-only CSC via `generate_csc_preset`, `plan_gamma_store` validate-all-then-publish clear to `None`. OPEN-Q7 ruling: PQ (f32) generation refused in KMD (`PqRefusedOpenQ7`); identity/range integer helpers kernel-callable. Cleared on start/gen bump/disconnect. | `gamma_csc_model::tests::wi8_*`, pins |
| WI-9 / C13 | `impl-disp9-commit-seat` | `vidpn_model.rs`, `display_state.rs`, `dxgk.rs` | `plan_commit_viewport` (powered-off/missing-target/error -> `None`) + `commit_stores_for_mode` clears viewport/gamma then plans viewport from (source mode, retained-EDID target native) with `Scaling::Uninitialized` AspectFit fallback (`KdNoInt` log); invoked in `CommitVidPn` under the single existing `state_lock` hold after F-A7 flush and before the gate_allows arm block (stores update on deny; powered-off skips planning; gamma clears with no invented request; no FP inside hold). | `display_wiring_pins::wi9_*`, `gate5_review` pins green |
| WI-10 / C14 | `impl-disp10-mst-audit` | `docs/MST_TOPOLOGY_MODEL.md`, `mst_topology_model.rs` header, `src/nvidia/tests/mst_audit_pins.rs` | Pinning table assigns `UNVERIFIED-RETAIN-CORE-ONLY` to every numeric request ID/layout/CRC/PBN/VCPI item; model comments only (no wire/numeric changes); guard pins zero MST sideband symbols in kernel and the existing log-only `Rad::direct` decision in QueryChildRelations. | `mst_audit_pins` |
| Docs / C15 | `doc: DISPLAY_WIRING map` | this file, `AGENTS.md`, generated docs | Wiring map + generated docs regenerated only via their tools (MODEL_WIRING_AUDIT + freshness-registered audits); no hand edits. | `audit_generated_docs_fresh.py` |

## 3. Cross-cutting invariants

- **Locking/IRQL:** every `DisplayState` read/write is under the adapter
  `state_lock` (brief DISPATCH hold, fixed-size copies/pure integer math only);
  EDID parse/validation and mode-set callbacks run outside the lock at
  PASSIVE_LEVEL. No allocation, RPC, wait, or FP inside any hold.
- **Fail-closed stores:** whole-struct/Option assignment under lock; any pure
  decoder/planner `Err` maps to deny-all (`NONE`/`None`/empty); failed publish
  leaves the previous retention triple untouched; new generations clear
  viewport/gamma plans.
- **Honesty refusals:** gamma/colorimetry DDIs return `NOT_SUPPORTED` for
  well-formed calls (C1) and remain pinned through C12/C13.
- **Caps:** no display caps bit changed in Phase A (string pins in
  `display_wiring_pins` + existing caps-zero tests).
- **New klog tags:** `KdNoGam`, `KdNoCol` (WI-0), `KdHpdFs` (WI-7 FSM errors),
  `KdNoInt` (WI-9 integer/AspectFit fallback); generated klog docs refreshed
  via `audit_klog_tags.py` / `audit_klog_budget.py`.
- **Stack frames:** pool-backed LUT/GammaPlan and recommendation buffer;
  handler locals stay under the 1 KiB audit (0 findings).
- **dxgk.rs extraction:** mechanical store helpers (WI-1 descriptor serving /
  GSP retention publish, WI-7 AlwaysConnected poll tick, WI-9 commit store
  hook) live in `kernel-wddm/src/dxgk/display_hooks.rs`; `dxgk.rs` keeps only
  the registered DDI handler bodies/signatures and one-line calls. Final
  model tips (`impl21-timing` split, `impl22-dsc` split, `impl23-hdr` docs,
  `impl25-hotplug` split, `impl15-pins` test split) are merged; helper
  functions/tests were re-homed into the new module layout without behavior
  changes.

## 4. OPEN questions / recorded interpretations

| ID | Status in Phase A |
|---|---|
| OQ-4 | Recorded in C1; return domain re-pinned in Phase C (WI-3P/WI-8P). Current fail-closed `NOT_SUPPORTED`. |
| OPEN-Q1 | 384 B / 3-block retention cap enforced; >3-block EDID refused (no truncation); growth needs whole-block re-audit. |
| OPEN-Q2 | DisplayID blocks retained/validated but no modes parsed; recommendation offers DTD-backed modes only, otherwise zero supplemental (fail-closed). |
| OPEN-Q3 | Custom timing ingestion surface remains empty; `add_custom_timing_entry` exists only for tests/internals calling landed validation. |
| OPEN-Q4 | DisplayID-only/DTD-less sinks offer zero supplemental modes (never guessed). |
| OPEN-Q5 | Head 0 / `0x100` only; per-connector generalization deferred. |
| OPEN-Q6 | `DescriptorExhausted` NTSTATUS keeps in-tree `0xC01D0008` mapping. |
| OPEN-Q7 | Answered fail-closed in C12: PQ f32 generation refused in KMD (`PqRefusedOpenQ7`); core plan helper host-tested; identity/range integer generation only. |
| OPEN-Q8 | Gamma buffer shape-check refusal at `[u16; 1024*3]` (max 3 interleaved channels); caps claim zero. |
| OPEN-Q9 | `Scaling` numerics still UNVERIFIED: requested scaling decoded as `Scaling::Uninitialized` -> `AspectFit`, `integer_factor: None`, `KdNoInt` log; no scaler taps. |
| OPEN-Q10 | EDID-sourced VRR only; DPCD Adaptive-Sync/DSC caps field semantics remain UNVERIFIED; DSC column advisory. |
| — | **Spec-vs-code deviation:** the spec table said DisplayDetectControl polls refuse while AlwaysConnected, but the landed code/model accept polls (liverun1 CM_PROB_FAILED_POST_START correction). WI-7 deliberately preserves the byte-identical accepted-poll behavior; only FSM `observe(LevelHigh)` was added. |
| — | **Implementation note:** `DisplayState.custom_totals: [(u32,u32); MAX_MODES]` stores the validated custom raster totals parallel to `custom_modes` indices so supplemental signal serialization stays truthful (no guessed blanking). |
| — | **Implementation note:** `D3DKMDT_MONITOR_MODE_PREFERENCE` non-preferred value `2` is written for non-preferred supplemental modes (value `1` was pre-existing). Per Microsoft Learn, `D3DKMDT_MP_UNINITIALIZED = 0`, `D3DKMDT_MP_PREFERRED = 1`, and `D3DKMDT_MP_NOTPREFERRED = 2` ([Microsoft Learn: _D3DKMDT_MODE_PREFERENCE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-_d3dkmdt_mode_preference)). |
| — | **Evidence:** all new tests are `[V]` offline host tests/source pins; `[VM]`/`[H]` remain unclaimed until a disposable VFIO VM run exercises the display-port walk (Phase B). |

## 5. Generated docs refresh

Generated docs (`MODEL_WIRING_AUDIT.md`, `DISPLAY_DDI_AUDIT.md`,
`KLOG_TAGS.md`, `KLOG_BUDGET.md`, stack/IRQL/unsafe/blocking/coverage audits,
etc.) were regenerated only via their `tools/*.py` generators in C15; the
baselines remain shrink-only and unchanged. `HANDOFF.md` was not modified in
this worktree.
