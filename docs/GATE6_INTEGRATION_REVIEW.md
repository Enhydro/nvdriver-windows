# Gate-6 integration review (flip chain ↔ vblank chain ↔ EVO streams)

**[A]** Static, read-only integration review of the in-flight gate-6 lane
work against current `main` (`897571a`). No lane tree was modified, no
code was built from lane trees, and nothing here is `[VM]` or `[H]`
evidence. Rerun this review whenever a lane lands new commits.

**[A]** Scope read (exact tips at review time):

| Lane | Branch / worktree | Tip | State vs `main` |
|---|---|---|---|
| G6-1 flip chain | `wt/g5-5-scanout-surface` | `769dad7` (commit `171e795`) | Committed ahead; `flip_chain_model.rs` + `fuzz_flip_chain.rs` not in `main` |
| G5-4/G6-11 vblank | `wt/g6-11-flip-fix` (worktree `wt-g5-4-vblank-irq`) | `f8f3582` + uncommitted | **Uncommitted** `kernel-wddm/src/vblank_chain.rs`, core `vblank_notify_model.rs` additions, `lib.rs` mod |
| Pi-K2 flip completion | `wt/pik2-vblank` | `c6a42c3` + uncommitted | **Uncommitted** `flip_completion_model.rs` + `FLIP_COMPLETION_CONTRACT.md` |
| Pi-K1 input readbacks | `wt/pik1-readbacks` | `c6a42c3` + uncommitted | **Uncommitted** `gate5_inputs.rs`, `gate5_aux_read.rs`; no flip/vblank seam overlap |
| G5-2 EVO flip stream | `wt/g5-2-evo-methods` | `ec2b497` + uncommitted | Committed `77b9004` (`RuntimeRequest`) **already in `main`**; uncommitted `build_window_flip_stream` on base `76a55cb` |
| G5-1 ctxdma lifecycle | `wt/g5-1-evo-alloc` | `76a55cb` + uncommitted | **Uncommitted** `Gate6Lifecycle` block appended to `evo_ctxdma_model.rs` |
| G6-4 modeset matrix | `wt/g5-3-sor-dp-rm` | `5b71ca4` | Committed ahead; `modeset_matrix_model.rs` not in `main` |
| G5-6b rollback align | `wt/g5-6b-align` | `6d7dfb9` | Committed ahead; rollback order changed |
| G6-5 ladder tooling | `wt/g6-5-stage6` | `b33ee83` | Committed ahead (tools/docs only, no Rust seam) |
| G-ACC-2 acceptance | `wt/g-acc-2` | `224ab01` | Duplicate of `main` `5543adb`; no unique content |

**[A]** Already in `main` and consumed below as ground truth:
`present_model` (`Presenter`, `FlipRequest{present_id,…}`, `PresentOp`),
`vblank_notify_model::VblankNotifyChain` (`hardware_vblank`,
`hardware_vblank_latched`, `hardware_vblank_proven`, `NotifyOp`,
`ChainError`), `scanout_backing::validate_scanout_layout`,
`scanout_plan`/`ScanoutSession`/`ScanoutPower` (in `present_model.rs`),
`evo_window` legacy encoders, `evo_update_sequence`, `evo_core::RasterTiming`,
`irq_demux_model::IrqWorkEvent::DisplayHeadVblank` + `to_vblank_head`.

## What already composes (keep)

- **[A]** `flip_chain_model` consumes, without duplicating,
  `present_model::program_iso_params`/`PresentFormat`,
  `scanout_backing::validate_scanout_layout`, and
  `irq_demux_model::IrqWorkEvent::to_vblank_head` for provenance.
- **[A]** Pi-K2 `flip_completion_model` keeps kernel truth in
  `VblankNotifyChain` (`hardware_vblank_proven`) and adds only OS-wait
  bookkeeping; its `NotifyOp::NotifyInterrupt { .. }` match survives the
  G5-4 `ts` field addition.
- **[A]** G5-4 kernel `vblank_chain::claim_vblank_atomic` is lock-free at
  DIRQL (atomics only); `drain_to_notify` runs under `state_lock` at DPC;
  emit re-checks head AWAKE inside the DIRQL synchronize callback. This
  split matches the ISR lock-free constraint.
- **[A]** G6-4 `modeset_matrix_model` delegates mode-transition rollback to
  `gate5_rm_sequence_model::rollback_plan` instead of re-deriving undo.
- **[A]** No lane introduces a software timer completion source: flip-chain
  successes require `HardwareVblank`, Pi-K2 `SoftwareTimerTick` is a
  structural no-op, kernel claim requires decoded PDISP bits. The R1
  honesty rule is consistently applied.

## Ranked mismatches (fix + owner)

### M1 — BLOCKER: two completion authorities with different evidence bars

**[A]** `flip_chain_model::on_hardware_vblank` latches flips after calling
the **unproven** `VblankNotifyChain::hardware_vblank(head)` — no EVO UPDATE
notifier proof, no latched-address check. Pi-K2 and the kernel
`vblank_chain` require `hardware_vblank_proven_ts` (notifier `Finished` +
address match + retrace anchor) before any completion. Wiring both gives
two different answers to "did this flip complete", and the flip-chain path
can complete flips the proven path would shed (`AddressMismatch`,
`UpdateNotComplete`).

- **Fix:** flip chain must consume the proven entry point (carry
  `hw_address` + notifier class/words on `HardwareVblank`), or be retired
  in favour of the Pi-K2 model composed over the single kernel chain.
  Exactly one module may retire flips.
- **Owner:** G6-1 (`flip_chain_model`) + Pi-K2; KMD lead arbitrates.

### M2 — BLOCKER: three owners of `VblankNotifyChain` state

**[A]** `FlipChain` owns an internal `VblankNotifyChain`; Pi-K2
`FlipCompletionModel` owns one; kernel `VblankChainState` owns one. Armed
head, running flags, storm counters, and vblank counts would diverge the
moment more than one is wired.

- **Fix:** single owner in kernel adapter state; pure models take the
  chain (or its proven-retrace result) as a borrowed/stepped input, never
  construct their own in production wiring.
- **Owner:** KMD lead (owns `dxgk.rs`/`vblank_chain.rs` adoption seats).

### M3 — BLOCKER: timestamp units collide under one `u64` name

**[A]** Four different time bases share `u64` fields named `ts`/`tick`:

| Field | Actual unit | Source |
|---|---|---|
| kernel proven-path `ts` | QPC counts (`qpc_now()`) | `vblank_chain.rs` drain |
| `flip_chain_model::HardwareVblank.ts` / `scanline_at(now_ts)` | **assumed ns** (`frame_period_ns()`) | `flip_chain_model.rs` |
| `present_model::Presenter.tick` | vblank count (increments per retrace) | `present_model.rs` |
| Pi-K2 `held_ms` / `TDR_DELAY_MS` | milliseconds | `flip_completion_model.rs` |
| G5-4 chain `scanline_at(now_ts, frame_period_ns)` | ns (parameter named so) | uncommitted core diff |

**[A]** Passing QPC counts into `flip_chain_model::scanline_at` (or ns into
the kernel `note_frame_period_qpc` anchor) silently computes wrong raster
lines — no type error, wrong answer.

- **Fix:** unit-tagged fields (`ts_qpc`, `ts_ns`) or newtypes at minimum at
  the KMD seam; one documented conversion (`KeQueryPerformanceCounter`
  frequency) owned by the KMD; rename `scanline_at` overloads per model.
- **Owner:** G6-11 (kernel seam) + G6-1; KMD lead owns the conversion.

### M4 — HIGH: name collisions across `gpu::display`

**[A]** Same names, different types/semantics (all in one namespace once
merged):

- `FlipOutcome` — flip-chain emitted-outcome enum vs Pi-K2 per-flip
  verdict enum.
- `completed_fence()` — flip-chain last-emitted **token** vs chain
  last-retired **present id** (G5-4 uncommitted). Different fence spaces,
  one name; `DxgkDdiQueryCurrentFence` can report only one.
- `scanline_at` — three signatures (flip-chain `(now_ts)`, G5-4 chain
  `(now_ts, frame_period_ns)`, plus tick-based `scanline()`).
- `FlipCompletion` (flip-chain) vs `TrackedFlip` (Pi-K2) vs `FlipRequest`
  (present_model): three records for one queued flip.
- `INTERRUPT_CRTC_VSYNC = 3` defined in kernel `vblank_chain.rs`, Pi-K2
  core, and implicitly via `present_model::InterruptKind::wdk_type`;
  `VIDPN_TARGET_ID = 0x100` likewise in three places.

- **Fix:** rename per M1 decision (verdict enum → `FlipVerdict`; fence
  getters → `last_emitted_token` / `completed_present_id`); single const
  owner in core `vblank_notify_model`/`present_model`, kernel re-exports.
- **Owner:** G6-1, Pi-K2, G6-11.

### M5 — HIGH: token / present-id allocation has four owners

**[A]** Flip-chain allocates its own token ids (from 1, monotonic);
Pi-K2 allocates its own `present_id` (wrapping at `u64::MAX`);
`present_model::FlipRequest.present_id` is caller-supplied;
`SourceState.completed` stores present ids. Chain `completed_fence`
returns present-id space. If flip-chain tokens are fed as present ids (or
vice versa), `QueryCurrentFence` lies.

- **Fix:** one allocator (the presenter/KMD at `queue_flip` time); flip
  chain and Pi-K2 reference, never allocate, ids in production wiring.
- **Owner:** G6-1 + Pi-K2, KMD lead owns the seat.

### M6 — HIGH: three notify shapes for one `DxgkCbNotifyInterrupt`

**[A]** `present_model::PresentOp::NotifyVsync{target_id, address}`,
`vblank_notify_model::NotifyOp::NotifyInterrupt{kind, target_id, address,
ts}` (ts added by uncommitted G5-4), and `flip_chain_model::FlipOutcome::
NotifyVsync{ts}` (no target/address) are three encodings of the same
CRTC_VSYNC notify. Pi-K2 additionally counts `StepReport.notified`.

- **Fix:** canonical shape = chain `NotifyOp`; KMD emit reads only that.
  Flip-chain `NotifyVsync{ts}` outcome is deleted or derived from the
  chain plan, never emitted in parallel.
- **Owner:** KMD lead + G6-1.

### M7 — HIGH: "immediate flip" policy contradiction

**[A]** Three vocabularies, three policies: flip-chain
`SyncMode::Immediate` latches at *any* hardware event; G5-2
`PresentBeginMode::{NonTearing, Immediate}` encodes both at EVO level;
Pi-K2 **refuses** `flip_immediate` outright because only
`DXGK_FLIPCAPS` bit 1 (`FlipOnVSyncMmIo`) is advertised — no
`FlipImmediateMmIo`. All three can be compiled in simultaneously; only
the Pi-K2 refusal matches the advertised caps.

- **Fix:** single policy table keyed on advertised `DXGK_FLIPCAPS` bits;
  encoder capability (`Immediate`) stays unreachable until the cap is
  advertised and `[VM]`-verified. Flip-chain `Immediate` must be gated by
  the same table in KMD wiring.
- **Owner:** Pi-K2 (contract) + G6-1 + G5-2; KMD lead owns caps answer.

### M8 — HIGH: flip-chain → EVO flip stream seam is underspecified

**[A]** Flip-chain `ProgramFlip{token, buffer, address, segment,
pitch_bytes, format}` lacks everything G5-2 `build_window_flip_stream`
needs: ISO ctxdma handle, surface offset/bytes, `WindowStorage`
(pitch/block-linear), window index, present interval/begin mode, and the
`WindowSemaphoreRelease` value/dma. `iso_program_for(token, ctx_dma,
ctxdma_base)` returns offset/pitch payloads via
`program_iso_params`, but no lane owns the translation struct. Meanwhile
`main` still carries legacy `evo_window::encode_window_flip_pre_blackwell`/
`_blackwell` — a second encoder path for the same UPDATE.

- **Fix:** define the KMD-side translator (flip outcome + binding →
  `WindowFlipRequest`) once, in the KMD lead's wiring; mark legacy
  `evo_window` encoders as rehearsal-only or delete on G5-2 landing.
- **Owner:** KMD lead + G5-2 + G6-1.

### M9 — MEDIUM: queue-depth and caps disagreement

**[A]** `present_model::MAX_PENDING_FLIPS = 3` and
`query_hw_caps().max_queued_flips = 1`; flip-chain ring allows 2–4 buffers
and `MAX_PENDING_TOKENS = 4`; Pi-K2 tracks 4. A 4-deep DWM chain cannot be
represented by the presenter queue the flip chain ultimately retires
through, and the advertised cap (1) contradicts both models' design
point.

- **Fix:** align `MpoCaps.max_queued_flips`, presenter depth, and model
  ring size to one number derived from the DXGK caps contract; record the
  derivation (REA/WDDM doc) — do not just bump constants.
- **Owner:** present_model owner (core) + G6-1.

### M10 — MEDIUM: three timing representations, no conversion seam

**[A]** `evo_core::RasterTiming` (u16 fields, sync/blank ends),
`modeset_matrix_model::MatrixMode` + `raster_from_dtd`, and flip-chain
`FlipTiming` (u32 totals + pixel clock) describe the same raster;
`VblankNotifyChain::new(htotal, vtotal, vactive)` takes a third raw form.
`vactive` derivation differs per struct (RasterTiming carries
`v_blank_start`, not vactive directly). G6-4's matrix output cannot feed
flip-chain/vblank-chain construction without an unwritten conversion.

- **Fix:** one conversion (`RasterTiming` → chain triple + `FlipTiming`)
  placed in `modeset_matrix_model` or `flip_chain_model`, property-tested
  against `raster_from_dtd` vectors.
- **Owner:** G6-4 + G6-1.

### M11 — MEDIUM: two rollback planners after G5-6b reorder

**[A]** `modeset_matrix_model` rolls back via
`gate5_rm_sequence_model::rollback_plan`; G5-6b (`6d7dfb9`) reordered
`gate5_rollback_model` (gate first, root before train, `DP_CONFIG_STREAM`
undo). Whether `rollback_plan` and `plan_undo` still agree step-for-step
after the reorder is unverified — the matrix property test restates undo
mapping locally (`expected_undo`), so it would not catch planner drift.

- **Fix:** differential test asserting both planners agree on every
  reachable prefix; delete the local restatement in favour of the shared
  planner.
- **Owner:** G5-3 (matrix) + G5-6b.

### M12 — MEDIUM: buffer-lifecycle ownership ×3

**[A]** `ScanoutSession`/`ScanoutPower` (`present_model.rs`, in `main`),
flip-chain buffer slots + residency flags, and G5-1's uncommitted
`Gate6Lifecycle`/`Gate6Transport` (in `evo_ctxdma_model.rs`) each model
allocate→bind→resident→drain→teardown. G5-1's `FlipBuffer{phys_addr,…}`
also duplicates `scanout_backing::ScanoutBacking{alloc_id, gpu_va, pa,…}`
with a different address meaning (physical vs GPU VA).

- **Fix:** G5-1 lifecycle becomes transport-only (ctxdma binding actions
  feeding `ScanoutSession` residency); flip-chain slots reference
  `ScanoutBacking`, never shadow `pa`/`gpu_va`.
- **Owner:** G5-1 + G6-1.

### M13 — MEDIUM: IRQL shape of flip-chain entry point

**[A]** `FlipChain::on_hardware_vblank` scans the token queue, pushes
batch outcomes, and calls `note_dpc_drained()` synchronously per event.
It is therefore DPC-shaped, not DIRQL-shaped — acceptable **only** if the
KMD calls it at DISPATCH under `state_lock`, which the kernel
`vblank_chain` adoption notes already assume for drain. But the
self-drain defeats the storm guard: kernel `hw_shed` accounting (which
detects a stalled DPC) can never trip through this path, masking exactly
the failure the guard exists to surface.

- **Fix:** storm-guard drain cadence owned by KMD/kernel chain only;
  flip-chain (if kept per M1) must not call `note_dpc_drained`.
- **Owner:** G6-1 + G6-11; KMD lead owns call-site IRQL audit.

### M14 — LOW: error-enum proliferation needs one KMD map

**[A]** `FlipChainError` (21 variants, wrapping `Layout`/`Vblank`/`Iso`),
`FlipModelError`, `ChainError` (+uncommitted `NonMonotonicTimestamp`),
`PresentError`, `ScanoutError`, `ScanoutBackingError` — flip-chain
re-declares `NonMonotonicTimestamp` that G5-4 adds to `ChainError`.
Per-model enums are fine; the KMD needs a single documented mapping table
to NTSTATUS classes, and the timestamp error should exist once.

- **Fix:** drop flip-chain's duplicate variant (wrap `ChainError` as it
  already does for `Vblank`); publish the map in the KMD wiring doc.
- **Owner:** G6-1, KMD lead.

### M15 — LOW: Pi-K2 hardcodes `PresentFormat::B8G8R8A8`

**[A]** `flip_completion_model::set_vid_pn_source_address` constructs
`FlipRequest` with format fixed to `B8G8R8A8`, while `present_model`
defaults programmed format to `X8R8G8B8` and flip-chain carries format
per submit. A DWM `X8R8G8B8` primary would be silently reprogrammed.

- **Fix:** format taken from the DDI argument struct, validated against
  `PresentFormat`; no hardcoded format.
- **Owner:** Pi-K2.

## Duplication register (summary)

**[A]**

| Duplicated logic | Copies | Disposition |
|---|---|---|
| Flip completion state machine | flip-chain, Pi-K2, presenter | M1/M2: one truth |
| EVO window flip encoder | `evo_window` legacy ×2, G5-2 stream builder | M8 |
| Buffer lifecycle | `ScanoutSession`, flip-chain slots, G5-1 `Gate6Lifecycle` | M12 |
| Rollback planner | `rollback_plan`, `plan_undo` | M11 |
| Scanline estimation | presenter ticks, flip-chain ns anchor, G5-4 chain `scanline_at` | M3 |
| Const values (`INTERRUPT_CRTC_VSYNC`, target id) | core ×2, kernel ×1 | M4 |

## Merge-risk notes (process, not code)

**[A]** G5-1, G5-4/G6-11, Pi-K1, Pi-K2 and G5-2's new stream work are
**uncommitted** in their worktrees on stale bases (`76a55cb`, `c6a42c3`,
`f8f3582`). Generated docs (`MODEL_WIRING_AUDIT.md`,
`TEST_COVERAGE_MATRIX.md`, `DISPLAY_TEST_COVERAGE_AUDIT.md`,
`KERNEL_STACK_FRAMES.md`) are modified in at least three lanes each —
expect generator conflicts; resolve by regenerating after each merge, per
the shrink-only baseline rule, never by hand-editing. G5-4's kernel file
also triggers the synthetic-events auditor (`vsync` notify sites must
classify `hardware_sourced`); regenerate, do not hand-patch the baseline.

**[A]** G5-4 core additions (`NotifyOp::ts`, `ChainError::
NonMonotonicTimestamp`, `hardware_vblank_proven_ts`, `completed_fence`,
`scanline_at`) are load-bearing for the kernel `vblank_chain.rs` — both
must land in one commit or the kernel tree will not type-check.

## Open questions for lane owners

1. **[A]** M1 decision: does `flip_chain_model` survive as the completion
   authority (upgraded to proven evidence), or does Pi-K2's model become
   the authority and flip-chain shrink to buffer/token bookkeeping?
2. **[A]** M7: is `FlipImmediateMmIo` ever to be advertised on GA104
   full-WDDM path, or is vsync-locked the only legal latch?
3. **[A]** M9: what does dxgkrnl actually require for
   `MaxQueuedFlipOnVSync` with a 2–4 buffer DWM chain — REA/WDK citation
   needed before constants move.
4. **[A]** M13: who owns `note_dpc_drained` cadence in the final wiring —
   kernel drain only, per M13 fix.

## H2-5 re-review (2026-12-11, lane tips as landed)

**[A]** Rerun against: G5-5 `54ba592` (Stop-terminal `75e564b`, G6-13
`ScanoutPresenter`+`AtomicVblankLatch` facade `461fd35`), G6-11
`08c9c74` (kernel `vblank_chain` committed; KMD adoption design
HANDOFF `a3c4574`), G6-14 `wt/pi2` `f4c0722` (adapter swap,
Stop-terminal scenarios), Pi-K2 `2ade6a3` (+ uncommitted
`gate6b_chain.rs` cross-model test). M1–M7 verdicts:

- **M1 PASS.** Kernel `drain_one` is the sole production
  `HardwareVblank{ts_ns, vsync_boundary, proven_address}` construction
  site, built only after `hardware_vblank_proven_ts` accepts;
  `FlipChain::on_hardware_vblank` validates `proven_address` against
  its head. Pi-K2's test harness has the same single-site discipline
  (`prove_vblank`). Rehearsal construction is `[V]` harness-only.
- **M2 PASS.** Kernel `VblankChainState` is the sole `VblankNotifyChain`
  owner; `FlipChain` owns no chain (R-G61); the G6-13 facade composes
  `FlipChain`+`ScanoutSession` without a second chain.
- **M3 FAIL (one site, N1 below).** Kernel edge converts QPC→ns only;
  core/kernel fields are `ts_ns`; Pi-K2 harness is ns-consistent. The
  G6-14 rehearsal adapter passes microseconds into `ts_ns`.
- **M4 PASS.** `FlipChain*` prefixes landed; kernel accessor is
  `completed_present_id`; chain `last_emitted_token()` distinct.
- **M5 PASS.** `FlipChain::next_token_id()` is the single allocator;
  Pi-K2 adopts `flip_token`; facade/kernel mint via the inner chain.
- **M7 PASS.** `ImmediateNotAdvertised` deny in chain submit; kernel
  submits VsyncLocked only; Pi-K2 refuses `flip_immediate`.
- **Drain/Stop PASS.** Post-`Stop` drain and `restart_after_tdr`
  refuse with no counters moved (fresh `FlipChain::new` re-arms);
  kernel `stop_vblank`/`tdr_reset` call `fc.drain(Stop|TdrReset)`;
  facade `drain_for_stop`/`drain_for_tdr` mirror; rehearsal +
  Pi-K2 gate6b scenarios pin Stop-terminal exactly-once.

### New ranked mismatches

- **N1 HIGH — rehearsal adapter unit bug (M3 recurrence).** G6-14
  `gate6_rehearsal.rs` (`wt/pi2` `f4c0722`): trait
  `on_hardware_vblank(&mut self, ts_us: u64)` feeds
  `HardwareVblank { ts_ns: ts_us, .. }` at both construction sites —
  microseconds (16.667 ms harness cadence) stored in the ns field,
  silently breaking `estimated_scanline_ns` (≈1000× error) while
  monotonicity still passes. **Fix:** rename the seam parameter to
  `ts_ns` and convert µs→ns once at the harness edge (or carry ns
  throughout); pin with a scanline-estimate assertion. **Owner:** G6-14.
- **N2 HIGH — two ISR→DPC mechanisms with contradictory contracts.**
  Kernel `vblank_chain` claims via SPSC atomic ring
  (`claim_vblank_atomic`, IRQ_RING_CAP slots) while the G6-13 facade
  contract says the ISR path is `AtomicVblankLatch::set` ONLY
  (single-slot generation latch; overwrites counted, not queued).
  Burst behavior differs (queue vs drop-overwrite). **Fix:** KMD lead
  picks one mechanism for the dxgk seats; the other is deleted or
  demoted to test-only mirror. **Owner:** KMD lead + G5-5 + G6-11.
- **N3 MED — kernel asserts `vsync_boundary: true` unconditionally.**
  Every proven retrace feeds the flip chain as a vsync boundary;
  PDISP decode does not classify retrace vs mid-frame here. Bounded
  impact while M7 denies Immediate submits. **Fix:** derive the flag
  from the ISR decode classification. **Owner:** G6-11.
- **N4 MED — kernel swallows `on_hardware_vblank` refusals.** Err
  paths (stopped/drained/non-monotonic/batch-full) are uncounted; the
  vblank still notifies (honest stall) but no counter records why
  retirement stopped. **Fix:** count refusals (existing `hw_shed` or a
  dedicated counter + klog). **Owner:** G6-11.
- **N5 LOW — facade doc stale.** `scanout_presenter.rs` header still
  says the chain is "consumed inside the flip chain" (pre-R-G61
  wording). **Owner:** G5-5.
- **N6 LOW — Pi-K2 stale duplicate tip.** `8367dd9` duplicates
  `2ade6a3` on an old base (−4426 lines vs live tip); retire it so
  merges cannot pick the wrong copy. **Owner:** Pi-K2 / Helper-1.

**[A]** Open (not a mismatch): dxgk.rs adoption seats from HANDOFF
`a3c4574` are unwired (0 `vblank_chain` refs in `dxgk.rs`) — by design
until `08c9c74` landed; now unblocked. **Owner:** KMD lead.

## See also

- [`ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md) — R1 root
  cause all three completion designs address. **[A]**
- [`GATE_ACCEPTANCE_AUDIT.md`](GATE_ACCEPTANCE_AUDIT.md) — gate criteria
  this review feeds. **[A]**
- [`PRESENT_MODEL.md`](PRESENT_MODEL.md),
  [`VBLANK_HW_PATH.md`](VBLANK_HW_PATH.md),
  [`SCANOUT_KERNEL_WIRING_SPEC.md`](SCANOUT_KERNEL_WIRING_SPEC.md) —
  ground-truth models in `main`. **[A]**
- [`KMD_G6_ADOPTION_AUDIT.md`](KMD_G6_ADOPTION_AUDIT.md) — G5-7 pre-run
  audit of the KMD adoption stack (K0–K9; Remove/Restart/EN-clear/Probe/flush)
  and the 4f46c3f re-audit. **[A]**
