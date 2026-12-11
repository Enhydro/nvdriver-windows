# GA10x hardware vblank path under GSP-RM (gate 5, G5-4)

**[A]** Static analysis of open sources only. No VM execution (`[VM]`),
no hardware execution (`[H]`). This document answers, from
`open-gpu-kernel-modules` (MIT), `linux-nouveau` (MIT), and clean-room
repo files, how a REAL head vblank event reaches the host on GA10x
(GA104 target) when GSP-RM owns display, and records the honest
mechanism(s) available to the WDDM miniport as pure, tested model
code. Deductions are marked **[D]**; offline unit/fuzz proofs `[V]`.
Open questions are listed explicitly at the end and are never guessed
at. **[A]**

Ticket: G5-4. Baseline: `main 8a2b5c7`. No `kernel-wddm` file is
modified here; the proposed kernel wiring is listed for the KMD lead.

Follow-up: [docs/VBLANK_KERNEL_WIRING_SPEC.md](VBLANK_KERNEL_WIRING_SPEC.md)
precise ISR/DPC/register/auditor wiring spec (still no kernel
edits), plus the modeled-but-dormant GSP-RM-event fallback
(`DisplayIrqOwnership` / `DisplayIrqRouter` /
`classify_rm_vblank_event` in `irq_demux_model.rs`): GA104
resolves to `HostDirectPdisp`; `GspRmEvents` is never selected
until OQ-1 closes with new open evidence.

## Verdict (read this first)

**[D]** Three candidate mechanisms exist in the open sources. Only one
is honest for a from-scratch WDDM miniport at gate 5:

| # | Mechanism | Verdict |
|---|-----------|---------|
| 1 | Host ISR on the PDISP head-timing interrupt (`DISPATCH`/`STAT`/`EVT`, ack `0x2`), routed as a host stall vector | **Primary.** Proven host-owned under GSP-RM by nouveau (`tu102.c` comment + `ga102.c` GSP binding); register-identical to the RM ISR path. Implemented as pure code in this ticket. |
| 2 | RM event/notifier callbacks (`NV9010_VBLANK_CALLBACK`, `NVC370` RG-sem events, `NV9072_NOTIFY_ON_VBLANK`) | Rejected for gate 5: requires host-RM callback machinery (function-pointer callbacks invoked by RM, `NV01_EVENT` bindings) that only exists when RM runs on the host CPU. Under GSP-RM the firmware owns RM; the host has no proven delivery path for these. Tracked as a future option, see OQ-1. |
| 3 | RG-semaphore / completion polling from a passive thread | Fallback only. The repo already has `hw_completion_poller`; polling can observe flip completion but can never source `CRTC_VSYNC` (a poll cadence is not a retrace). |

**[D]** Consequences: `CRTC_VSYNC` (`DXGK_INTERRUPT_CRTC_VSYNC`, type 3)
is generated ONLY from mechanism 1 — a decoded `DisplayHeadVblank`
for an armed AND running head — carrying the ISR-latched scanout
address as `PhysicalAddress` and target `0x100` (source 0). Flip
completion pairs ONLY when that latched address equals the address
the retrace programmed. Everything else (spurious decode, storm,
unarmed/unrunning head, torn latch) fails closed. **[D]**

## (a) RM event / notifier path

**[A]** The open RM exposes three display-vblank notification APIs.
All three are consumed by code that runs against a host-side RM, and
all three bottom out in the same RM display-ISR service routine.

**NV9010_VBLANK_CALLBACK (`0x9010`).**
`class/cl9010.h:34-44` defines the alloc class with
`NV_VBLANK_CALLBACK_ALLOCATION_PARAMETERS { pProc, LogicalHead,
pParm1, pParm2 }` (`pProc` is an `OSVBLANKCALLBACKPROC` function
pointer, `class/cl9010_callback.h`). nvkms allocates one object per
head under its subdevice handle in `nvRmAddVBlankCallback`
(`nvidia-modeset/src/nvkms-rm.c:5286-5317`), enabled at modeset by
`EnableVBlankCallbacks` (`nvidia-modeset/src/nvkms-modeset.c:2074`)
and removed by `nvRmRemoveVBlankCallback`. The RM side
(`nvidia/src/kernel/gpu/disp/vblank_callback/vblank_callback.c:54-108`)
validates the head, links a persistent low-latency callback, and
calls `kdispSetupVBlank`; the per-callback enable bit is flipped
without reallocating via `NV9010_CTRL_CMD_SET_VBLANK_NOTIFICATION
(0x90100101)` (`ctrl/ctrl9010.h:56-81`), whose header comment says it
exists for high-IRQL callers and that "The Windows Display Driver
for Cobalt requires this". Toggling enable re-syncs the head
interrupt state machine (`kheadReadVblankIntrState` /
`kheadWriteVblankIntrState`) or pauses notifications
(`vblank_callback.c:124-160`).

**NVC370 RG-sem events (`0xc3700901`).**
`ctrl/ctrlc370/ctrlc370event.h:90-100` defines
`NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION` with params/values inherited
from the generic `NV0073_CTRL_CMD_EVENT_SET_NOTIFICATION
(0x730301)` (`ctrl/ctrl0073/ctrl0073event.h:96-110`):
`{ subDeviceInstance, hEvent, event, action }` with
`DISABLE = 0 / SINGLE = 1 / REPEAT = 2`, requiring a bound
`NV01_EVENT`. nvkms registers ONE cross-head callback
(`nvRmRegisterRgInterruptCallback`, `nvkms-rm.c`, via
`nvRmRegisterCallback` + `NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION`
with `ACTION_REPEAT`) for `NVC370_NOTIFIERS_RG_SEM_NOTIFICATION`
(`class/clc370_notification.h:35`), then routes each
`NVC370_RG_SEM_NOTIFICATION_PARAMS { headId, rgSemId }` in
`RgVBlankDeferredWork` from hardware head to api head, keeping only
`rgSemId == NVKMS_VBLANK_INTR_SEMAPHORE_INDEX (5)`, and reads the
frame timestamp out of RG semaphore memory
(`rgSemaDma[head]`, GPU-timer domain converted with
`gpuCpuTimeDiff`, adjusted by `triggerToActiveOffsetNs`).

**NV9072_NOTIFY_ON_VBLANK (`0x90720101`).**
`ctrl/ctrl9072.h:58-84` is an out-of-band form of the `GF100_DISP_SW`
channel method, `{ data, bHeadDisabled }`. It is the oldest of the
three APIs (2007 header origin) and is not on the Ampere path
surveyed; recorded for completeness.

**RM display-ISR service (the common bottom half).**
`nvidia/src/kernel/gpu/disp/kern_disp.c:1180-1310`
(`kdispOptimizePerFrameOsCallbacks`) is the routine that turns
pending head interrupts into OS callbacks: per head it reads pending
RG-line interrupts (`kheadReadPendingRgLineIntr_HAL`), processes and
resets them, reads pending vblank (`kheadReadPendingVblank_HAL`),
resets it (`kheadResetPendingLastData_HAL` on the low-latency line,
`kheadResetPendingVblank_HAL` otherwise), bumps `VBlankCount`, and
invokes the OS callback inline (`osVblankCallback.pProc(pParm1,
pParm2)` — "Typically this is KMD's vblank callback function").
On Windows the aggressive path (`kdispHandleAggressiveVblank`,
"only compiled for Windows") runs this from the ISR and defers
per-head DPC work via a deferred-vblank head mask. The per-head
interrupt lifecycle is the `UNAVAILABLE -> AVAILABLE -> ENABLED`
state machine in
`nvidia/src/kernel/gpu/disp/head/kernel_head.c:239-420`
(`kheadReadVblankIntrState` / `kheadWriteVblankIntrState`), where
`AVAILABLE` means "head driving a display" and `ENABLED` programs
the hardware enable. **[A]**

**[D]** Why mechanism 2 is rejected for gate 5: every consumer above
is a host-CPU RM client (nvkms issues `nvRmApiAlloc`/`nvRmApiControl`
against host RM; the Windows KMD registers a host function pointer
that host RM calls back). Our miniport talks to GSP firmware RM over
RPC; no open source shows a host callback pointer or `NV01_EVENT`
being delivered through the GSP message queue to a third-party KMD.
Adopting mechanism 2 would require inventing that delivery, which is
exactly what gate 5 forbids. OQ-1 tracks what would unblock it. **[D]**

## (b) Direct display interrupt registers (host-owned under GSP-RM)

**[A]** GA102..GA107 dispatch to DISP v04.01
(`nvidia/generated/g_kernel_head_nvoc.c`, `kheadReadVblankIntrEnable`
table). For every non-zero disp generation,
`kheadReadPendingVblank` and `kheadReadPendingRgLineIntr` resolve to
the `_v03_00` register implementation, `kheadResetPendingVblank` to
`kheadResetPendingLastData`, and the enable read/write to `_v04_00`
on GA10x — so the v03 register map plus the v04 enable/STATE words
ARE the GA104 map:

| Register (per head `i`) | Offset | Access | Bits |
|---|---|---|---|
| `NV_PDISP_FE_RM_INTR_DISPATCH` | `0x611EC0` | R | bit `i` = head `i` timing pending (8 heads) |
| `NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING(i)` | `0x611C00 + 4*i` | R | 1 = `LAST_DATA` (vblank), 2 = `VBLANK` (panel replay only), 5/6 = `RG_LINE_A/B` |
| `NV_PDISP_FE_EVT_STAT_HEAD_TIMING(i)` | `0x611800 + 4*i` | W1C | write `0x2` = ack `LAST_DATA`; bits `16+i` (6x) = `RG_SEM` |
| `NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING(i)` | `0x611D80 + 4*i` | RW | bit 1 = `LAST_DATA` enable |
| `NV_PDISP_FE_CORE_HEAD_STATE(i)` | `0x612078 + 2048*i` | R | bits `9:8` `OPERATING_MODE`, `AWAKE = 2` = driving |

Header provenance: `published/disp/v03_00/dev_disp.h:217-247`
(DISPATCH/STAT/EVT + all bit values), `published/disp/v04_01/
dev_disp.h:46-57` (GA10x generation confirms the same STAT/EVT bases,
8 heads, 6 RG semaphores), `published/disp/v04_00/dev_disp.h:31-40`
(STATE + enable words). Sequence provenance:
`gpu/disp/arch/v03/kern_disp_0300.c:434-540` (DISPATCH bit first,
then STAT word; `LAST_DATA` is the vblank predicate except panel
replay; ack overwrites EVT with the single `RESET` bit) and
`gpu/disp/head/arch/v04/kernel_head_0400.c:43-78` (enable path
resets pending BEFORE setting the enable bit).

**Host ownership under GSP-RM is explicit in nouveau.**
`nvkm/engine/disp/tu102.c:119-180` states: "The GSP-RM display path
leaves head-timing (vblank) interrupts and their enables to us,"
then implements exactly the map above (`vblank_get`: ack `0x2` to
EVT, set EN bit 1; `vblank_put`: clear EN bit 1; `tu102_disp_intr`:
DISPATCH low 8 bits, per-head STAT bit 1, ack `0x2`).
`nvkm/engine/disp/ga102.c:147-165` binds GA102-under-GSP to
`.gsp.intr = tu102_disp_intr` / `.gsp.head = tu102_gsp_head`, and
`nvkm/subdev/gsp/rm/r535/disp.c` routes that handler through
`nvkm_gsp_intr_stall` + `nvkm_inth_add` — i.e. the head-timing
vector is a HOST stall interrupt (Ampere stall tree = leaf 6 per
`gpu/intr/arch/ampere/intr_ga100.c`), while HPD/`DP_IRQ` arrive as
RM device events (`NV2080_NOTIFIERS_HOTPLUG = 1`, `DP_IRQ = 7`,
`class/cl2080_notification.h:37-43`). MC engine indices:
`MC_ENGINE_IDX_DISP = 2`, `MC_ENGINE_IDX_DISP_GSP = 169`,
`MC_ENGINE_IDX_DISP_LOW = 181`
(`nvidia/inc/kernel/gpu/intr/engine_idx.h`). GA102 CPU-intr
top-level accessors live in
`gpu/intr/arch/ampere/intr_cpu_ga102.c` (every accessor "needs to
have a GSP equivalent accessing `NV_GSP_INTR_*`"). **[A]**

**[D]** Mechanism 1 is therefore available to the WDDM miniport
without any RM callback machinery: enable the CPU-intr/MSI-X stall
vector for display, and in the ISR latch DISPATCH, latch the set
heads' STAT words, decode `LAST_DATA`, ack each head's EVT word,
and queue one DPC item per head. The `DISP_GSP` engine index (169)
is presumably the firmware-side class nouveau leaves masked (the
`r535_disp` comment notes the high-latency instance-0 vector "is
left unhandled ... and without a handler it stays masked"); which
of the two vectors a from-scratch KMD must enable on GA104 is OQ-2.
**[D]**

## (c) How nvkms / nouveau consume vblank

**[A]** nvkms programs, per head, an RG release semaphore on the EVO
core channel (`EvoSetupVBlankRgSemaphoreInterruptC6`,
`nvidia-modeset/src/nvkms-evo3.c`; Ampere = EVO C6 per
`nvidia-modeset/src/nvkms-hal.c`, `ENTRY_NVD(C6, C6, &nvEvoC6)`):
`NVC67D_HEAD_SET_CONTEXT_DMA_RG_REL_SEMAPHORE(head, 5)` binds
semaphore 5 of 6 (`NVKMS_MAX_RG_SEMAPHORES_PER_HEAD = 6`,
`nvkms-types.h:2058-2059`), and
`NVC67D_HEAD_SET_RG_REL_SEMAPHORE_CONTROL(head, 5)` sets
`OFFSET = 0, PAYLOAD_32BIT, REL_MODE = WRITE_AWAKEN, RUN_MODE =
CONTINUOUS, RASTER_LINE = line`. Every frame at that raster line
the RG unit writes the semaphore (value + GPU timestamp) and the
AWAKEN surfaces as the `NVC370` RG-sem RM event consumed in (a).
Separately, per-head `NV9010` callbacks feed
`VBlankCallbackDeferredWork` (`nvidia-modeset/src/nvkms-modeset.c:
2008-2044`), which fans out to the per-api-head callback lists
(flip completion, vblank-sem writes in
`nvidia-modeset/src/nvkms-vblank-sem-control.c`, head-surface
callbacks). EVO flip programming interlocks the core/cursor/window
channels (`NVC37B/E_UPDATE ... INTERLOCK_WITH_...`,
`nvkms-evo3.c:2783-2892`) so semaphore/notifier release is
sequenced with the head update — the "sync object" completion the
ticket names. Vblank sync objects proper
(`NVKMS_MAX_VBLANK_SYNC_OBJECTS_PER_HEAD = 5`) are preallocated
only when `supportsSyncpts` (Orin path, `nvkms-rm.c:
nvRmAllocCoreRGSyncpts`), NOT on GA10x dGPU. Nouveau under GSP
skips all of this: `tu102_disp_intr` calls `nvkm_disp_vblank(disp,
head)` (`nvkm/engine/disp/base.c:63-65` → `nvkm_event_ntfy` →
DRM vblank handlers) directly from the host stall interrupt. **[A]**

## Implemented ISR -> DPC chain (pure code, `[V]`)

**[A]** `src/nvidia/src/gpu/irq_demux_model.rs` (head-timing layer)
and `src/nvidia/src/gpu/display/vblank_notify_model.rs` (notify
chain) now encode mechanism 1 end to end. The KMD keeps all BAR
reads/writes, MSI-X claiming, and WDK callbacks; the models decide
decode, ack descriptors, gating, mapping, and op order.

```text
MSI-X stall vector (display)
  -> ISR latches DISPATCH 0x611EC0 (+STAT 0x611C00+4*i for set bits)
  -> classify_head_timing: DISPATCH[i] AND STAT[i].LAST_DATA (or .VBLANK if panel replay)
  -> IrqRing::enqueue_head_timing (64 slots, sticky dropped_events on storm)
  -> ISR acks: EVT 0x611800+4*i <- 0x2 per decoded head (ack_head_timing)
  -> DPC dequeues DisplayHeadVblank{head}
  -> head -> source 0 -> target 0x100 (head_to_vidpn_source, target_for_source)
  -> VblankNotifyChain::hardware_vblank_latched(head, hw_latch):
       armed? running(AWAKE)? latch == expected? storm?
  -> NotifyPlan: NotifyInterrupt{CRTC_VSYNC=3, target 0x100, hw address}
                 + NotifyDpc [+ CompleteFlip{present_id, hw address}]
  -> DPC performs DxgkCbNotifyInterrupt/SynchronizeExecution/QueueDpc,
     drains take_completion, calls note_dpc_drained()
```

Fail-closed table (every row has a unit test + fuzz invariant):

| Case | Behavior |
|---|---|
| Spurious/foreign interrupt (empty decode) | `NotOurs`, zero events, zero ack descriptors |
| Torn latch (STAT set, DISPATCH clear) | Ignored, `NotOurs` |
| Non-vblank sub-event (RG line/sem only) | Ignored by the vblank decode |
| Head `>= 8` | No offset/ack descriptor (`None`) |
| Head not armed / wrong head | `NoVblankSource`, counters frozen |
| Head armed but not `AWAKE` | `HeadNotRunning`, counters frozen |
| ISR latch `!=` expected program address | `AddressMismatch` BEFORE any advance; flip not consumed |
| Interrupts disabled | Real retrace advances counters, emits nothing |
| DPC stalled (`>= STORM_LIMIT` undrained) | Whole retraces shed (`storm_dropped` sticky), flips wait intact |
| Ring full (ISR storm) | Excess vblanks counted in `dropped_events`, never panic |

`CRTC_VSYNC` is unconditional-when-enabled (the retrace is real);
`CompleteFlip` is conditional on the latch match — the split
`docs/PRESENT_HANG_AUDIT.md` prescribes, now enforced by
construction (`map_plan` + `expected_latch_address`). The legacy
model-local `DisplayVblank` event still maps to the CRTC kind for
compat but exposes NO head (`to_vblank_head() == None`), so the
notify chain cannot be reached without real head evidence.
`software_tick` remains a `&self` no-op: no timer path can notify.

Constants pinned from the open headers (all with `file:line`
provenance in the module docs): DISPATCH `0x611EC0`, STAT
`0x611C00`, EVT `0x611800`, EN `0x611D80`, STATE `0x612078`,
`LAST_DATA = 1`, `VBLANK = 2`, `RG_LINE_A/B = 5/6`, `AWAKE = 2`,
`MC_ENGINE_IDX_DISP/DISP_GSP/DISP_LOW = 2/169/181`,
`VBLANK_INTR_SEMAPHORE_INDEX = 5`. **[A]**

## Proposed kernel wiring (for the KMD lead; NOT implemented here)

**[D]** Ownership boundary: no `kernel-wddm` file is touched by this
ticket. Proposed hunks, for approval before anyone edits:

- `kernel-wddm/src/dxgk.rs` `dxgk_ddi_interrupt_routine`: claim the
  display stall vector; latch `DISPATCH`, latch set heads' `STAT`
  words; run `classify_head_timing` (panel-replay flag from the
  VidPN path, default false); write each `ack_head_timing` EVT
  descriptor; `enqueue_head_timing` into a driver-owned `IrqRing`;
  return nonzero iff `Claimed`. Cold path: latch each decoded
  head's `FE_CORE_HEAD_STATE` and feed `head_state_is_awake` into
  the chain's `set_head_running` (or cache per modeset + tear-down).
- `kernel-wddm/src/dxgk.rs` `dxgk_ddi_dpc_routine`: drain the ring;
  for each `DisplayHeadVblank{head}` map `head -> source ->
  target`, latch the scanout address at DIRQL
  (`DxgkCbSynchronizeExecution`), and run
  `hardware_vblank_latched`; perform each `NotifyInterrupt` via
  `DxgkCbNotifyInterrupt{CRTC_VSYNC, target, PhysicalAddress}` +
  `DxgkCbQueueDpc`; pair `CompleteFlip` by address before
  reporting; `note_dpc_drained` after the drain.
- `kernel-wddm/src/dxgk.rs` `dxgk_ddi_control_interrupt{,2,3}`:
  record per-source enables into `ControlInterruptState` AND the
  chain (`control_interrupt`); program the per-head EN word
  (`0x611D80 + 4*head`, bit 1) on enable — clearing pending via an
  EVT `0x2` write first, as RM and nouveau both do — and clear it
  on disable; never start a software timer on the full-WDDM path.
- `kernel-wddm/src/dxgk/kmdod/present_gate.rs` `tick_vblank`: drive
  from the `DisplayHeadVblank` DPC item (gate 5), never from the
  timer; keep the `take_completion` pairing by address.
- `kernel-wddm/src/dxgk/kmdod/vsync.rs`: unchanged (display-only
  timer stays display-only; the synthetic-events auditor keeps
  enforcing that it never reports type 3).
- `DxgkDdiGetScanLine`: keep reading the chain-driven raster;
  frozen raster = no vblank arrived (existing `ScanDiv` tripwire
  stays valid). **[D]**

## UNVERIFIED Items / Open Questions (never guessed)

- OQ-1 (RM-event delivery under GSP-RM): is there an open,
  host-reachable delivery path for `NV9010` callbacks or
  `NVC370`/`NV0073` `EVENT_SET_NOTIFICATION` events through the
  GSP message queue to a third-party KMD (queue format, doorbell
  vector, event demux)? Until one is found in open code,
  mechanism 2 stays rejected. UNVERIFIED.
- OQ-2 (vector selection): CLOSED as mechanism + lookup (G5-4c).
  No static vector number exists in open code by design: the KMD
  fetches `{engineIdx, pmcIntrMask, vectorStall, vectorNonStall}`
  per engine via `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE
  (0x20800a5c)` (host RM `intr.c:1107-1144`; nouveau GSP clients
  `r535_gsp_intr_get_table`), finds `engineIdx == DISP (2)` (a
  second DISP entry = low-latency inst 1), and decodes
  leaf/bit/subtree with `vector/32`, `vector%32`, `(vector/32)/2`
  (`dev_ctrl_defines.h:67-87`; encoded as `find_stall_vector` /
  `vector_to_leaf` / `vector_to_subtree`). GA102 VF tree: LEAF x8
  `0x1000`, EN_SET `0x1200`, EN_CLEAR `0x1400`, TOP `0x1600`,
  TOP_EN `0x1608`/`0x1610` (`ga102/dev_vm.h:26-60`); Ampere stall
  tree = leaf 6 (`intr_ga100.c`). `DISP = 2` is stable across open
  RM and nouveau r535/r570; `DISP_LOW`/`DISP_GSP` skew by RM
  version (181/169 vs 176/165, 163 in r535) and are not consumed
  by the host path. Residual: which of the two DISP entries the
  GA104 firmware grants (read the fetched table at bring-up;
  never assume) and multi-message MSI-X routing (OQ-W2).
- OQ-3 (scanout-address latch register): CLOSED as a negative
  result (G5-4c). No surface-address readback exists in surveyed
  open code: no PDISP BAR register (full v03/v04 published maps),
  no RM ctrl (`ctrl0073`/`ctrl5070` have no SURFACE_ADDRESS /
  SCANOUT query), no EVO QUERY method in nvkms, and nouveau reads
  only timing + raster (`gv100_head_state`/`rgpos`) while tracking
  the surface in software (DRM state) — as does nvkms, which
  explicitly notes the absence of a latch-detection mechanism for
  head updates (`nvkms-headsurface.c`, "rely on this callback
  arriving once per vblank"). The RG semaphore payload echoes the
  programmed release VALUE + timestamp (`nvgputypes.h`
  `NvGpuSemaphore`), never an address. The honest latch is
  therefore proven by three facts, encoded in
  `VblankNotifyChain::hardware_vblank_proven`: (1) the EVO UPDATE
  completion-notifier snapshot decodes `Finished` (16-byte
  records, HW 4B writes, polled BEGUN/FINISHED per
  `nvkms-sync.c` / `evo_notifier::decode_notifier`), (2) the
  software-tracked programmed address matches, (3) the `LAST_DATA`
  vblank arrived after submission (timing anchor).
- OQ-4 (panel replay on GA104): does the target panel path set
  panel replay (which would switch the predicate to STAT bit 2)?
  Default is `false` (LAST_DATA). UNVERIFIED against any DPCD/
  modeset evidence.
- OQ-5 (multi-head): heads 1..3 decode and ack in the model, but
  the miniport maps only the armed head to source 0. Whether
  `dxgkrnl` will ever enable a second VidPn source on this
  adapter, and its target id, is UNVERIFIED.
- OQ-6 (`DxgkDdiControlInterrupt2/3` exact Learn semantics and the
  `DXGK_INTERRUPT_*` numerics beyond 3/5) carries over from
  `docs/PRESENT_HANG_AUDIT.md`. UNVERIFIED.
- OQ-7 (live behavior): every sequence above is `[A]`/`[D]`/`[V]`
  only. First MSI-X claim, ack write, and `CRTC_VSYNC` notify
  need `[VM]` confirmation on the disposable VFIO rig before any
  `[H]` claim. UNVERIFIED.

## Verification (`[V]`)

**[V]** Host tests, all offline, no hardware:

- `src/nvidia/src/gpu/irq_demux_model/tests.rs`: DISPATCH+STAT
  decode (both-bits rule, ascending heads, torn-latch and RG-line
  rejection, empty/`1<<31` spurious), panel-replay predicate swap,
  all four offset helpers over `0..=u8::MAX` plus `None` past head
  7, `AWAKE` predicate truth table, ring FIFO + 200-snapshot storm
  accounting (`64` enqueued / `136` dropped, sticky), and
  head-evidence routing (`to_vblank_head`, CRTC kind, MC indices).
- `src/nvidia/src/gpu/display/vblank_notify_model/tests.rs`: all
  prior rules re-proven under the running gate, plus
  armed-but-not-running fail-closed (set/clear/re-arm),
  `hardware_vblank_latched` check-before-advance (mismatch freezes
  counters and preserves the queued flip; steady-state match),
  storm shed-and-recover (whole-retrace shed, flips wait intact,
  `note_dpc_drained` resumes, disabled path never trips), and the
  single `head -> 0 -> 0x100` mapping table.
- `src/nvidia/tests/fuzz_models.rs`:
  `fuzz_irq_head_timing_decode_properties` (512 seeded snapshots x
  both predicates: ascending/unique/evidence-backed heads, exact
  oracle recount, deterministic replay, ring accounting identity)
  and the extended `fuzz_vblank_notify_random_op_sequences` (new
  running-state + latched-path ops, frozen-on-error assertions,
  `notified <= vblank`, `pending <= STORM_LIMIT`, sticky storm
  monotonicity, deterministic replay).
- `first_modeset_model` gate-5 rehearsal updated to observe the
  head `AWAKE` after arming (its "zero notifies before the head
  runs" / "first real vblank is the sole source" assertions still
  pass).
