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
