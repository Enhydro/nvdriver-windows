# Mode-change matrix model (gate 6c)

**[A]** Static analysis from open sources; **[V]** offline tests in `src/nvidia/src/gpu/display/modeset_matrix_model.rs`. No VM/hardware execution. Pure `#![no_std]`/`forbid(unsafe_code)` model: given EDID detailed timings, it decides per-mode feasibility on DP links, computes DP stream parameters, derives EVO raster timings, and plans mode A -> B transitions on an already-trained link.

## Feasibility contract

**[A]** Oracles restated from the DP/EDID contracts, not from the implementation: payload need = `pixel_clock × bpp` (VESA DP: active-region bits must fit the link); DP1.x capacity = `raw_rate × lanes × 4/5` (8b/10b coding, `dp_link_model::available_mbps`). Enhanced framing does not change payload capacity; it changes blanking-symbol counts inside the stream calculator. Matrix choices are HBR2/HBR3 × 1/2/4 lanes (ticket scope); RBR/HBR remain reachable via `choose_link` for retrain targets.

Pinned examples (24 bpp): 1080p60 needs 3564 Mbps (fits HBR2x1 at 4320); 1440p60 needs 5796 (HBR2x1 no, HBR2x2 yes); 4K60 needs 14256 (HBR3x2 at 12960 no; HBR2x4 at 17280 and HBR3x4 at 25920 yes); 720p60/1080p50/1080p30/1280x800 all fit HBR2x1. Interlaced DTDs are `InfeasibleReason::Interlaced`, never silently accepted.

## Stream parameters and raster

**[A]** Stream parameters come from the nouveau port in `dp_stream_params::compute_dp_stream_watermark` at nouveau symbol-rate units (`dp1_symbol_rate_hz`, Z2): 1080p60 HBR2x1 = watermark 20, hBlankSym 947, vBlankSym 6796. Raster timing follows the `evo_core::raster_axis` convention (`nvkms-evo.c:6081-6115`): sync_end = sync−1, blank_end = blank−front−1, blank_start = active+blank−front−1; 1080p60 gives (43, 191, 2111) with totals 2200×1125 — the same golden values the first-modeset builder uses.

## Transitions (trained link)

**[A]** `plan_transition` chooses reuse vs retrain: if the target fits the currently trained link, reuse (blank via GCP AVMute, DP_CONFIG_STREAM, AVI, unblank — no DP_CTRL); otherwise retrain at the minimal sufficient link from `choose_link` (Gate5a bracket: NOTIFY_LT, DP_CTRL, NOTIFY_LT end) inside the same blank/unblank envelope. **[V]** 720p60 on HBR2x1 -> 4K60 retrains at HBR2x4; 1080p60 on HBR3x4 -> 720p60 reuses. Failure at every step is covered by a property test: for every completed-prefix length, `gate5_rm_sequence_model::rollback_plan` returns exactly the reverse-order mapped undo kinds (GCP/AVI -> packet disable, NOTIFY_LT start -> end, DP_CTRL -> disable-link-config, CONFIG_STREAM -> disable-override). Malformed EDID/zero timings fail closed (`InvalidTiming`/`TargetInfeasible`); a 500-case LCG fuzz over EDID bytes and DTD fields never panics.

## UNVERIFIED / open questions

- EVO head reprogramming for the new raster (Core/Window method-diff at gate 6b/6c) is owned by `evo_method_stream`/`first_modeset_model`; this model only derives the `RasterTiming` those builders consume. UNVERIFIED against a live mode change.
- `choose_link` minimality (fewest lanes, then lowest rate) may not match stock Windows DD's link policy; the retrain target choice is a model policy, not a stock transcript. UNVERIFIED.
- DSC-compressed modes (needs >24bpp payload math with DSC factor != 1) are out of scope; `bpp` is an input but the stream calculator runs DSC-off. UNVERIFIED.
- Live `[VM]`/`[H]` execution: none performed; offline `[A]`/`[V]` only.

## Transition executor seam (G6-12)

`modeset_transition_executor` is the pure host-tested seam the KMD lead drives from `CommitVidPn`: `execute_transition(rm: &mut dyn RmLink, plan, gate, journal, train_type, fec, stop_after) -> ExecutionReport` with `ModesetOutcome::{Applied, RolledBack, Denied, Failed(StepKind)}`. Contract **[A]** (from the KMD wiring design): `hw_gate` deny-by-default first (Denied issues zero RM calls); write-ahead journal intent before each mapped forward step; per-step budgets via `step_budget` (hung ⇒ failure path, never blind retry); DP_CTRL handled by the `TrainState` loop (retryTimeMs/fallback ladder); any failure/hang/stop rolls back the completed prefix via `rollback_plan` — all-undo-ok ⇒ `RolledBack` (sealed leaked), else `Failed(step)` (sealed held). Retrain scenario rehearsal (720p HBR2x1 -> 4K60 at HBR2x4 minimum, failure injected at every step, stop mid-transition after training) lives in `src/nvidia/tests/gate5_executor_rehearsal.rs` against a scripted DPCD sink that tracks current mode/link state: after every rollback the sink reads the previous mode, SOR assignment is retained (no unassign control exists — a holding, not a leak), and RM ledgers show exactly-once issuance per phase. UNVERIFIED: KMD `RmLink` impl timing source (train attempt elapsed is measured by the KMD, seam budgets it at the 300 ms rehearsal nominal); StopDevice/TDR interlock with the shared stop budget is the KMD lead's wiring step.

## Multi-block EDID compatibility (GLM `86164477`, Pi-2 check)

**[A]** GLM's multi-block builder (`mode_list::build_from_edid_blocks`, `edid::validated_extent`, branch `wt/glm-edid-cta` `86164477`) validates the whole blob first (extension count at base byte 126, per-block checksum), builds base modes first with the first base DTD preferred, then merges each CTA extension in order through the deduplicating `push` (64-mode cap); DisplayID and unknown extensions contribute no modes; any invalid block fails the whole build with no partial list.

**[V]** Offline compatibility tests live in `src/nvidia/tests/edid_multiblock_compat.rs` (hand-built blobs: base-only, CTA VIC 97/4K60, CTA DTD 1440p144, HDMI-VSDB-only block, DisplayID + second CTA, corrupt/truncated blobs). Every case asserts the preferred mode and the first-modeset pick (exact progressive 1920x1080@60, displayId `0x800`) are byte-identical to the base-only list, including pixel clock 148500 kHz and `ModeSource::Dtd`.

**[A]** The matrix consumes detailed timings, not VIC identifiers: `modes_from_edid` takes a base block plus at most one CTA block, so a multi-block caller collects DTDs per block (base first, then each CTA's DTDs) before `modes_from_dtds`/`feasibility_matrix`. VIC-only modes (e.g. VIC 97 4K60) carry no blanking/sync totals and therefore stay mode-list-only; they must not be synthesized into matrix entries.

**[V]** Feasibility of the DTD-carried modes matches the restated payload oracle: 1080p60 (3564 Mbps) is feasible at HBR2x1; a CTA-DTD 2560x1440@144 (14100 Mbps) is `InsufficientBandwidth` on HBR3x2 (12960) and feasible on HBR2x4 (17280) with stream+raster present; a synthetic 4K60 DTD at the VIC-table clock (14256 Mbps) is feasible on HBR3x4 and infeasible on HBR3x2.

**[A]** Nothing mutating is reachable from the parse/feasibility path: `build_from_edid_blocks`, `validated_extent`, `feasibility_matrix`, and `plan_transition` return plain data (a transition plan is step words, not execution).

**[V]** Executing such a plan through `modeset_transition_executor::execute_transition` under the default-deny `hw_gate` (no opt-in) returns `ModesetOutcome::Denied` with zero RM calls on a counting stub; the same plan under an allow gate applies. Any corrupt extension checksum, missing extension block, or truncated blob fails closed (`Err`, no partial mode list, no extent).

**[A]** Residual gap, unchanged by this check: `first_modeset_model` still builds its list from the base block only (`build_from_edid(base, None)`); switching it to `build_from_edid_blocks` is safe for the 1080p60 pick per the asserts above, but that switch itself is KMD-lane wiring, not done here. UNVERIFIED against live EDID/descriptor reads; offline `[A]`/`[V]` only.
