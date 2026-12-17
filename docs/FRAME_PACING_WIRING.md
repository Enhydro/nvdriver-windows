# Frame-pacing wiring record (P1–P8)

Static wiring record `[A]` for the offline shadow series in
`impl-spec-pacing-present.md`. No item below is GPU/VM-verified; every
runtime claim stays an OPEN item or a shadow-only klog record.

## Evidence and safety envelope

- KMD shadow seats live in
  `kernel-wddm/src/dxgk/kmdod/pacing.rs` (`PacingSeat`) inside
  `VblankChainState` under `state_lock`. They never change an
  `NTSTATUS`, `DXGK_DRIVERCAPS` field, or any flip-chain decision.
- Caps frozen as-is: `FlipCaps=0x2`, `MaxQueuedFlipOnVSync=1`,
  `WDDMVersion=0x2600`, `MaxHwQueuedFlips=0`, `SchedulingCaps=0x1d`
  (existing rmapi pins stay green).
- Completions reach the seat only from a flip-chain
  `FlipChainCompletion` emitted by a proven hardware vblank
  (`Flipped`) or a drain (`FailedHonest`/`Cancelled`/`Superseded`).
  No synthetic vblank, timer, or call count advances a pacing counter.
- `SyncGPUTime` is always 0 (`frame_stats_model::SYNC_GPU_TIME`).
- Evidence tags: `[A]` static/wiring, `[V]` host tests only.

## P1 — frame statistics shadow seat (WI-1)

- Core: `frame_stats_model::StatsFeed` (`note_flipped`,
  `note_sync_sample`, `committed_presents`, `input`); per-stream
  monotonic fail-closed, unchanged on `NonMonotonic`.
- Kernel seat (`PacingSeat`): `stats: FrameStatsModel`,
  `feed: StatsFeed`, `mode_epoch: u64`, `bad_samples: u64`;
  `size_of::<PacingSeat>() <= 256` asserted in `pacing.rs`.
- Feed: `drain_one` → `feed_flip_chain` feeds `Flipped` completions
  with the accepted hardware refresh counter (`hw_accepted`);
  `FailedHonest` drains once per batch. `Cancelled`/`Superseded` feed
  no stats. Stop/TDR drains bump the epoch via `drain_failed_honest`
  and the explicit stop/TDR/restart/confirm-mode seats.
- Sync sample: QPC read in `emit_drain_notifies` (DPC, DISPATCH,
  after unlock, never DIRQL), fed under `state_lock` only when
  available.
- Logs (throttled emit phase, on change): `PaceStat`
  (`epoch`, `disjoint_reason` 0/1, `present_count_lo32`, 0) and
  `PaceBad` (`refused_count`, `last_good_present`, 0, 0).
- Live blocker: `BLOCKED-G5/BOOT` — no live stats query surface
  exists, and no `Flipped` fires until real hardware vblank proof
  lands. OQ-P1 wrap policy stays the landed low32 + disjoint-on-wrap
  default.

## P2 — frame latency shadow accounting (WI-2)

- Core: `SlotCompletion::RetiredWithoutPresent`, accounting identity
  `submitted == completed + failed_frames + retired_frames + active`,
  and `slot_completion_for(CompletionKind)` (one-way dependency:
  latency names `CompletionKind`, flip chain never names latency).
- Kernel seat: `latency: Option<FrameLatencyModel>` (only created on
  an explicit `WaitableSwapchainFact::Confirmed`; stays `None` /
  uninitialized in this seat today), `submits_seen: u64`. No handle,
  no signaling, no object.
- **Corrected waitable input (review §216)**: `DXGKARG_PRESENT.Flags`
  (`Flags +0x6C`) is `DXGK_PRESENTFLAGS`, NOT a DXGI swap-chain
  creation flag word. Public source: Microsoft Learn
  `_DXGK_PRESENTFLAGS` (d3dkmddi.h) defines bit `0x40` (seventh bit) as
  `LinearToSrgb`, not waitable-swapchain evidence. There is no public
  KMD-visible waitable-swapchain signal in the present DDI, so
  `waitable_swapchain_fact_from_present_flags` returns the explicit
  OPEN `WaitableSwapchainFact::Unknown` (defaults to "not waitable",
  never inferred from flags); `latency` remains uninitialized and
  `on_completion_mapped` has no model to update. Regression test
  `present_flags_linear_to_srgb_never_marks_waitable` pins that
  `LinearToSrgb` (and any present flags) alone never marks waitable.
- Feed: `on_present_observed` from `DxgkDdiPresent` (PASSIVE,
  `state_lock` held only for the pure update) takes the explicit fact;
  `on_completion_mapped` from every flip-chain terminal completion
  batch (hardware vblank, program-refusal, TDR/stop drain, mode-change
  flush). Stop/TDR drains call `latency.drain_failed_honest()` (permits
  go to 0 and stay 0; failed is terminal).
- Log (change-gated): `PaceLat` fields `(admission, permits,
  active_in_flight, failed_frames)`; admission codes 0 Accepted,
  1 WouldBlock, 2 FailedHonest, 3 completion refused, 4
  uninitialized/unknown waitable status (used while `latency` is
  `None`, so an unobservable swapchain is never reported as Accepted).
- Combined drain test (core) pins submit 3 → flip 1 → cancel 1 →
  TDR-drain: stats committed 1, latency failed_frames 1, retired 1,
  permits 0, `slot_free() == false`.
- Live blocker: DXGI runtime owns the waitable object (§2.1); no UMD
  waitable surface exists. OQ-P2 (max-latency 1..=16) stays OPEN.

## P3 — present-queue shadow decisions (WI-3)

- Core: `modeled_present_flags` (masks to DO_NOT_SEQUENCE | RESTART |
  DO_NOT_WAIT; DXGK bit0/tearing bits never survive) and
  `apply_decision` (Accept pushes; DiscardQueued removes the range and
  pushes; WouldBlock/DoNotWaitWouldStillDrawing/DoNotSequenceIgnored/
  Reject are no-ops; transactional — Full/malformed leaves the window
  unchanged).
- Kernel seat: `queue: QueueWindow`, `next_shadow_token` (starts at 1;
  advanced only when pushed), `shadow_rejects`, `shadow_divergence`;
  seat size bound updated to 512 B. `DxgkDdiPresent` calls
  `on_present_decision(FlipInterval +0x68, Flags +0x6C)` on every call
  inside the same lock block; `full_screen=false` (KMD cannot observe
  full-screen — a DXGI-runtime fact, so RESTART shadows as
  `RestartNotFullscreen`); `max_pending = present_model::MAX_PENDING_FLIPS`
  (3); `has_current_buffer = queue.len() > 0 || committed_presents > 0`.
- Explicit exclusion: `DxgkDdiSetVidPnSourceAddress` (`+552` flags are
  `DXGK_SETVIDPNSOURCEADDRESS_FLAGS`, a different bitfield) does not
  call the decision; its `flip_flags_verdict` refusal is unchanged.
- Completion side: each `Flipped` retirement pops the oldest shadow
  token; a token mismatch clears the window and increments
  `shadow_divergence` (never forces alignment; OQ-NEW-1). A nonzero
  divergence rate keeps live enforcement (§11.2 / L2) blocked.
- Status rule: `DxgkDdiPresent` still returns `SUCCESS` on every path;
  no decision-derived status exists (shadow only). Log (change-gated):
  `PaceDec` fields `(decision_kind, sync_interval, flags,
  queue_len_low32 | divergence_high32)`; decision codes 0 Accept,
  1 DiscardQueued, 2 WouldBlock, 3 DoNotWaitWouldStillDrawing,
  4 DoNotSequenceIgnored, 5..9 Reject reasons.
- Live blocker: OQ-P3 ruling + §5 boot divergence data + gate-5 chain
  (§11.2 / L2). No discard is wired offline.

## P4 — tearing eligibility + CTA-VRR/DPCD plumbing (WI-4)

- Core: `tearing_model::tearing_eligibility` with pinned first-match
  order and constants `DXGI_PRESENT_ALLOW_TEARING=512`,
  `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING=2048`; production
  `caps_allow_tearing` is the literal `false` (OQ-P4 OPEN). Pre-OQ-P4
  otherwise-valid tearing present yields `CapsDoNotAllowTearing`;
  `FlipCaps` remains `0x2`.
- CTA-VRR measurement finding (spec §6.2 Step 0): public CTA-861 has
  no standalone VRR extended tag; the sink VRR range is the HDMI Forum
  VSDB (CTA tag 3, OUI `D8 5D C4`, version 1), body bytes 8/9 (min 6
  bits + max-high 2 bits / max-low 8 bits, Hz). Pinned against
  open-source `linux-nouveau` `drm_edid.c` (`drm_parse_hdmi_gaming_info`)
  and `open-gpu-kernel-modules` `nvt_edidext_861.c` / `nvtiming.h`
  (`NVT_HDMI_FORUM_VSDB_PAYLOAD`). `edid.rs` extracts it into
  `CtaBlock::vrr_range: Option<VrrRange>` (milli-Hz, revalidated
  fail-closed; absent/truncated/inverted/over-540 Hz -> None,
  checksum errors still fail parse; last valid block wins).
- DPCD companion: `dp_link_model::dp_adaptive_sync_range` is the
  fail-closed `None` skeleton; available public open headers expose
  only `DPRX_FEATURE_ENUM_LIST.ADAPTIVE_SYNC_SDP_SUPPORTED` (DPCD
  0x2214 bit 0), not a min/max range. OQ-NEW-5 remains OPEN; no
  offsets invented.
- Plumbing: `ModeList::vrr_range` records the range next to modes;
  `PacingSeat::sink_vrr_range` (source 0 only) is stored as data only
  behind change-gated `PaceTear` logging. No DDI calls
  `VrrHeadState::configure`; VRR enablement remains MPO C10 (§11).
  The current KMD caches only one 128-byte EDID base block, so the
  kernel seat's setter is unwired until multi-block retention lands
  (OPEN).
- Kernel shadow: `DxgkDdiPresent` evaluates `on_tearing_verdict`
  (swap_effect_is_flip from the landed flags bit0 = Blt convention;
  swapchain flags/windowed unobservable -> fail-closed 0/false;
  caps_allow_tearing=false) and logs `PaceTear` fields `(allowed,
  reason_code 0..5, flip_caps 0x2, 0)` on change.
- C4c UMD guard: NOT LANDED — whether `DXGI_PRESENT_ALLOW_TEARING`
  reaches `DXGI_DDI_ARG_PRESENT.Flags +0x30` requires a public Windows
  SDK D3D11 UMD header measurement (OQ-NEW-3); `pfnPresent1` and
  `pfnCheckPresentDurationSupport` remain `dxgi_stub`.
- Live blocker: OQ-P4 (carrier + T1 immediate flips) + gate-5 chain
  (§11.3 / L3). No tearing/VRR enablement in this lane.

## P5 — `PresentToHwQueue` validator (WI-5, core slice only)

- Core: modeled `HwQueuePresentInput` + `HwQueuePresentVerdict` with
  **no `Accept` variant** (spec §7.2; added only with the live
  executor in §11.4) and read-only
  `validate_present_to_hw_queue(&HwQueueScheduler, &input)`.
- Pinned order: invalid/zero handle -> `RefuseInvalidHandle`;
  `is_privileged_op` -> `RefusePrivileged`; `has_color_convert` ->
  `RefuseCannotColorConvert`; TDR scheduler -> `RefuseNotSupported`
  (not `NoMemory`); non-Active queue -> `RefuseNotSupported`; else
  `RefuseNotSupported`. `RefuseNoMemory` is reserved and pinned
  unreachable over the input matrix. Validator takes `&HwQueueScheduler`
  and never mutates/enqueues/advances a fence.
- Tests: 3 unit tests (each row, order, immutability, NoMemory
  unreachable) + `tests/fuzz_hw_queue_present.rs` across Active/
  Suspended/TDR schedulers.
- Not landed: **C5b** `DXGKARG_PRESENTTOHWQUEUE` ABI mirror and
  **C5c** kernel handler mapping are blocked on the Windows-host
  `sizeof`/`offsetof` measurement (OQ-P5). The existing handler stays
  at its diagnostic probe + `NOT_SUPPORTED` refusal; `nv-win-abi` was
  not changed. Live blocker: gate-5 executor + display blit path
  (§11.4 / L4).

## P6 — hardware flip queue pure model (WI-6)

- Core: `hw_flip_queue_model.rs` — `MAX_HW_FLIP_QUEUE_ENTRIES = 8`,
  `HwFlipEntry`, `HwFlipError` (`NonMonotonicTarget`, `QueueFull`,
  `EmptyRetire`, `BadEntry`), `DrainClass`, `ExpiredView`,
  `HwFlipQueueModel` (`new/enqueue/expired/pick_most_recent_expired/
  retire/cancel_range/drain_class/len`), and
  `max_hw_queued_flips_advertised() -> 0` pinned constant.
- Semantics pinned: state machine Empty/Queued/Expired/removed;
  per-plane `target >= last_target` (equal allowed; backwards refused
  unchanged; sticky across retires); expired iff `now >= target`;
  most-recent pick = max `(target, enqueue_seq)` with later index
  winning ties; `BadEntry` = plane >= 4 or source `u32::MAX` sentinel;
  `cancel_range` returns the inclusive source span or `EmptyRetire`;
  drain classes None/Plane/AllPlanes/AllSources; Duration stored
  verbatim (record-only).
- Tests: 9 unit tests + `tests/fuzz_hw_flip_queue.rs` across 4 planes/
  2 sources with shadow-list invariants and deterministic replay.
- Panic-site audit: `enqueue` reads/updates `last_target` through
  `get(plane)` / `get_mut(plane)` (no direct indexing); regression test
  `out_of_range_plane_is_bad_entry_without_state_change` pins the
  `BadEntry` no-state-change behavior; baseline unchanged (`known=0
  new=0`).
- Caps/DDI: zero wiring — no `MaxHwQueuedFlips` writer change, no
  `dxgk.rs` slot change (WDDM 3.0 slots stay reserved). OQ-P6 OPEN
  (WDDM 2.6→3.0 bump/pin fallout, HWSCH requirement; RETRY-with-empty
  encoded as `EmptyRetire`, IRQL steering not modeled).
- Live blocker: OQ-P6 + gate-5 chain + MPO3 C8 (§11.5 / L5).

## KMD `dxgk.rs` footprint (final tip composition)

- All present-pacing logic lives in `kernel-wddm/src/dxgk/kmdod/pacing.rs`
  (`observe_present`, `PacingSeat`, change-gated log emitters); the
  shared `dxgk.rs` handler body only carries one shadow hook call.
- `dxgk.rs` hunks vs base `25199076` (only 2):
  1. `dxgk_ddi_present` inserts one `observe_present(h_context, args)`
     call before `advance_dma_nop` (no existing line changed; no
     status/chain/caps effect).
  2. `dxgk_ddi_dpc_routine` changes the existing
     `vblank_chain::emit_drain_notifies` call to pass `ctx` mutably so the
     emit-phase QPC sync sample can feed the seat under `state_lock`.
- Overlap against the parallel `dxgk.rs` editors at their reported tips:
  zero overlapping hunks with `impl16-kmda a34248ef` (13 hunks),
  `impl27-perfdata cd699a82` (20), `impl30 add71095` (21), and
  `impl34-pt-v3 1d2846c5` (64); all four edit other handlers/regions.
- Final composition tips merged: `impl19-framestats 9691f44c` and
  `impl20-latency 6ca1f165` (refactored/split files; pacing additions
  re-applied onto the split helpers and new `fuzz_frame_stats.rs`).

## P7 — display-priority floor characterization (WI-7)

- Tests only (no caps change, no numeric WDK priority values):
  `PriorityBand` stays symbolic (Low/Normal/High/Realtime; numeric
  encodings OPEN OQ-P7).
- `hw_queue_model` findings:
  - `display_present_never_behind_unbounded_normal_backlog_characterizes_fifo_risk`:
    the scheduler has no cross-queue submit-selection point; each queue
    is an independent FIFO pending ring and `poll_queue_completion` acts
    on the named queue only. Polling a Normal queue with 8 queued
    submits retires all 8 while a High present remains pending. This is
    the characterized FIFO risk for the §11 live commit (scheduler
    semantics were NOT changed in this lane). Band ordering exists only
    in `plan_tdr_reset` (High suspended before Normal).
  - `realtime_preempts_high_preempts_normal`: TDR plan suspend order is
    Realtime -> High -> Normal.
  - `preempt_request_is_bounded`: second `request_preempt` ->
    `HwQueueError::BadState`; `complete_preempt` without request ->
    `BadState`; a suspended queue is cleared by TDR plan/restart
    (never left stuck).
- `submit_model` findings:
  - `preempt_complete_without_request_fails_closed` ->
    `SubmitError::NoPreemptPending`.
  - `double_preempt_request_does_not_double_count` ->
    `SubmitError::PreemptBusy`; exactly one `DmaPreempted` notification.
  - `display_submission_preempts_compute_characterization_bounded_steps`:
    one `PreemptState` per node (no display priority class); request +
    complete is a bounded 2-step accounting; TDR plan clears pending
    preemption. No unbounded path exists.
- Live preempt-latency proof stays `[VM]` (§11).

## Mutant battery (offline core)

All 15 executed against the host core suite; each mutant turned the
named test red, then the tree was restored clean:

- WI-1: feed increments on `note_sync_sample`; snapshot accepts
  backwards QPC — RED.
- WI-2: `FailedHonest`->`Presented` mapping; retired counted as
  completed; zero-in-flight completion accepted; waitable mapping
  returns `Confirmed` when `DXGK_PRESENTFLAGS.LinearToSrgb` (0x40) is
  set — RED (the regression test catches the §216 namespace defect).
- WI-3: `apply_decision` pushes on `WouldBlock`; flags mask removed — RED.
- WI-4: extractor swaps min/max; eligibility skips `caps_allow_tearing`;
  truncated block returns a clamped range — RED.
- WI-5: handle check skipped (`RefuseInvalidHandle` -> NotSupported) — RED.
- WI-6: pick returns oldest expired; per-plane check made global; caps
  fn returns 1 — RED.
- Kernel-seat mutants that require a live/VM run (e.g. drain feeds
  FailedHonest as Flipped at the KMD edge, missing restart epoch bump
  at the DDI edge) are not executable on the Linux host; the core
  combined-drain test and host kernel check cover their model halves.

## Stopped before (measurement/live gated)

- C4c UMD tearing guard: blocked on public Windows SDK D3D11 UMD header
  measurement of whether `DXGI_PRESENT_ALLOW_TEARING` reaches
  `DXGI_DDI_ARG_PRESENT.Flags +0x30` (OQ-NEW-3); `pfnPresent1` /
  `pfnCheckPresentDurationSupport` remain `dxgi_stub`.
- C5b `DXGKARG_PRESENTTOHWQUEUE` ABI mirror: blocked on Windows-host
  `sizeof`/`offsetof` measurement (OQ-P5).
- C5c kernel validator mapping: blocked on C5b.
- C8 P8 duration record-only seat: blocked on MPO3 `Duration` layout
  measurement (spec §10.1 Step 0; MPO C7); no kernel `Duration` read,
  no `VrrHeadState::configure` call, `PaceDur` not added.
- Live phases L1–L6 (§11): blocked on rulings/first VM run/gate 4a/gate
  5a-5b/hardware vblank proof. No caps changed, no live tearing/VRR/
  hw-queue enablement, no UMD submit path, no synthetic vblank/fence.

## Open questions

- OQ-P1 wrap policy (landed low32 + disjoint-on-wrap default).
- OQ-P2 swapchain max-latency upper bound (fail-closed 1..=16).
- Waitable-swapchain KMD observation source (OPEN): no public
  KMD-visible signal exists in the present DDI; `DXGKARG_PRESENT.Flags`
  is `DXGK_PRESENTFLAGS` (bit 0x40 = `LinearToSrgb`). The latency
  shadow stays uninitialized (`Unknown` -> not waitable) until a
  documented source is pinned; never infer from flags.
- OQ-P3 interval-0 discard vs CP-3 Accepted tokens (shadow only).
- OQ-P4 `CheckFeatureSupport(PRESENT_ALLOW_TEARING)` carrier +
  `FlipCaps`/`FlipImmediateMmIo` enablement (`caps_allow_tearing=false`).
- OQ-P5 `DXGKARG_PRESENTTOHWQUEUE` measured layout.
- OQ-P6 WDDM 2.6->3.0 authorization/pin fallout/HWSCH
  (`MaxHwQueuedFlips=0`, caps fn pinned 0).
- OQ-P7 numeric `PriorityBand` WDK encodings + GA104 preempt proof.
- OQ-P8 authoritative scanline source + `CheckPresentDurationSupport`.
- OQ-NEW-1 dxgkrnl present token-space alignment (shadow divergence
  counter; no forced alignment).
- OQ-NEW-2 QPC sample point skew (DPC emit-phase sampling).
- OQ-NEW-3 `DxgiDdiArgPresent1` layout + tearing bit reachability.
- OQ-NEW-4 `pfnCheckPresentDurationSupport` signature/semantics.
- OQ-NEW-5 DPCD Adaptive-Sync range layout (`dp_adaptive_sync_range`
  is the None skeleton) and CTA-VRR layout revision record (measured
  HDMI Forum VSDB tag-3 layout implemented; spec's tag-7 expectation
  corrected).
