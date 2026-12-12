# Flip-completion contract: CRTC_VSYNC, DWM flip waits, and the honest pre-gate-5 options

**[A]** Public Microsoft Learn (WDK) contracts + open sources + clean-room
repo files only. No VM execution (`[VM]`) unless tagged, no hardware
execution (`[H]`), no proprietary NVIDIA code consulted (strict
clean-room). Deductions are **[D]**, offline proofs **[V]**. Every
numeric WDK value cited below is either (a) documented on the cited
public Learn page, (b) already pinned in this repo with provenance, or
(c) explicitly marked UNVERIFIED. Nothing here invents hardware events.

Ticket: Pi-K2 flip-completion contract + `flip_completion_model`.
Baseline: `main 3497795` (worktree `wt/pik2-vblank`). No `kernel-wddm`
file is modified; §5 is a wiring spec for the KMD lead.

**Rulings conformance (R-PiK2, M1–M7):** the single completion
authority is the `hardware_vblank_proven` proof/latch (M1) — this
doc/module defines the proof conditions for its accepted event, not a
parallel path; the accepted event becomes the ONE
`HardwareVblank{ts_ns, vsync_boundary, proven_address}` consumed by
`flip_chain_model::on_hardware_vblank`. Core timestamps are monotonic
ns `u64` with unit-carrying names (M3; `held_ms` keeps its unit, no
bare `ts` is retained). Token ids come from the single
`flip_chain_model` allocator via the event's `flip_token` field (M5);
`FlipOutcome` keeps its name and the model exposes verdicts only, no
`completed_fence`/`scanline_at` exports (M4). Gate 6 is VsyncLocked
only: immediate flips are refused here and at the flip-chain deny
gate (M7, R-G61 edit 5).

---

## 1. What dxgkrnl expects when a full-WDDM adapter flips (public contract)

**[A]** All statements in this section are from the named public Learn
pages (retrieved 2026-02, exact page names in quotes).

### 1.1 The flip-completion notify chain

**[A]** "DXGK_FLIPCAPS" / "DXGKDDI_SETVIDPNSOURCEADDRESS" / "DXGKCB_NOTIFY_INTERRUPT":

- When the adapter advertises the MMIO-based flip
  (`DXGK_FLIPCAPS.FlipOnVSyncMmIo`, bit 1 of the 32-bit `Value`,
  `0x2`), `DxgkDdiSetVidPnSourceAddress` **is called at DIRQL for flip
  purposes** and the driver "must program the DAC and start scanning
  out, at the following vertical sync, the primary surface whose address
  is specified in the `PrimaryAddress` member"; "After the vertical
  sync, the driver should notify the GPU scheduler to report the
  effective scan address by calling the `DxgkCbNotifyInterrupt` function
  with the `DXGK_INTERRUPT_CRTC_VSYNC` value", followed by
  `DxgkCbNotifyDpc` ("The driver must follow the call to
  DxgkCbNotifyInterrupt with a call to the DxgkCbNotifyDpc function").
  Supporting `FlipOnVSyncMmIo` also obliges `DxgkDdiPresent` to accept
  flip presents with a NULL `pDmaBuffer` (no DMA buffer generated).
- "DXGK_INTERRUPT_TYPE" `DXGK_INTERRUPT_CRTC_VSYNC = 3`: "A scan out is
  completed. ... The display miniport driver notifies with this
  interrupt type after video hardware entered into the vertical retrace
  period, and the pending flip address was latched into the DAC and
  scanned out. The display miniport driver is **not required to report
  this interrupt after the operating system calls the driver's
  DxgkDdiControlInterrupt function to disable** the interrupt type;
  however, the driver **must resume reporting after** the operating
  system calls the driver's DxgkDdiControlInterrupt function again to
  enable the interrupt type."
- "DXGKARGCB_NOTIFY_INTERRUPT_DATA": for type 3 the driver fills
  `CrtcVsync { VidPnTargetId, PhysicalAddress, PhysicalAdapterMask }`.
  `PhysicalAddress` is "the physical address of the displaying
  buffer. When monitor visibility is off, the operating system still
  expects a non-NULL physical address. This address should be set to the
  physical address that the pixel pipeline would read from if visibility
  were on." (Repo pin: the single path is source `0` → target `0x100`,
  `dxgk_ddi_is_supported_vid_pn`.)
- "DXGKCB_NOTIFY_INTERRUPT": call at interrupt level (DIRQL — "some
  IRQL between DISPATCH_LEVEL and PROFILE_LEVEL, not inclusive"),
  typically from `DxgkDdiInterruptRoutine`; with MSI-X, notify from a
  fixed message number reported in `DXGK_DRIVERCAPS.
  InterruptMessageNumber`. **Ordering rule:** "the driver should report
  DMA-type interrupts before a CRTC-type interrupt". "After the display
  miniport driver calls DXGKCB_NOTIFY_INTERRUPT but before the driver
  exits its ISR, the driver must queue a deferred procedure call (DPC)
  by using the DxgkCbQueueDpc function."
- "DXGKCB_QUEUE_DPC": one DPC per device at a time; a second call
  "will not have any effect and will return FALSE" (benign); it invokes
  `DxgkDdiDpcRoutine` at DISPATCH_LEVEL, where the driver calls
  `DXGKCB_NOTIFY_DPC` so the scheduler processes the event at DPC time.
- "DXGKARGCB_NOTIFY_INTERRUPT_DATA" Remarks: the standard arm is
  fill → `DXGKCB_SYNCHRONIZE_EXECUTION` → notify inside the
  miniport-implemented `SynchronizeRoutine` at DIRQL (this is the
  `dirql_notify_hw_vblank` shape of `docs/VBLANK_KERNEL_WIRING_SPEC.md`
  §3/§6).

### 1.2 When the retrace must be reported

**[A]** "DXGKDDI_CONTROLINTERRUPT" (v1): "Currently, the Microsoft
DirectX graphics kernel subsystem specifies only the
`DXGK_INTERRUPT_CRTC_VSYNC` interrupt type in the InterruptType
parameter. A call to DxgkDdiControlInterrupt to enable the
DXGK_INTERRUPT_CRTC_VSYNC interrupt type indicates for the driver to
control vertical retrace interrupt. **During every vertical retrace
period and immediately after the primary surface address specified in
the DAC register is latched and scanned out, the interrupt should be
triggered and reported.**" The driver must return
`STATUS_NOT_IMPLEMENTED` for any other type (v1). "DXGKDDI_CONTROLINTERRUPT2"
adds `DXGK_CRTC_VSYNC_STATE`
(`DXGK_VSYNC_ENABLE = 0`, `DXGK_VSYNC_DISABLE_KEEP_PHASE = 1`,
`DXGK_VSYNC_DISABLE_NO_PHASE = 2`); only one of v2/v3 is used per
adapter lifetime; `DXGK_DRIVERCAPS->IndependentVidPnVSync` must be 0
unless v3 ("DXGKDDI_CONTROLINTERRUPT3", per-VidPn-source control,
WDDM 2.7+) is implemented — otherwise "the OS will fail adapter
initialization".

**[A]** The OS-side modulation of reporting: "Saving Energy with VSync
Control" — with `VSyncPowerSaveAware`, vsync interrupt counting turns
off after 10 idle vsync periods (≈160 ms at 60 Hz) and resumes with
activity; "Hardware flip queue" (WDDM 3.0,
`DXGKDDI_SETINTERRUPTTARGETPRESENTID`): `InterruptTargetPresentId`
`UINT64_MAX` = no vsync interrupt required, `0` = every vsync, else
"interrupts are raised if the currently scanned PresentId >=
InterruptTargetPresentId", and disables via ControlInterrupt keep
interrupts off regardless of target PresentId. (This adapter is WDDM
2.6 / no HW flip queue — `docs/PRESENT_HANG_AUDIT.md` — so the simple
ControlInterrupt enable/disable semantics in §1.1–1.2 are the binding
ones.)

### 1.3 Mode programs vs flips

**[A]** "DXGKDDI_SETVIDPNSOURCEADDRESS" / "DXGKARG_SETVIDPNSOURCEADDRESS":
`ContextCount == 0` marks a display-mode switch; `ContextCount > 0` a
flip (the contexts that contributed). Flags: `ModeChange`,
`FlipImmediate` ("flip ... occurs without vertical sync"),
`FlipOnNextVSync`. A `FlipImmediate` from dxgkrnl requires the
`FlipImmediateMmIo` cap ("DXGK_FLIPCAPS" bit 3, `0x8`) — not advertised
here (only `0x2` is; `src/nvidia/src/rmapi/mod.rs:1878-1883`).
"DXGKDDI_SETVIDPNSOURCEADDRESS" also says: "The display miniport
driver's DxgkDdiSetVidPnSourceAddress function **should record the
address that is being flipped to in the graphics adapter object**" and
warns that failing a `SharedPrimaryTransition` flip with
`STATUS_INVALID_PARAMETER` means "the operating system will not
seamlessly fail back to composition mode, and presentation will be
incorrect" — i.e. **failing flips is not a benign fallback**.

## 2. What a full-WDDM adapter MUST do so flip waits complete

**[D]** Synthesis of §1 as obligations on this adapter (all currently
KMD-lead/gate-5 work; the pure model `flip_completion_model` encodes
the decision logic):

1. **Advertise exactly the flips that can complete.** `FlipCaps` today
   = `0x2` only (`FlipOnVSyncMmIo`), `MaxQueuedFlipOnVSync = 1`
   (`src/nvidia/src/rmapi/mod.rs:1878-1883`): every queued flip must be
   completable by a `CRTC_VSYNC` notify reporting its latched address.
   No `FlipImmediateMmIo`, no `FlipOnVSyncWithNoWait`, no HW flip
   queue → no flip may be accepted whose completion needs anything
   else. Gate 6 is VsyncLocked only (ruling M7): the model refuses
   `FlipImmediate` events for exactly this reason, and the flip-chain
   deny gate (`flip_chain_model::FlipChainError::ImmediateNotAdvertised`,
   R-G61 edit 5) refuses them independently — the two denials must
   not drift (cross-ref comment at the refusal site).
2. **Program the DAC / EVO plane at `DxgkDdiSetVidPnSourceAddress`**
   (DIRQL flip path) and record the address ("should record the address
   that is being flipped to").
3. **On each real retrace while `CRTC_VSYNC` is enabled, notify
   unconditionally**: `DxgkCbNotifyInterrupt{type 3, VidPnTargetId,
   PhysicalAddress = latched scanout address}` (via
   `DxgkCbSynchronizeExecution`) + `DxgkCbQueueDpc`, then
   `DxgkCbNotifyDpc` in the DPC. The vblank notification is
   unconditional-when-enabled because the retrace is real ("DXGKDDI_
   CONTROLINTERRUPT": every retrace, every latch); **flip completion is
   conditional** on the notified address matching the flip the OS
   queued — the split `docs/PRESENT_HANG_AUDIT.md` prescribes and
   `vblank_notify_model::hardware_vblank_proven` enforces (notifier
   `Finished` + tracked address + retrace anchor, OQ-3).
4. **Honor the disable/resume rule**: reporting may stop while
   disabled; it MUST resume (with the same notify content) on
   re-enable. Hardware latching does not stop while disabled — the
   model's `LatchedAwaitingNotify` state covers "hardware retired the
   flip, OS not told yet", and the next enabled retrace's notify
   (effective scan address) completes the OS view.
5. **Report DMA-type interrupts before CRTC-type** when several are
   reported in one ISR pass ("DXGKCB_NOTIFY_INTERRUPT").
6. **`DxgkDdiGetScanLine`** ("DXGKDDI_GETSCANLINE") answers from the
   real raster (PASSIVE_LEVEL, pageable); per
   `docs/PRESENT_HANG_AUDIT.md` F6 it must freeze rather than
   synthesize motion when no vblank source ticks — a moving line
   without retraces is a second fake-vblank source.

## 3. What happens when flip completions never arrive (the user's symptom)

**[O]** Observed (relayed in `docs/PRESENT_HANG_AUDIT.md`,
`docs/DWM_SESSION_MODEL.md`, `docs/ACTIVATION_FAILURE_AUDIT.md` R1):
desktop visible, mouse works, `explorer.exe` Application Hang 1002, no
bugcheck, no TDR; ~29,920 `SetVidPnSourceVisibility(FALSE)` calls, all
FALSE; `QueryCurrentFence` stuck at 0 pre-fix; DMA completions healthy.

**[D]** Mechanism, in contract terms: DWM composes with flips
("DXGKDDI_SETVIDPNSOURCEADDRESS": "When the DWM is running, the DirectX
graphics kernel subsystem flip-synchronizes when a vertical sync
occurs"). With `FlipOnVSyncMmIo` advertised, dxgkrnl's flip wait is
completed by the `CRTC_VSYNC` notify carrying the latched address
(§1.1). If that notify never comes:

- the flip wait stays pending **unbounded** — and, unlike a GPU-work
  timeout, there is no TDR: TDR bounds *executing* GPU work
  (`TdrDelay`), and after the wait starts no work is outstanding, so
  the scheduler sees an idle GPU and a waiting thread. The signature is
  an application hang with an idle GPU, exactly `[O]` above
  (`docs/DWM_SESSION_MODEL.md` models this as the unbounded
  `FlipVblank` wait; UNVERIFIED against a live DWM trace, `[D]`).
- with flip completion impossible, DWM's retry loop surfaces as the
  FALSE-only visibility flood and explorer's synchronous composition
  wait hangs (`[O]`; which exact user-mode wait is
  UNVERIFIED — `docs/DWM_SESSION_MODEL.md` UNVERIFIED items).
- R1 also notes the raster freeze: `GetScanLine` frozen (no vblank
  ticks) removes the other progress signal dxgkrnl could observe.

**[A]** VM #153 (repo evidence, `[VM]`): setting `FlipCaps = 0` (no
flip capabilities at all) made **adapter start fail**
(`CM_PROB_FAILED_POST_START`; comment at
`src/nvidia/src/rmapi/mod.rs:1878-1883`). The public pages above do not
document a FlipCaps minimum for start, so why FlipCaps=0 breaks start
is **UNVERIFIED from public docs** — the observation stands as repo
`[VM]` evidence, and `FlipOnVSyncMmIo` is load-bearing.

**[A]** `DXGK_INTERRUPT_DISPLAYONLY_PRESENT_PROGRESS` +
`DXGK_PRESENT_DISPLAY_ONLY_PROGRESS_ID {COMPLETE, FAILED}`
("DXGKARGCB_PRESENT_DISPLAYONLY_PROGRESS") exist **only for the
display-only model** (KMDOD, "DriverEntry of Display Miniport Driver
Function"); a full-WDDM adapter has no present-progress notify of this
kind. `DXGK_INTERRUPT_DISPLAYONLY_VSYNC` (repo pin: type 5,
`kernel-wddm/src/dxgk/kmdod/vsync.rs:21`) likewise serves KMDOD only.

## 4. The pure model (`flip_completion_model`) — what it proves

**[V]** `src/nvidia/src/gpu/display/flip_completion_model.rs` (+ tests)
composes `VblankNotifyChain` (the kernel-truth oracle; every DDI event
is routed through it) and adds the OS-side wait bookkeeping. Inputs are
the DDI event sequence: `SetVidPnSourceAddress` (mode program / flip /
refusals; carries the flip-chain allocator's `flip_token` (M5) and the
surface `format` from the payload (M15) — the model mints no ids),
`ControlInterrupt{,2,3}` enable-disable per source, `HardwareVblank`
(G5-4 ISR event with the `hardware_vblank_proven` evidence triple),
`SoftwareTimerTick`, `GetScanLine`, `DpcDrained`, `TdrTick`. This
module defines the proof conditions for the M1 accepted event
(`hardware_vblank_proven`: EVO UPDATE completion-notifier `Finished` +
address match + retrace timing anchor); the kernel builds the single
`HardwareVblank{ts_ns, vsync_boundary, proven_address}` value from an
accepted event and hands it to `flip_chain_model::on_hardware_vblank`
— there is no second completion path. Proven invariants (unit +
seeded fuzz, `[V]`):

1. **Every OS-visible flip completion comes only from a
   hardware-sourced vblank latch.** A flip reaches
   `CompletedNotified` only via a `HardwareVblank` event the chain
   accepted (`hardware_vblank_proven`: EVO UPDATE completion-notifier
   `Finished` + address match + retrace timing anchor). Differential
   recount: cumulative model counters == chain `NotifyInterrupt`/
   `CompleteFlip` op counts over the same stream.
2. **No stale proof authorizes a flip (G5-7 A1, flip-scoped by
   OQ-W1; shed-retry by R2).** The `Finished` snapshot's
   `present_count` binds the record to the flip it proves. The model
   gate runs only while a `Pending` flip would latch/retire; the
   authoritative chain gate is `VblankNotifyChain`'s two serial
   baselines (`ChainError::StaleNotifier`,
   `docs/OQ_W1_STALE_NOTIFIER_PROOF.md`): **accepted** (only a proof
   that actually retires a flip advances it; an equal record is a
   replay and sheds) and **observed** (every fresh record seen while a
   flip is pending advances it, including records later shed by the
   address/timestamp/storm gates; a retry of the newest observed record
   is fresh, so a shed does not burn the only proof). A count
   serial-older than the observed record (distance ≥ 128) is stale.
   Replays and older snapshots can never complete a later flip,
   including on A→B→A chains where the address repeats. Fresh counts
   the chain sheds for other reasons advance the observed tracker, so
   no false-stale verdict follows a shed gap; the accepted baseline
   stays put, so the shed record is retryable. Idle retraces may reuse
   the last record, so enabled `CRTC_VSYNC` keeps flowing between
   presents (a per-retrace rule would starve DWM's waits). `arm_head`
   and the S1b `note_notifier_rearmed` hook clear both baselines (a new
   proof epoch); `disarm` alone preserves them. Pinned by the
   un-ignored A1 and chain-level counterexamples plus
   replay/older/wrap/shed-retry/re-arm/steady-state unit tests.
3. **No completion without scanout proven.** A shed retrace
   (`AddressMismatch`, `UpdateNotComplete`, `HeadNotRunning`,
   `NoVblankSource`, storm, stale-count) advances nothing; flips
   wait intact; `hw_vblank_shed` + `last_shed` (+ `stale_proof_shed`
   for A1 sheds, which never reach the chain) name it.
4. **No synthetic events.** `SoftwareTimerTick` is asserted to change
   nothing (counters, raster, flip states) — the R1 regression guard;
   `notify_emitted <= hw_vblank_accepted` at all times.
5. **Bounded behaviour.** Every flip is always in a named state
   (`Pending` / `LatchedAwaitingNotify` / `CompletedNotified` /
   `FailedHonest`) and every open wait in a named verdict:
   `Progressing` (hardware path exists) or
   `HeldSilentHang{reason ∈ {NoSourceArmed, HeadNotRunning,
   InterruptsDisabled}, held_ms}` — the DWM-stall state made explicit,
   never simulated. `held_ms` saturates at `HELD_MS_SATURATION`; no
   unbounded/unnameable state exists. Disable-while-flipping latches
   hardware but keeps the OS wait (contract §1.1 resume rule);
   re-enable + next retrace completes it. Reset-abandoned waits
   report `AbandonedOnReset{failed}` (G5-7 A8: terminal, counted,
   closed — agreeing with the flip-chain's
   `CompletionKind::FailedHonest` close), never a silent hang.
6. **No silent loss (C-23).** The model never accepts a flip it
   cannot track: when every slot holds a non-terminal flip, the
   program is refused with the typed back-pressure class
   `TrackerFull` (counted in `tracker_full_refusals`) BEFORE the
   chain queues anything, so the two layers cannot diverge. Only
   terminal slots (`CompletedNotified` / `FailedHonest`, both
   counted) are ever recycled; `FailedHonest` slots recycle so a
   post-disarm re-arm never deadlocks. Pinned by the un-ignored
   C-23 reproducer plus all-latched, mixed-terminal, and
   failed-recycle neighbour tests.
7. **Determinism.** Seeded replays are byte-identical
   (`encode_state`).

Guest-evidence rehearsal (`fuzz_flip_completion_...guest_evidence_holds`):
flips into a source-less adapter stay `HeldSilentHang{NoSourceArmed}`
through software-tick floods and TDR ticks past `TdrDelay` (2000 ms
default, `[A]` `docs/DWM_SESSION_MODEL.md`) — no notify, no completion,
no TDR rescue. Healthy rehearsal: armed+running+enabled path completes
every flip on the first matching retrace and never holds.

Fuzz registration: `src/nvidia/tests/fuzz_flip_completion.rs`
(`fuzz_flip_completion_random_op_sequences`: 2048 seeded runs x ≤44 ops
with per-step invariants + differential chain recount + replay
equality; plus the two fixed rehearsals). Registered in
`tools/run_fuzz_suite.sh` and `docs/FUZZ_SUITE.md`.

## 5. KMD wiring spec (for the KMD lead; nothing here edits kernel-wddm)

**[D]** The contract lands through the G5-4 ISR/DPC chain already
specified in `docs/VBLANK_KERNEL_WIRING_SPEC.md` (§1 registers, §2
ISR, §3 DPC, §4 ControlInterrupt, §5 head→source→target, §6 auditor
compliance, §7 timer cutover), with the sole `VblankNotifyChain`
owner being the kernel `vblank_chain` (M2; `kernel-wddm/src/
vblank_chain.rs` pending G6-11, not on `main` yet).
Flip-completion-specific hooks, at current `main 3497795` line
numbers (read-only anchors):

| DDI / hook | Anchor | Contract obligation |
|---|---|---|
| `DxgkDdiSetVidPnSourceAddress` | `kernel-wddm/src/dxgk.rs:2847` (`flip_primary` :2865, `present_gate.consult_kick` in `dxgk/kmdod/present_gate.rs:99`, `present_gate.note_address` in `dxgk/kmdod/present_gate.rs:158`) | On the DIRQL flip path: record the address (done: `note_address`), program the DAC/EVO plane (gate 5), and let the DPC complete the flip via the chain — never complete it inline at the DDI. |
| `DxgkDdiSetVidPnSourceAddressMpo3` | `kernel-wddm/src/dxgk.rs:2915` | Single plane (`query_hw_caps`): MPO3 flips beyond plane 0 stay refused. |
| `DxgkDdiSetVidPnSourceVisibility` | `kernel-wddm/src/dxgk.rs:2953` | Blink rule: visible requires a latched nonzero address; blank-all honest (R4 fix). |
| `DxgkDdiGetScanLine` | `kernel-wddm/src/dxgk.rs:3164` | Answer the chain-driven raster; frozen = no vblank arrived (`ScanDiv` tripwire); never per-call motion. |
| `DxgkDdiControlInterrupt` | `kernel-wddm/src/dxgk.rs:6226` (v2 :3213, v3 :3250) | Record per-source `CRTC_VSYNC` enable into the chain; v1 must refuse non-CRTC types (`STATUS_NOT_IMPLEMENTED`); program the EN word on the armed head (§4 of the wiring spec); never start a software timer on the full-WDDM path. |
| `DxgkDdiInterruptRoutine` | `kernel-wddm/src/dxgk.rs:6708` | Claim the display stall vector; latch DISPATCH/STAT; ack EVT; enqueue the ring (`docs/VBLANK_KERNEL_WIRING_SPEC.md` §2). |
| `DxgkDdiDpcRoutine` | `kernel-wddm/src/dxgk.rs:6722` | Drain the ring; `hardware_vblank_proven` at the DIRQL notify; `DxgkCbNotifyInterrupt{CRTC_VSYNC, target 0x100, proven address}` + `DxgkCbQueueDpc`; pair `CompleteFlip` by address; `note_dpc_drained`. After accept, build the single `HardwareVblank{ts_ns, vsync_boundary, proven_address}` (M1/M3, QPC→ns at this edge) for `flip_chain_model::on_hardware_vblank`. |
| FlipCaps | `src/nvidia/src/rmapi/mod.rs:1878-1883` (`fill_driver_caps_baseline`) | `0x2` only; revisit only with a real DIRQL flip + null-DMA present (per the in-file comment and `[VM]` #153). |
| `DxgkDdiPresentToHwQueue` | (submit lane, R6) | Must not signal work it did not do (`docs/ACTIVATION_FAILURE_AUDIT.md` R6). |
| Back-pressure (`TrackerFull`, C-23) | model consult before queue | KMD maps the class to a DDI error status (retry or fail the present; never invent a completion). Ordering: if the flip-chain staged a token first (M5 mint order), the KMD MUST cancel it on a verdict refusal so no token sits queued-but-untracked (it retires `Cancelled`, never silently). KMD-lead wiring; e2e pin is a follow-up once the consult order is fixed. |
| Notifier proof binding (OQ-W1) | `kernel-wddm/src/vblank_chain.rs` `publish()`, `drain_one()`, `note_flip()`, `note_notifier_snapshot()` | Surface `FlipChain::head_queued()` through `VblankNotifyChain::set_flip_retire_pending` and the published `ProofSnapshot.flip_retire_pending`; resample the completion record per retrace and re-arm before each flip's UPDATE. Without this feed the KMD path stays status-only (the core rule only sees the pure model's presenter queue). Spec: `docs/OQ_W1_STALE_NOTIFIER_PROOF.md` §6. |

**Auditor rule (unchanged, shrink-only):** the new notify site must
classify `hardware_sourced` with types `[3]` under
`tools/audit_synthetic_events.py` (depth-0 MMIO read in the DIRQL
callback; `const INTERRUPT_CRTC_VSYNC: u32 = 3` in a NEW file, NOT
`kmdod/vsync.rs`; name it `dirql_notify_hw_vblank`, not `sync_notify*`
— `docs/VBLANK_KERNEL_WIRING_SPEC.md` §6). The display-only timer
(`kmdod/vsync.rs`, type 5) remains the ONLY allowlisted software
source; `tools/synthetic_events_baseline.json` may only shrink. After
wiring, regenerate `docs/SYNTHETIC_EVENTS_AUDIT.md` with the generator
(never hand-edit); any `synthetic_event`/`unknown_type` verdict is a
stop-ship wiring bug.

## 6. Ranked minimal honest mitigation until hardware vblank exists (what the user needs NOW)

**[A]/[D]** Goal: stop explorer/DWM hanging when the full-WDDM driver
activates, without inventing hardware events (forbidden by
`docs/SYNTHETIC_EVENTS_AUDIT.md` and §1 honesty). Ranked, with the
public-doc basis for each:

**M1 — Do not put the desktop on the full-WDDM adapter yet (zero code,
recommended now).** Keep the boot/display driver as the Microsoft Basic
Display Adapter (or the previous working driver) until gate 5 proves
scanout. Public-doc basis: a KMDOD that does not implement VSync
control "must not implement either DxgkDdiControlInterrupt or
DxgkDdiGetScanLine" and then "**the DirectX graphics kernel subsystem
simulates values of VSync interrupts and scan lines based on the
current mode and the time of the last simulated VSync**" ("Saving
Energy with VSync Control", Display-Only VSync Requirements) — i.e.
the one OS-documented mode where Windows itself sources vsync without
hardware events from the driver. No flip waits pend on our adapter;
explorer/DWM run on the simulating driver. This is the fastest,
contract-cleanest stop for the user's symptom. (The adapter may still
be exercised read-only or as a render device, but not as the DWM
display path.)

**M2 — Withhold the display path from THIS adapter until scanout is
proven (small honest KMD change).** Report the child target
unconnected (`DxgkDdiQueryChildStatus` → not connected) or arm the
`hardware_vblank_proven`-success sticky flag only after the first
proven hardware vblank latch: until then dxgkrnl builds no VidPN
topology for the target, sends no `SetVidPnSourceAddress`, and no flip
wait can pend. `FlipCaps` stays advertised (start-safe per `[VM]`
#153); allocation/render/submit DDIs keep working, so the adapter
remains usable as a render node. Basis: "DXGKDDI_QUERYCHILDSTATUS" —
topologies are built from connected targets; "DXGKDDI_ISFEATUREENABLED"
n/a. UNVERIFIED: whether dxgkrnl tolerates connected→unconnected
transitions on a hotpluggable DisplayPort child without a surprise
(`docs/CHILD_MODEL.md` hotplug rules cover the model side; the OS-side
behavior needs one `[VM]` run to confirm) — and whether DWM then
silently falls back to the remaining display driver.

**M3 — Fail flips honestly at the DDI (smaller code, worse UX, doc-
warned).** Return an error status from `DxgkDdiSetVidPnSourceAddress`
for context flips while no completion path exists, so dxgkrnl never
pends a wait. The public page explicitly warns the cost: "such a
failure is not expected ... the operating system will not seamlessly
fail back to composition mode, and presentation will be incorrect"
("DXGKDDI_SETVIDPNSOURCEADDRESS", SharedPrimaryTransition). Ranked
below M2 because the documented outcome is broken presentation rather
than a clean fallback.

**M4 — REJECTED: `FlipCaps = 0`.** Observed to fail adapter start
(`CM_PROB_FAILED_POST_START`, `[VM]` #153, `src/nvidia/src/rmapi/mod.rs:
1878-1883`); not doc-provable why (UNVERIFIED); also
"DXGK_FLIPCAPS" requires supporting at least immediate flip and flip
interval one for any flip-capable path.

**M5 — REJECTED: software vsync / timer-driven `CRTC_VSYNC` on the
full-WDDM path.** This is the historical F1 bug (constant
`0x1000` address notify) and a `synthetic_event` violation by the
repo's own auditor — the only allowlisted software source is the
display-only DDI vsync (`docs/SYNTHETIC_EVENTS_AUDIT.md`), and only on
a display-only path. Windows itself only simulates vsync for KMDODs
without VSync control (M1's basis), never for a full-WDDM KMD.

**What the WDK does NOT offer (so nobody wastes a run on it):** no
documented way to keep `FlipOnVSyncMmIo` advertised while telling
dxgkrnl "flips will never complete" (no "flip-pending" honest-fail
notify type; `DXGK_INTERRUPT_DISPLAYONLY_PRESENT_PROGRESS` is
KMDOD-only; no documented FlipCaps=0 start). Marking any of those
"probably fine" would be a guess — UNVERIFIED.

## 7. UNVERIFIED items (never guessed)

- Why `FlipCaps = 0` fails adapter start (repo `[VM]` #153 evidence
  only; not derivable from the public pages read). UNVERIFIED.
- Whether dxgkrnl accepts connected→unconnected child transitions
  cleanly (M2's OS-side behavior) — needs one `[VM]` observation.
  UNVERIFIED.
- Whether DWM's flip wait is exactly the modeled unbounded wait (no
  live DWM trace in this ticket; `[O]` signature matches,
  `docs/DWM_SESSION_MODEL.md` UNVERIFIED items carry). UNVERIFIED.
- Numeric `DXGK_INTERRUPT_DISPLAYONLY_VSYNC = 5` and
  `DXGK_INTERRUPT_DISPLAYONLY_PRESENT_PROGRESS` values: repo-pinned
  (`kmdod/vsync.rs:21`) / symbolic here respectively; the Learn page
  highlights retrieved do not state them. UNVERIFIED from public pages.
- `DXGKARGCB_NOTIFY_INTERRUPT_DATA` CRTC-arm byte offsets in the
  notify buffer (OQ-W1 in `docs/VBLANK_KERNEL_WIRING_SPEC.md`):
  must be pinned from WDK headers before kernel wiring. UNVERIFIED.
- Live ISR/notify behavior (`[VM]`/`[H]`): nothing in this ticket ran
  on a VM or hardware; all evidence is `[A]`/`[D]`/`[V]`. UNVERIFIED.
