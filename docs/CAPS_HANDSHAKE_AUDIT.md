# Caps-handshake audit: explorer/DWM hang (desktop visible, mouse OK, AppHang 1002, no TDR)

Hand-written. `[A]` = static code read with file:line. `[D]` = public docs / repo docs.
`[V]` = host unit tests in `umd/nvdriver-umd` (no VM, no hardware). Nothing here
is a `[VM]` or `[H]` claim. UMD loading/INF branch is Pi-1's lane; this doc states
both branches but audits only the caps handshake and the UMD runtime.

Scope: what the KMD reports via `DxgkDdiQueryAdapterInfo`, what the pure-Rust UMD
reports via `GetCaps`/`CheckFormatSupport`/`CheckMultisampleQualityLevels`, which
DWM/hardware paths those caps select, and where the selected paths can wait forever
on this driver. The symptom set (frozen desktop, live mouse cursor, explorer
message-loop hang, no TDR) points at waits that never complete, not at faults.

## What each side reports

### KMD (`DxgkDdiQueryAdapterInfo`, [kernel-wddm/src/dxgk.rs](../kernel-wddm/src/dxgk.rs))

Answered types (`dxgk_ddi_query_adapter_info`, `dxgk.rs:3179`): `UMDRIVERPRIVATE`,
`DRIVERCAPS`, `NumPowerComponents` (0), `QuerySegment[234]`, `GpuMmuCaps`,
`PageTableLevelDesc`, `PhysicalAdapterCaps` (4 nodes, paging node 2, GpuMmuSupported),
`DisplayDriverCapsExt` (0), `QueryColorimetryOverrides` (zeroed), `NodePerfData`
(zeroed), `AdapterPerfData`, `AdapterPerfDataCaps`, `GpuVersion`, `WddmDeviceCaps`.
Unlisted types fall through to the default arm (not SUCCESS).

`fill_driver_caps_baseline` ([src/nvidia/src/rmapi/mod.rs](../src/nvidia/src/rmapi/mod.rs):1862) writes, among others:

| Offset | Value | Meaning |
|---|---|---|
| `+0x034` | 0 | `PresentationCaps` all clear |
| `+0x038` | 1 | `MaxQueuedFlipOnVSync = 1` |
| `+0x03C` | `0x2` | `FlipCaps = FlipOnVSyncMmIo` |
| `+0x040` | `0x1d` | `SchedulingCaps = MultiEngineAware\|PreemptionAware\|NoDmaPatching\|CancelCommandAware` |
| `+0x044` | `0x62` | `MemoryManagementCaps = DedicatedPagingEngine\|VirtualAddressingSupported\|GpuMmuSupported` |
| `+0x048` | 2 | dedicated paging node |
| `+0x04C` | 6 | `GpuEngineTopology.NbAsymetricProcessingNodes = 6` (3D, Copy, Paging, Compute, VideoDecode, VideoEncode) |
| `+0x150` | `0x2600` | `WDDMVersion = DXGKDDI_WDDMv2_6` |
| `+0x210/0x214` | 100/100 | graphics/compute preemption granularity `DMA_BUFFER_BOUNDARY` |
| `+0x218` | 1 | `SupportNonVGA` |
| `+0x238` | 1 | `SupportSurpriseRemoval` |

Node metadata (`fill_node_metadata`, `rmapi/mod.rs:1830`) exposes 7 ordinals
(3D, Copy, Paging, Compute, VideoDecode, VideoEncode, +1 spare Compute).

### UMD (`umd/nvdriver-umd`)

`GetCaps` ([adapter.rs](../umd/nvdriver-umd/src/adapter.rs):73) answers only
threading = 0, shader = 0, 3D-pipeline = `0b111` (FL 10_0/10_1/11_0); every other
type returns `DXGI_ERROR_UNSUPPORTED`. `CheckFormatSupport` (slot 95,
[device.rs](../umd/nvdriver-umd/src/device.rs):430) and
`CheckMultisampleQualityLevels` (slot 96, `device.rs:451`) report the compositor
format set honestly per [docs/UMD_SLOT_AUDIT.md](UMD_SLOT_AUDIT.md).
DXGI `Present` records into the device stream and rejects flip intervals above 4
([ddi_state.rs](../umd/nvdriver-umd/src/ddi_state.rs):629).

The UMD never calls back into the KMD: no `pfn*Cb` invocation exists anywhere in
`umd/nvdriver-umd/src/*.rs` (only the callback-table field declarations in
`abi.rs`), and it issues no `D3DKMTEscape`s. UMD-side waits on KMD completion are
therefore impossible by construction. `[A]`

## Ranked hypotheses

### H1. UMD present stream fills up, then every Present fails forever (UMD-side, fixed here)

Each device owns a fixed `CmdStream<1024>` (`ddi_state.rs:21`) that is only reset
on register/unregister (`ddi_state.rs:40-42,81,88,100`). Every `Present` appends a
16-byte record and nothing ever drains it, so after ~64 presents (fewer with other
records) `Present` returns `E_OUTOFMEMORY` permanently. A DWM that keeps presenting
against this UMD stalls its composition loop on endlessly failing presents: frozen
desktop, live hardware cursor, explorer AppHang. `[A]` code read; `[V]` the
wrap-around test below.

Fix (this ticket, UMD side): on `Full`, drop the unsubmitted history
(`stream.reset()` + `tracker.clear()`, objects kept) and record the newest present
exactly once. Bounded: one reset plus one retry, no loops. `[V]`
`ddi_state::present_wraps_when_stream_is_full`.

### H2. `FlipOnVSyncMmIo` advertised with no hardware flip completion (KMD-side, plan only)

`FlipCaps = 0x2` + `MaxQueuedFlipOnVSync = 1` tells dxgkrnl/DWM a VSync-MMIO flip
path exists. But `dxgk_ddi_present` ([dxgk.rs](../kernel-wddm/src/dxgk.rs):4140)
only emits a 16-byte DMA NOP and returns SUCCESS, `dxgk_ddi_present_to_hw_queue`
(`dxgk.rs:4203`) returns SUCCESS with zero work, and `SetVidPnSourceAddress`
(`dxgk.rs:2769,2821`) only updates the pure `DisplayEngine` model
(`flip_primary`, `display/mod.rs:186`) without programming scanout or reporting
flip completion. A DWM flip-model present therefore waits for a completion event
that never arrives: same frozen-desktop + AppHang signature, no TDR (nothing was
submitted, so nothing times out). `[A]` code read; `[D]` the scanout contract
itself flags this exact mismatch
([docs/DISPLAY_SCANOUT_CONTRACT.md](DISPLAY_SCANOUT_CONTRACT.md):81,91:
"this reporting is verified from repo, while a complete DIRQL flip/scanout
implementation remains unverified").

H2 ranks below H1 only because H1 is UMD-fixable in this lane; if Pi-1 finds the
hanging VM never loads our UMD, H2 is the lead. Kernel plan below; no KMD edits
in this ticket.

### H3. HW queues / monitored fences accepted, completion GPU-dependent (KMD-side, plan only)

`CreateHwQueue` / `SubmitCommandToHwQueue` / `PresentToHwQueue` are all wired to
SUCCESS (`dxgk.rs:1431-1459`; submit at `dxgk.rs:4789` forwards to
`submit_gpfifo_work`, whose progress-fence completion depends on GPU semaphore
progress observed by `hw_completion_poller`, `dxgk.rs:4376`). If VidSch routes
DWM work through a HW queue whose DMA never runs to its semaphore, every waiter
on the progress/monitored fence blocks forever. The synchronous CPU-VA write in
`dxgk_ddi_signal_monitored_fence` (`dxgk.rs:4825`) covers only the signal path,
not GPU-side waits. `[A]` code read. Kernel plan below.

### H4. Preemption + 6-engine topology vs untested preempt/TDR paths (KMD-side, plan only)

`SchedulingCaps = 0x1d` with `DMA_BUFFER_BOUNDARY` granularity invites VidSch to
preempt across 6 advertised engines. A preempt request the KMD never completes
stalls the scheduler with no TDR (preemption is not GPU forward progress). `[A]`
caps read; completion path not audited here. Kernel plan below.

### H5 (negative result). UMD caps invite no waiting paths

`GetCaps` answers the minimum (no multithreading, no shader-model claims beyond
the pipeline bits); format/MSAA queries return data, never block; `Map`/`Copy`
return errors, never pend; `Flush` is a no-op `S_OK`; unmaps are no-op `S_OK`.
There is no UMD-side spin, sleep, or blocking wait anywhere in
`umd/nvdriver-umd/src` (only the shader VM's instruction-budget-bounded loops).
`[A]` grep + read. The UMD can fail DWM, but the only UMD-side stall vector found
is H1.

## Minimal-honest caps for a driver that cannot yet scan out (proposal, KMD lane decides)

The trap is #153 (comment at `rmapi/mod.rs:1879`): `FlipCaps = 0` makes dxgkrnl
fail adapter start (`CM_PROB_FAILED_POST_START`), so zeroing the flip caps is
*not* an available honest minimum today. The workable honest set keeps start
alive while refusing to invite uncompletable waits:

- Keep: WDDM 2.6 marker, segments/VRAM geometry, GpuMmu caps, `SupportNonVGA`,
  node metadata for engines whose submit path provably completes today.
- Keep `FlipCaps = 0x2` + `MaxQueuedFlipOnVSync = 1` (start requirement) AND make
  the flip actually complete: drive flip-complete notification from the existing
  60 Hz vsync-timer stand-in (`kmdod::vsync`, `INTERRUPT_CRTC_VSYNC`, wired via
  `dxgk_ddi_control_interrupt2`, `dxgk.rs:2951`), reporting through the present
  gate (`present_gate.rs`) + `DxgkCbNotifyInterrupt`. Until that lands, DWM flip
  presents remain H2.
- Gate each of `SchedulingCaps.PreemptionAware`, the extra engine nodes, and HW
  queue use on a proven completion (preempt DDI round-trip, semaphore-observed
  fence advance); mask what is not proven rather than advertising it.
- UMD side (done in this ticket): never fail `Present` on history capacity (H1
  fix); keep format/MSAA answers exactly as measured.

## UMD fixes implemented here

- Present wrap-on-full (`ddi_state.rs`): one reset + one retry, objects preserved.
  `[V]` `present_wraps_when_stream_is_full` plus the unchanged flip-range test.
- No KMD edits in this ticket. File-level kernel plan:
  - `kernel-wddm/src/dxgk.rs:~4140` (`dxgk_ddi_present`): report flip completion
    instead of bare SUCCESS (wire into present-gate + vsync-timer notification).
  - `kernel-wddm/src/dxgk.rs:~4203` (`dxgk_ddi_present_to_hw_queue`): complete
    via the same gate or return the legacy-path status; never bare SUCCESS.
  - `kernel-wddm/src/dxgk.rs:~4789` + `hw_completion_poller` (`~4376`): prove
    semaphore-observed fence advance on the hang VM's GPU before VidSch routes
    DWM work here; add a bounded watchdog that fails the submission instead of
    waiting forever.
  - `src/nvidia/src/rmapi/mod.rs:~1884` (`fill_driver_caps_baseline`): mask
    `PreemptionAware`/extra engine nodes until their completion paths are
    proven; keep `FlipCaps` per the #153 start requirement.
  - `kernel-wddm/src/dxgk/kmdod/present_gate.rs` + `kmdod/vsync`: drive the
    flip-complete notification the caps promise.

`Create*` for shaders stays `E_NOTIMPL`. Everything above is host-tested only:
NOT-GPU-VERIFIED, no `[VM]`/`[H]` claims.

## P1-41 follow-up: UMD async-query honesty (no waits, pollable status)

The UMD caps story stays minimal: `GetCaps` answers only threading 0, shader 0,
and feature levels 10_0/10_1/11_0; no present/vsync/fence capability is claimed
anywhere on the UMD side beyond what `Present` (record + flip 0..=4 check) and
the format/MSAA tables already report. The one UMD surface that could invite a
wait loop — async queries — now behaves per the D3D11 contract instead of
hanging: `QueryBegin`/`QueryEnd` (slots 36/37) maintain a per-object completion
latch in the device store, and `QueryGetData` (slot 47) returns `S_FALSE` while
pending (poll again), `S_OK` with zeroed data once ended, `E_INVALIDARG` for
unknown/freed/tampered blobs and bad flags. `ResourceIsStagingBusy` (slot 54)
always reports BOOL FALSE: no GPU work is ever outstanding, so busy would be a
lie that reads as busy-forever to a waiter. `[A]` code read, `[V]` the
`query_latch_never_blocks_and_fails_closed` and
`fuzz_query_paths_never_panic_or_block` host tests. No KMD changes in this
follow-up; the kernel plan above still stands.
