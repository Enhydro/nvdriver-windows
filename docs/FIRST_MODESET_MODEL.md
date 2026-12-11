# First-Modeset Offline Rehearsal (Gate 5)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`first_modeset_model.rs`](../src/nvidia/src/gpu/display/first_modeset_model.rs) (unit tests in [`first_modeset_model/tests.rs`](../src/nvidia/src/gpu/display/first_modeset_model/tests.rs), integration tests in [`src/nvidia/tests/first_modeset.rs`](../src/nvidia/tests/first_modeset.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free deterministic rehearsal of the first real-panel modeset: displayId `0x800` (DP-A), an HBR3-capable DP sink, an EDID-native 1920x1080@60 mode, an untrained link, and no active head after reset. **[A]**

## Pipeline Order (`[A]`)

**[A]** `run_modeset` composes the existing pure modules in this order, appending one tagged row per step to a bounded trace (`ReadOnly` / `Mutating` / `Decision` / `Rollback`, with the expected readback in the `expected` field) that the KMD lead compares against guest klog: **[A]**

1. `HeadReadback` — `head_readback` decode of `SYSTEM_GET_ACTIVE` (no active head after reset), `SYSTEM_GET_CONNECT_STATE` (cached, no DDC), `SPECIFIC_OR_GET_INFO`, and `DFP_GET_INFO` replies built with the real encoders. **[A]**
2. `EdidMode` — `edid::parse_base_block` plus `mode_list::build_from_edid`; the pick requires the exact progressive 1920x1080@60 mode (pixel clock 148500 kHz). **[A]**
3. `LinkTraining` — `dp_train_sequence::dp_train_sequence` planner executed step-by-step against a scripted in-model DPCD sink (`ScriptedSink`): capability and lane-status bytes go through the real `dp_link_model` decoders, and `DP_CTRL` / `DP_AUXCH_CTRL` / `DP_GET_LINK_CONFIG` go through the `rm_display_ctrl` Wire codecs with round-trip checks. **[A]**
4. `EvoBringup` — allocation prefix (validate classes, root caps, register pushbuffers, allocate channels, arm notifiers). **[A]**
5. `HwGate` — `hw_gate::evaluate_gate` runs before any UPDATE is planned or published (see Fail-Closed Rules). **[A]**
6. `EvoBringup` — `evo_method_stream::encode_1080p60` builds G5-2's complete owner/Core/Window method arrays. The trace hashes the exact Core and Window dwords. This is still offline planning; the KMD owns the actual kicks. **[A]**
7. `Present` — `present_model::Presenter` queues one flip, enables CRTC VSYNC, latches at the next vblank, and only then sets visibility (blink rule: never visible without a latched address). **[A]**

## Fail-Closed Rules (`[A]`)

**[A]** The EVO UPDATE pair is never planned until all three hold: training reads back trained *and* aligned at `ExpectTrained` (link-config codec readback equals the trained config and DPCD lane status shows CR, EQ, symbol lock, and interlane align for every active lane), the trained payload covers the mode (`effective_available >= required_mbps`), and `hw_gate` allows the kick. **[A]**

**[A]** `ModesetConfig::panel_default` carries no gate opt-in, so the default rehearsal denies at the gate with `DenyReason::NoOptIn` and publishes nothing; a happy-path run must set `opt_in_present` explicitly, mirroring the KMD opt-in flag file. **[A]**

**[A]** Any abort rolls back exactly the mutating prefix that ran, in reverse order: EVO teardown, then AUX power D3 (`0x600`), then link-config clear (`0x100`). Read-only stages roll back nothing. **[A]**

**[A]** Fallback configs that train at a lower rate but cannot carry 1920x1080@60 at 24 bpp (3564 Mbps required) stop at the payload gate with `InsufficientPayload`; the model never substitutes a lesser mode silently. **[A]**

## Scripted Sink & Fault Injection (`[A]`/`[V]`)

**[V]** `ScriptedSink` scenarios cover success at the first config, CR-fail-then-lower-rate (trains at HBR, then refused by the payload gate), EQ-fail (ladder exhausts), never-trains, a lying link-config readback, and AUX NACK-on-write / timeout-on-read. **[V]**

**[V]** `FaultPoint` injects one fault per run at each stage: short readback buffer, disconnected head, corrupt EDID checksum, missing mode, AUX NACK, AUX timeout, invalid EVO plan surface, stripped gate opt-in, and zero present pitch; every fault aborts fail-closed at its own stage. **[V]**

**[V]** The happy path completes in 25 trace steps with trace digest `635708756351368045` (FNV-1a over the encoded trace), trained link HBR2 x1 (the planner's minimal sufficient config for this mode), 68 Core dwords, 68 Window dwords, and one latched vblank; two runs are byte-identical. The legacy rehearsal routes through the G5-2 method encoder. Its trace carries separate FNV-1a hashes of the complete Core and Window dword arrays, so the digest detects method-word changes. **[V]**

## Gate Ladder: 4a (Training Only) -> 5 (EVO + Hardware Vsync) (`[A]`)

**[A]** `run_gate_ladder` makes the two gates explicit. Gate 4a is DP AUX link training only (`run_gate4a_training_only`: the identical pipeline stopped right after the payload gate): it bypasses channel allocation entirely and cannot emit EVO — its report carries `stopped_after_training=true`, zero Core/Window dwords, and no EVO trace action. Gate 5 runs only when gate 4a read back trained+aligned with payload fit. **[A]**

**[A]** Every `hw_gate` transition is deny-by-default: with no opt-in supplied, `evaluate_gate` denies all 256 requested gates at every boot-kick count (`gate_default_denies`, proven exhaustively in tests), for both the 4a and 5 slots recorded in the ladder trace. **[A]**

**[A]** A failed AUX training (NACK, timeout, EQ exhaustion, never-trains, or a lying link-config readback) fails gate 4a closed: gate 5 never runs, the gate-4a trace contains no EVO action (`gate4a_display_untouched`), and rollback is limited to the AUX writes that actually happened. **[A]**

**[A]** CRTC_VSYNC after the first real head event comes only from Spark's `vblank_notify_model` hardware chain: an unarmed chain ignores software ticks (counters frozen, `software_tick` takes `&self`) and fails `hardware_vblank` closed with `NoVblankSource`, so zero notify ops are emitted before the head is armed. Only a completed gate 5 arms the head; the first `hardware_vblank` then emits exactly one `NotifyInterrupt` (plus flip completion) — no software timer can become a vsync source through this path. **[A]**

**[V]** Tests pin the happy ladder (4a trained HBR2x1, gate 5 digest `635708756351368045`, `vsync_before_head_ops=0`, `vsync_after_head_ops=1`), every fail-closed sink at gate 4a with gate 5 absent, gate-5 denial leaving zero vsync, exhaustive default-deny, determinism, and a 2000-case seeded fuzz asserting the same invariants on random configs. **[V]**

## Full-Ladder E2E on the G5 Builders (`[A]`/`[V]`)

**[A]** `run_full_ladder_e2e` rebases the rehearsal onto the merged G5 models instead of this module's own abstractions: G5-3 `gate5_rm_sequence_model::plan_sequence` (source-side RM `DpCtrlTrain`, first issuable at Gate 5 — never at Gate 4a), G5-2 `evo_method_stream::encode_1080p60` (owner/Core/Window batches: 12/68/68 dwords for the unassigned route), G5-5 `vram_vaspace_model::ScanoutAlloc::bind` plus `present_model::ScanoutSession` (commit/resident/address/visibility), G5-4 `vblank_notify_model` proven fast path (`hardware_vblank_proven`: notifier FINISHED + latch address must match before any counter advances), and G5-6 `gate5_rollback_model::simulate_rollback` on every failure. **[A]**

**[A]** `evo_method_stream::RuntimeRequest` is the additive typed entry point for a future real-resource caller. It joins the EDID-decoded `FirstDpMode`, trained link, route/ownership state, resident `IsoProgram`, and validated `Gate5HandleMap`, then returns the corresponding UPDATE sequencer. The pure model verifies shape and consistency; RM allocation, descriptor binding, and hardware readback remain external prerequisites. The legacy `evo_bringup::ValidatedScanout` remains source-compatible and is documentation-deprecated for a from-scratch GA104 request. **[A]**

**[A]** Corrected gate semantics: gate 4a is AUX-only and deny-only. AUX sink writes (power, link-config registers) cannot train the source transmitter, so the e2e AUX stage proves only sink readiness (`aux_probe_ok`); true training is the RM `DpCtrlTrain` + `VerifyLinkConfig` inside gate 5. The legacy `run_gate_ladder` 4a stop remains as the pre-G5 rehearsal shape (its stop point sits after the pipeline's own `DpCtrlSetLink` step); the e2e split above is authoritative. **[A]**

**[A]** DP_CONFIG_STREAM now carries computed SST values end-to-end: `compute_dp_stream_watermark` (nouveau `nv50_sor_dp_watermark_sst` port) feeds `DpConfigStreamParams::apply_stream_params`, and the encoded words at offsets 24/28/76 are checked against the computed `hBlankSym`/`vBlankSym`/`waterMark` (HBR2x1 1080p60: 9732/68323/20; HBR3 maps through `DpRate::Hbr3`). **[A]**

**[V]** Happy e2e: AUX probe -> RM plan via `plan_sequence_with_options(GSP_RM)` (21 steps, `DpCtrlTrain` at index 13) -> trained HBR2x1 -> stream params applied -> method streams encoded -> `updates_finished` proven `Some(true)` over real notifier memory before head arm -> head armed+running -> proven hardware vblank (notifier FINISHED + latch match inside the chain) -> exactly one notify op and a completed flip. Failure injection at HwGateDeny/Aux/RmTrain/MethodEncode/ScanoutBind/HwVblank/FlipLatch each rolls back `Terminal::Clean` with zero held/leaked resources and `hw_gate` back at DENY (`gate_deny_after`); natural AUX-NACK and never-trains sinks fail at the same stages without injection. A 2000-case seeded fuzz asserts these invariants on random configs. **[V]**

**[A]** Gate-5a-only variant `run_gate5a_only` (per G5-3c `GateTier::Gate5aRm`) stops after `VerifyLinkConfig` + stream params: no EVO allocation, kick, or UPDATE is reached (zero dword fields by construction), and its completed mask is exactly `HwGateAllow|AllocRootCaps|AssignSor|DpCtrlTrain|ConfigStream`. **[A]**

**[A]** Digest change rationale: replacing the reduced 40/20 `scanout_plan` batches with G5-2's complete 68/68 stream changed the `EvoPlanScanout` payload from dword counts to independent FNV-1a hashes of the emitted words. The new pinned digest is `635708756351368045` (25 steps). The G5-2 golden vector remains the independent fixed-vector check; no golden words were edited. **[A]**

**[V]** `gate5_cross_model::g53d_dp_stream_matches_g52_head_clock_depth_and_blanking` feeds the G5-3d watermark calculator from the same EDID raster used by G5-2, then checks pixel clock, 24-bpp head format, and horizontal/vertical blank coordinates against the encoded Core methods. **[V]**

## Gate-6 Rehearsal (`gate6_rehearsal`) (`[A]`/`[V]`)

**[A]** `run_gate_ladder`/`run_full_ladder_e2e` above rehearse one modeset. The gate-6 rehearsal (`src/nvidia/src/gpu/display/gate6_rehearsal.rs`) extends that to a session: boot on a platform seam (the offline `SimGpuDevice` in tests: channel register/unregister + GMMU map/unmap for the pinned VRAM scanout backing via `scanout_backing`) -> gate-5a RM-only -> gate-5b first modeset -> N flips -> mode change -> stop/TDR -> disable/enable -> teardown. **[A]**

**[A]** G6-14 swap: flips drive the real G6-1 `flip_chain_model::FlipChain` (hardware-vblank-only completion, FIFO exactly-once tokens, drain-as-cancel on stop/TDR) behind trait `FlipChainSeam`; each `ProgramFlip` outcome is encoded with the real G6-2 window flip stream (`evo_window::encode_window_flip_pre_blackwell`, 20 dwords recorded in the report). The G6-13 `ScanoutPresenter`/`AtomicVblankLatch` seam is not yet on main; ISR-latch vblanks today decode via `irq_demux_model::classify_head_timing` (DISPATCH+LAST_DATA) into the same `DisplayHeadVblank` event the latch will produce. **[A]**

**[A]** Hardware vblank events are harness-injected at 16.667 ms virtual cadence (integer microseconds in the report). The DWM-style flip-token waiter serializes presents (next present only after the previous token completes) and completes each token exactly once (chain completion drain; extra vblanks re-complete nothing; drain cancellations never count as flips). **[A]**

**[V]** Hang reproduction (real-world token ids): present + wait with NO vblank yields `Hang{token}` with the backing honestly still held; injecting the missing hardware vblank unblocks the same DWM token within one frame. ISR-latch interleavings are covered too: a wrong-head/stale snapshot is rejected (`invalid_events` counts it, no completion), then the correct-head latch completes. Stop/TDR mid-flip with a pending cursor update drains the token as a cancellation and drops the cursor exactly once. **[V]**

**[V]** Stop/TDR runs the G5-6 rollback over the full forward prefix: terminal `Clean` with `hw_gate` back at DENY — the same no-guest-restart condition as the BasicDisplay recovery runbook in `docs/GATE5_ROLLBACK.md` (journal seals Clean/LeakedSafe -> `pnputil /stop-device` -> delete driver -> rescan binds inbox Basic Display; `Held` would require the confirmed-reset path first). Disable withholds vblank events (no notify, token stays blocked); enable restores delivery. Every scenario asserts exactly-once completion and zero leaked backing/channels/VRAM after teardown. **[V]**

**[V]** Fuzz: 1500 seeded random scripts assert determinism, `completed <= submitted`, single-outstanding-token consistency, cursor accounting, and zero leaks on every completing run. **[V]**

## Verification (`[V]`)

**[V]** Unit tests in `src/nvidia/src/gpu/display/first_modeset_model/tests.rs` pin the EDID fixture (including `FirstDpMode` 2200x1125 totals), the happy-path digest and step count, gate-before-publish ordering, every fault stage, every sink scenario, reverse-order rollback after EVO, corrupt guest-EDID replay, and the bad-OR-protocol denial. **[V]**

**[V]** Integration tests in `src/nvidia/tests/first_modeset.rs` re-assert the full trace ordering, the deny-by-default gate, fail-closed behaviour for never-trains and lying-readback sinks, all nine fault points, determinism with trace encoding, and guest EDID replay through the public API. **[V]**

## UNVERIFIED Items

- Real AUX timing, sink retry behaviour, and link-quality margins are UNVERIFIED; the sink is a scripted pure function, not a panel model. **[A]**
- The `windows`/`control_or` Core payloads reuse the scanout golden values from the composed encoders; their REA validation for this exact route stays with those modules. **[A]**
- `evo_bringup::kick_interlocked` itself is not driven here (no platform fake in this module); the rehearsal encodes the same scanout pair and interlock masks the kick publishes, and the KMD lead must confirm the publish against guest klog. **[A]**
- Guest replay of a captured EDID is supported (`run_modeset_with_edid`), but no captured buffer was available to this ticket; only the canonical fixture and corrupted variants are exercised. **[V]**
