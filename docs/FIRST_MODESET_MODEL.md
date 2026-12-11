# First-Modeset Offline Rehearsal (Gate 5)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`first_modeset_model.rs`](../src/nvidia/src/gpu/display/first_modeset_model.rs) (unit tests in [`first_modeset_model/tests.rs`](../src/nvidia/src/gpu/display/first_modeset_model/tests.rs), integration tests in [`src/nvidia/tests/first_modeset.rs`](../src/nvidia/tests/first_modeset.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free deterministic rehearsal of the first real-panel modeset: displayId `0x800` (DP-A), an HBR3-capable DP sink, an EDID-native 1920x1080@60 mode, an untrained link, and no active head after reset. **[A]**

## Pipeline Order (`[A]`)

**[A]** `run_modeset` composes the existing pure modules in this order, appending one tagged row per step to a bounded trace (`ReadOnly` / `Mutating` / `Decision` / `Rollback`, with the expected readback in the `expected` field) that the KMD lead compares against guest klog: **[A]**

1. `HeadReadback` — `head_readback` decode of `SYSTEM_GET_ACTIVE` (no active head after reset), `SYSTEM_GET_CONNECT_STATE` (cached, no DDC), `SPECIFIC_OR_GET_INFO`, and `DFP_GET_INFO` replies built with the real encoders. **[A]**
2. `EdidMode` — `edid::parse_base_block` plus `mode_list::build_from_edid`; the pick keys on active size plus pixel clock (1920x1080 at 148500 kHz), because the composed parser derives refresh from its interlaced flag on this DTD. **[A]**
3. `LinkTraining` — `dp_train_sequence::dp_train_sequence` planner executed step-by-step against a scripted in-model DPCD sink (`ScriptedSink`): capability and lane-status bytes go through the real `dp_link_model` decoders, and `DP_CTRL` / `DP_AUXCH_CTRL` / `DP_GET_LINK_CONFIG` go through the `rm_display_ctrl` Wire codecs with round-trip checks. **[A]**
4. `EvoBringup` — allocation prefix (validate classes, root caps, register pushbuffers, allocate channels, arm notifiers), then `scanout_plan::plan_scanout` encodes the Core+Window pair and the interlock masks that `evo_bringup::kick_interlocked` publishes; scanout encoding is the offline stand-in for the publish, the KMD still owns the real kick. **[A]**
5. `HwGate` — `hw_gate::evaluate_gate` runs before any UPDATE is planned or published (see Fail-Closed Rules). **[A]**
6. `Present` — `present_model::Presenter` queues one flip, enables CRTC VSYNC, latches at the next vblank, and only then sets visibility (blink rule: never visible without a latched address). **[A]**

## Fail-Closed Rules (`[A]`)

**[A]** The EVO UPDATE pair is never planned until all three hold: training reads back trained *and* aligned at `ExpectTrained` (link-config codec readback equals the trained config and DPCD lane status shows CR, EQ, symbol lock, and interlane align for every active lane), the trained payload covers the mode (`effective_available >= required_mbps`), and `hw_gate` allows the kick. **[A]**

**[A]** `ModesetConfig::panel_default` carries no gate opt-in, so the default rehearsal denies at the gate with `DenyReason::NoOptIn` and publishes nothing; a happy-path run must set `opt_in_present` explicitly, mirroring the KMD opt-in flag file. **[A]**

**[A]** Any abort rolls back exactly the mutating prefix that ran, in reverse order: EVO teardown, then AUX power D3 (`0x600`), then link-config clear (`0x100`). Read-only stages roll back nothing. **[A]**

**[A]** Fallback configs that train at a lower rate but cannot carry 1920x1080@60 at 24 bpp (3564 Mbps required) stop at the payload gate with `InsufficientPayload`; the model never substitutes a lesser mode silently. **[A]**

## Scripted Sink & Fault Injection (`[A]`/`[V]`)

**[V]** `ScriptedSink` scenarios cover success at the first config, CR-fail-then-lower-rate (trains at HBR, then refused by the payload gate), EQ-fail (ladder exhausts), never-trains, a lying link-config readback, and AUX NACK-on-write / timeout-on-read. **[V]**

**[V]** `FaultPoint` injects one fault per run at each stage: short readback buffer, disconnected head, corrupt EDID checksum, missing mode, AUX NACK, AUX timeout, invalid EVO plan surface, stripped gate opt-in, and zero present pitch; every fault aborts fail-closed at its own stage. **[V]**

**[V]** The happy path completes in 25 trace steps with trace digest `17862967898218945134` (FNV-1a over the encoded trace), trained link HBR2 x1 (the planner's minimal sufficient config for this mode), 40 Core dwords, 20 Window dwords, and one latched vblank; two runs are byte-identical. **[V]**

## Verification (`[V]`)

**[V]** Unit tests in `src/nvidia/src/gpu/display/first_modeset_model/tests.rs` pin the EDID fixture (including `FirstDpMode` 2200x1125 totals), the happy-path digest and step count, gate-before-publish ordering, every fault stage, every sink scenario, reverse-order rollback after EVO, corrupt guest-EDID replay, and the bad-OR-protocol denial. **[V]**

**[V]** Integration tests in `src/nvidia/tests/first_modeset.rs` re-assert the full trace ordering, the deny-by-default gate, fail-closed behaviour for never-trains and lying-readback sinks, all nine fault points, determinism with trace encoding, and guest EDID replay through the public API. **[V]**

## UNVERIFIED Items

- Real AUX timing, sink retry behaviour, and link-quality margins are UNVERIFIED; the sink is a scripted pure function, not a panel model. **[A]**
- The `windows`/`control_or` Core payloads reuse the scanout golden values from the composed encoders; their REA validation for this exact route stays with those modules. **[A]**
- `evo_bringup::kick_interlocked` itself is not driven here (no platform fake in this module); the rehearsal encodes the same scanout pair and interlock masks the kick publishes, and the KMD lead must confirm the publish against guest klog. **[A]**
- Guest replay of a captured EDID is supported (`run_modeset_with_edid`), but no captured buffer was available to this ticket; only the canonical fixture and corrupted variants are exercised. **[V]**
