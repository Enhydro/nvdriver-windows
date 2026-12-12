# Scanout kernel wiring spec (G5-5 follow-up)

**[A]** Static analysis and clean-room specification only; no VM execution
(`[VM]`), no hardware execution (`[H]`), and no kernel edits in this
ticket. This document maps the pure `ScanoutSession` /
`ScanoutAlloc` / `IsoProgram` model ([`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md))
onto the existing `kernel-wddm` DDI handlers, states exactly which
NTSTATUS terminates the observed 29,920-call visible-FALSE retry loop and
why, and reconciles the surface address/pitch/format fields with the G5-1
ISO context-DMA descriptors and the G5-2 window-channel method batches.
All handler behavior below is read from the merged tree (`ebf32a1`); line
numbers are `file:line` in that tree. **[A]**

## Wiring principle: DDIs succeed, hardware waits

**[A]** dxgkrnl requires the VidPn DDIs to confirm state transitions; the
session's residency gate must therefore never surface as a DDI failure.
The rule for every handler below is: return the confirming SUCCESS and
defer the *programming* (latch/kick/light-up) until the session reports
ready. `ScanoutError::NotResident` means "hold, do not fail the DDI".
Only null contexts/arguments and truly unowned source ids fail with
`STATUS_INVALID_PARAMETER` (`0xC000000D`). `STATUS_SUCCESS` is
`0x00000000` ([`lib.rs`](../src/common/abi/src/lib.rs:80)). **[A]**

## Per-DDI wiring

### `DxgkDdiCommitVidPn` — always SUCCESS, record only

**[A]** Today `dxgk_ddi_commit_vid_pn`
([`dxgk.rs`](../kernel-wddm/src/dxgk.rs:3048)) delegates to
`kmdod::vidpn::commit_vidpn`
([`vidpn.rs`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs:588)), which logs
`KdCommitF`/`KdCommitR` and unconditionally returns SUCCESS. Proposed
wiring: call `session.commit(affected_vid_pn_source_id)` under
`state_lock` (PASSIVE_LEVEL, existing pattern) and keep returning SUCCESS
regardless — the commit validates topology, never an address [D], and
gating it would deadlock a clean boot. `D3DDDI_ID_ALL` already folds to
source 0 in both `commit_ready` and `session.resolve`. No other change. **[A]**

### `DxgkDdiSetVidPnSourceAddress` — accept, latch iff resident, kick iff latched

**[A]** Today [`dxgk.rs:2801`](../kernel-wddm/src/dxgk.rs:2801) records
`flip_primary` metadata, consults `present_gate.consult_kick()`
(deny-by-default proof), and latches `note_address` on success (`KdAddrGt`
change-only). Proposed wiring, in order: (1) parse the existing
`DxgkArgSetVidPnSourceAddress` as today; (2) `session.set_address(id,
segment, address)` — `Ok` keeps the current latch path; `NotResident`
holds the address as unlatched-pending and still returns SUCCESS (the
latch is re-driven when VidMm reports residency, then programs at the
next vblank); `BadSource` returns `INVALID_PARAMETER`; (3) the EVO kick
(gate 5, behind `hw_gate` Allow plus the Core/Window interlock) runs only
for a latched, resident source, translating the latched address through
the reconciliation map below; (4) keep the `consult_kick` proof. The KMD
lead wires `note_resident` into the VidMm create/paging/eviction hooks. **[A]**

### `DxgkDdiSetVidPnSourceAddressMpo3` — one plane only, placeholder out

**[A]** Today [`dxgk.rs:2866`](../kernel-wddm/src/dxgk.rs:2866) calls
`flip_primary(id, 2, 0, plane_count, ...)` — segment 2, address 0 is a
placeholder that cannot describe a surface. Proposed: `plane_count == 1`
follows the base-address path above (the single plane's address/pitch
parse once the argument layout past the current 4-dword header subset is
verified against the WDK — UNVERIFIED today); `plane_count > 1` fails
closed with `INVALID_PARAMETER` as defense in depth (`query_hw_caps`
already advertises `max_planes = 1`, so `CheckMultiPlaneOverlaySupport3`
is the primary reject point and this DDI should never receive more). **[A]**

### `DxgkDdiSetVidPnSourceVisibility` — FALSE always succeeds, TRUE defers

**[A]** Today [`dxgk.rs:2901`](../kernel-wddm/src/dxgk.rs:2901) returns
`NtStatus::from_nv_status(display.set_visibility(...))`: ids 0-3 yield
SUCCESS, id ≥ 4 (including `D3DDDI_ID_ALL` = `0xFFFFFFFF`) yields
`INVALID_PARAMETER` today. The argument struct carries only
`vid_pn_source_id` + `visible` ([`dxgk.rs:526-530`](../kernel-wddm/src/dxgk.rs:526)).
Proposed: fold `D3DDDI_ID_ALL` to source 0, then
`session.set_visibility`. FALSE always returns SUCCESS (idempotent sink;
repeats are no-ops). TRUE returns SUCCESS when latched+resident, and
SUCCESS-with-deferred-light-up otherwise (the source lights at the first
latched resident vblank) — there is no documented retry status for
visibility, so failing TRUE cannot be the correct transient behavior
(KMD-lead decision recorded here). Keep the `SetVisC/D/E/I`, `QcsC`,
`FlipVis` counters; they discriminate the loop hypotheses below. **[A]**

### `DxgkDdiPresent` / `DxgkDdiPresentToHwQueue` — SUCCESS, no fake flips

**[A]** Today `dxgk_ddi_present` ([`dxgk.rs:4329`](../kernel-wddm/src/dxgk.rs:4329))
logs the argument words and advances the DMA cursor with a NOP, and
`dxgk_ddi_present_to_hw_queue` ([`dxgk.rs:4392`](../kernel-wddm/src/dxgk.rs:4392))
logs and returns SUCCESS. Proposed: keep SUCCESS; feed
`session.queue_flip` only after (a) Present's first argument is proven to
be the adapter context (`present_gate::note_present` is explicitly NOT
YET CALLED for this reason — dereferencing it today risks UB), and (b)
the allocation-list to address/pitch/format decode is verified against
the target WDK header. Until both hold, no flip is submitted from this
path. **[A]**

### `DxgkDdiControlInterrupt` v1/v2/v3 + VSYNC — close the starvation loop

**[A]** The v1 handler ([`dxgk.rs:5960`](../kernel-wddm/src/dxgk.rs:5960))
and v2 handler ([`dxgk.rs:3134`](../kernel-wddm/src/dxgk.rs:3134)) both
mirror enables through `present_gate.note_control`, but only the
display-only path (`kmdod_control_interrupt`,
[`kmdod.rs:166-174`](../kernel-wddm/src/dxgk/kmdod.rs:166)) starts the 60 Hz
vsync timer ([`vsync.rs`](../kernel-wddm/src/dxgk/kmdod/vsync.rs:104)); a
CRTC_VSYNC enable arriving through v1 never starts any tick (hypothesis H2
in [`SETVIS_LOOP_ANALYSIS.md`](SETVIS_LOOP_ANALYSIS.md)). Proposed: v1
type-3 enables start the same timer; at gate 5 the timer is replaced by
the real head ISR driving `session.vblank` through the
`vblank_notify_model` hardware chain, and each flip latch emits the
CRTC_VSYNC completion (`DxgkCbNotifyInterrupt` + DPC) the MMIO-flip
contract requires. VSYNC must keep generating while invisible [D]. **[A]**

### `DxgkDdiQueryCurrentFence` — progress dependency (H3)

**[A]** The handler ([`dxgk.rs:6774`](../kernel-wddm/src/dxgk.rs:6774))
reports `last_completed_fence` per node. DWM cannot retire presents
against a never-advancing fence, which recycles the blank/commit loop
independently of any visibility status. Proposed wiring: advance
`last_completed_fence` as DMA/flips genuinely retire (scheduler lead);
no session change — the session only guarantees that a retired completion
implies a hardware latch of a resident surface. **[A]**

### TDR reset/restart and stop/remove — session follows the rollback order

**[A]** `DxgkDdiResetFromTimeout` runs `session.tdr_reset` for every owned
source (pending queue + completions discarded and counted, latched
address/visibility/commit/residency preserved so the head keeps scanning)
plus the existing `present_gate.note_tdr(true)` lifecycle step, inside the
[`GATE5_ROLLBACK.md`](GATE5_ROLLBACK.md) order (disarm vblank chain, mask
interrupts, blank, prove quiescence, tear down channels, then free ISO
ctxdma/notifier/surface — the session never frees).
`DxgkDdiRestartFromTimeout` re-runs the forward sequence from scratch; the
session is re-driven by the fresh DDI stream. Stop/remove runs
`session.teardown` per source before the existing `reset_for_restart`. **[A]**

## Power/TDR/stop join rules and exact KMD hook points (G5-5d)

**[A]** `ScanoutPower` (`present_model.rs`, G5-5d) joins the session with
`power_lifecycle_model` transitions and a millisecond transition
allowance, so no power/TDR/stop event can strand a "visible" source on
dead hardware, queue a flip across a state loss, or spend past its
budget. The KMD consults it at the existing `present_gate` call sites —
no new DDI entry points, no kernel edits in this ticket. Line numbers are
`file:line` in the merged tree. **[A]**

| DDI / event | Handler hook (`kernel-wddm/src/dxgk.rs`) | Join call (next to the existing consult) | Session effect |
|---|---|---|---|
| `SetPowerState` D3/S3/S4 | `dxgk_ddi_set_power_state:3276`, beside `note_power:3302` | `sleep(kind)` | drain in-flight, drop residency, preserve commit/address/visible intent |
| `SetPowerState` D0 (resume) | same handler | `wake()` | requires queue-free (`SessionDirty` otherwise); intent waits for re-residency |
| `ResetFromTimeout` | `dxgk_ddi_reset_from_timeout:6692`, beside `note_tdr(true):6727` | `reset_from_timeout()` | drop in-flight, keep last good scanout; lifecycle `TdrResetting` |
| `RestartFromTimeout` | `dxgk_ddi_restart_from_timeout:6735`, beside `note_tdr(false):6748` | `restart_from_timeout()` | explicit teardown (forward re-runs from scratch); lifecycle RunningD0 |
| `StopDevice` | `dxgk_ddi_stop_device:2191`, beside `note_stop:2218` | `stop_device()` | teardown all sources; lifecycle Stopped |
| `RemoveDevice` | `dxgk_ddi_remove_device:2333` (add a consult here; none exists today) | `remove_device()` | teardown all sources; lifecycle SurpriseRemoved; spends nothing |
| Fail-mid-modeset | gate-5 bringup failure path (KMD lead) | `fail_modeset_at(step, id)` | None pre-pin (must be unlatched/invisible) / Teardown post-pin |
| Any DDI while not D0 | all handlers above | gated mirrors (`commit`, `set_address`, `queue_flip`, TRUE, `vblank`) | refuse with `Lifecycle(BadTransition)`; FALSE/`note_resident`/`teardown` always work |

**[A]** Budgets: the join spends mirrored allowances computed from
`UndoStep::budget_ms` (rollback per-step bounds, not measured transition
costs — UNVERIFIED): sleep/stop 2035 ms, TDR reset 260 ms, TDR restart 25
ms, wake/remove 0 ms (CPU-local / forward-budgeted), fail-mid-modeset the
real `plan_budget_ms` of its undo plan (≤ 2285 ms). Past the allowance the
CPU-local subset still runs and `BudgetExhausted` tells the KMD to skip
the remaining GPU steps — the same skip semantics as `StopBudget`. The
default allowance is `STOP_BUDGET_MS` (5000 ms). **[A]**

**[A]** BasicDisplay-safe is defined, not hoped for: after any
power/TDR/stop/fail path the session is unlatched+invisible (or fresh),
no flip is pending or completable, the rollback terminal is Clean with
the gate back to DENY (when the latch was taken), the lifecycle is in a
defined state, and every step drew from the allowance. The property tests
assert exactly this: D0→D3→D0 for all three sleep kinds with uniform
mechanics, wake rejecting sleep-queued flips, TDR reset/restart, the
stop/remove state matrix, fail-mid-modeset at all 14 forward steps
(Clean + DENY + in-budget each), and fail-closed budget exhaustion. **[V]**

## Flip-chain drain call sites (T-c checklist, design only)

**[A]** Design-only completeness review (no kernel edits here): every
path that can strand a staged flip token must retire it through
`FlipChain::drain(reason, ts_ns)` — the only non-hardware retirement
path — with an explicit reason (`TdrReset`/`Stop`) and a monotonic
`ts_ns` sample. Drain completions are never `Flipped`, are exactly-once
in token order, and are bounded (≤ `MAX_PENDING_TOKENS` = 4 outcomes
per head; proven offline, `fuzz_flip_chain_drains`, T-c `706fd8a`
**[V]**). Line numbers are current in the `d7b903a` tree and will
drift. Rulings assumed: no `FailedHonest` kind (queued-at-drain =
`Cancelled`); `drain(Stop)` terminal (G5-5 state gate pending on
`7d59564` — until it lands, stop→`drain(TdrReset)`→`restart_after_tdr`
reactivation is the characterized behavior, see T-c suite).

| Seat (handler, `kernel-wddm/src/dxgk.rs`) | Drain call | Ordering / notes |
|---|---|---|
| `ResetFromTimeout` (`:6747`, beside `note_tdr(true)` `:6782`) | `drain(TdrReset, ts)` per owned head, under `state_lock` | Seat at the disarm phase of the [`GATE5_ROLLBACK.md`](GATE5_ROLLBACK.md) order: after drain the chain refuses hardware events, so no latch can race teardown. Drain **before** the DMA-fence fixup loop below it retires flip tokens while their buffers are still owned. **GAP today:** the handler force-completes DMA fences but never retires flip tokens. |
| `RestartFromTimeout` (`:6790`, beside `note_tdr(false)` `:6803`) | **No drain.** `restart_after_tdr()` (explicit re-arm) | Only valid from `DrainedByTdr`. On `WrongState` (missed/rejected reset drain) the KMD must discard the chain and require a fresh `FlipChain::new` — never submit into a refused chain (submit already refuses fail-closed). **GAP today:** no re-arm consult exists. Kernel edge must also confirm the head interrupt is armed/unmasked around the restart, or hardware events silently never arrive (stall, not corruption). |
| `StopDevice` (`:2191`, beside `note_stop` `:2218`) | `drain(Stop, ts)` per owned head, under `state_lock` | Drain **before** poller join and all teardown/frees: drain emission reads slot addresses that teardown destroys. Bounded cost (≤4/head) fits the stop budget trivially. Record counters/fence from the batch; DPC notification during stop is best-effort (KMD-lead decision). |
| `StopDeviceAndReleasePostDisplayOwnership` (`:7234`) | — (delegates) | Calls `dxgk_ddi_stop_device` directly; the Stop seat above is the single drain emission. No second seat. |
| `RemoveDevice` (`:2333`) | `drain(Stop, ts)` per owned head, under `state_lock` | **GAP today:** remove-without-stop stops only the vsync timer and joins the poller; staged flips would never retire. Seat after the ctx null-check/deref, **before** poller join, so retirement happens even on the degraded `CODE_POLLER_TIMEOUT` early-return path (drain is a pure model op; it needs no poller cooperation). Mirrors the `remove_device()` consult the power join above already requires. |
| `SetPowerState` → D3 (`:3296`, beside `note_power` `:3322`) | `drain(Stop, ts)` per owned head on D3 entry; fresh `FlipChain::new` on D0 re-entry | **DECIDED (orchestrator):** D3 = `drain(Stop)` + fresh chain on D0 re-entry — a power cycle resets display hardware state, so there is **no `restart_after_tdr` across a power transition** (restart remains TDR-only semantics). **GAP today:** `ScanoutPower::sleep` exists in the model; no kernel flip seat. D1/D2 stay `wddm_state`-only (handler already marks them UNVERIFIED): **no drain seat** until their semantics are verified. D0 wake itself never drains; first submit into a stopped chain refuses fail-closed. |
| `NotifySurpriseRemoval` (`:7312`, beside `note_surprise` `:7325`) | `drain(Stop, ts)` per owned head, under `state_lock` | **GAP today:** no drain seat. Seat immediately after ctx deref (before `clear_active_adapter_ctx` equivalents in sibling handlers): pending tokens retire `Cancelled`; `restart_after_tdr` must **never** be called on this path — re-enable only via fresh chain at re-AddDevice/StartDevice. |
| `StartDevice` / `AddDevice` (chain construction) | **No drain.** `FlipChain::new` per head | The only enable path after Stop/surprise/power-cycle: construction re-arms the head and records head-running evidence (model `new`). Submit-before-construction is impossible by construction (no chain object exists). KMD-lead seat with the interrupt-arm wiring. |

**[A]** Non-seats (explicitly **no** drain call): `DxgkDdiResetDevice`
(empty stub today — any future implementation needs its own drain
decision); `QueryCurrentFence` (read-only — it *reports* the fence
drain advanced); `Present`/`SetVidPnSourceAddress` (submit path);
ISR/DPC (hardware-event path — a DIRQL drain would violate the
lock-free ISR rule; the model-side refuse-check on a drained chain is
the only ISR-visible effect); mode-change flush
(`flush_for_mode_change` supersedes staged flips for latch purposes;
a later stop/TDR still drains whatever remains). **[A]**

**[A]** QPC→ns edge rules (T-a ruling: core timestamps are ns;
conversion lives only at the kernel edge, in the `vblank_chain`
module): sample `KeQueryPerformanceCounter` once per DDI call
(existing FFI `crate::nt::KeQueryPerformanceCounter`,
[`nt.rs`](../kernel-wddm/src/nt.rs:625); freq-out-param pattern at
[`kmdod/vidpn.rs`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs:782)), convert
with a widening intermediate (`u128` or checked mul/div), and saturate
at `u64::MAX` on overflow. QPC is monotonic per the public WDK
contract **[D]**, so per-chain `ts_ns` monotonicity (enforced and
proven **[V]**) holds provided each seat samples fresh. One sample
serves all heads in the call. A rejected drain
(`NonMonotonicTimestamp`) at this edge means a stale/reused sample —
retry **once** with a fresh sample, then proceed regardless: a drain
failure must never change the DDI's NTSTATUS or block
stop/remove/TDR teardown (log via the existing change-only tags). **[A]**

**[A]** Emission of drain completions: after unlocking, advance the
`QueryCurrentFence` completed fence to `chain.completed_fence()` and
schedule the DPC notify so DWM retires the presents (ResetFromTimeout
path); on Stop/Remove/surprise the notify is best-effort but counters
and fence still advance inside `drain` itself. **[A]**

## Gate-5 5b: EVO UPDATE notifier never finishes (G5-5e)

**[A]** The synchronous first modeset polls channel notifiers through
`evo_update_sequence::UpdateSequence` (core
[`evo_update_sequence.rs`](../src/nvidia/src/gpu/display/evo_update_sequence.rs:80)),
which bounds each wait phase and lands in `HoldForQuiescence` once a PUT
was published. `evo_hang_model::HangClassifier` classifies the terminal
snapshot for the KMD; every terminal/budget prediction delegates to
`gate5_rollback_model::simulate_rollback`, so the two cannot disagree.
Hook point: the KMD gate-5 kick/poll path beside
`evo_bringup::kick_interlocked`
([`evo_bringup.rs`](../src/nvidia/src/gpu/display/evo_bringup.rs:630)) —
feed each poll iteration's decoded status to the classifier; on a hang
verdict, stop polling and execute the verdict's action. No DDI return
changes: a synchronous modeset hang is not a DDI failure and does not by
itself invoke TDR (dxgkrnl may later call `ResetFromTimeout`, which the
power join above already handles). **[A]**

| Snapshot | Verdict | KMD action |
|---|---|---|
| Wait phase, polls left, status `Begun`/`NotBegun` | `InProgress` | `ContinueBoundedPoll` (consume one snapshot) |
| Published, budget spent, never `Begun` | `PublishedTimeoutNoFetch` | `HoldForQuiescence`: freeze frees, bounded rollback |
| Published, budget spent after `Begun` | `PublishedTimeoutFetchBegun` | same hold discipline |
| Invalid status bits after publish | `InvalidRecord` | same hold discipline |
| Transport/readback failure before PUT | `PrePublishFailure` | `RollbackNow` (nothing in flight) |
| Published timeout, quiescence then proven | terminal `Clean` | proceed with rollback teardown |
| Published timeout, quiescence unproven | terminal `Held` | `AwaitConfirmedReset`; release only via confirmed reset |

**[A]** Bounds: poll budget is `DEFAULT_POLL_BUDGET` snapshots per wait
phase (the sequence's own bound); the quiesce attempt is
`ProveQuiesce`'s 250 ms allowance; the total rollback allowance is
`STOP_BUDGET_MS` (5000 ms), with the gate returning to DENY and the
journal sealing locally even when the terminal is `Held`. Differential
coverage: `scanout_power_e2e_diff.rs` drives a real `UpdateSequence` to
its bounded timeout and checks the whole chain (sequence → classifier →
rollback prediction → power-join TDR state), and `evo_hang_model` unit
tests sweep all 65,536 completed masks against `simulate_rollback`. **[V]**

## Which status terminates the 29,920× FALSE loop, and why

**[A]** Guest evidence (orchestrator-supplied): `SetVisN` total 0x74e0,
every call `visible=FALSE`, 133 `FlipVis` rows all `req=0`, explorer
Application Hang, no TDR/bugcheck. The terminating return for the
visibility DDI itself is `STATUS_SUCCESS` (`0x00000000`) for every id the
miniport owns (sources 0-3 and `D3DDDI_ID_ALL` folded to 0);
`STATUS_INVALID_PARAMETER` (`0xC000000D`) is reserved for null
context/args and truly unowned ids. Whether that single change ends the
storm depends on which hypothesis holds — the status, the mechanism, and
the discriminator for each: **[A]**

- **H1 (ID_ALL blanks rejected): terminating status is the fix.** Today an
  `ID_ALL` blank returns `0xC000000D`, so dxgkrnl never observes its blank
  request confirmed and re-issues it — the retry loop is the unconfirmed
  blank itself. After the fold, every blank returns `0x0`, the blank is
  confirmed, and dxgkrnl's VidPn state machine advances past "blank
  source" instead of re-issuing. (The re-issue-until-confirmed mechanism
  is inferred [A] from the loop structure plus the fact that only failure
  statuses are actionable to dxgkrnl on this DDI; dxgkrnl's exact retry
  policy is private and OPEN.) Discriminator: `SetVisC` FAll bucket
  growing while F0/F1 stay flat. Whether dxgkrnl sends `ID_ALL` here at
  all is UNVERIFIED until that bucket is observed. **[A]**
- **H2 (VSYNC starvation): no status fixes it; progress does.** The loop
  persists with every DDI already returning SUCCESS because no vsync tick
  or flip completion ever retires. It terminates when the ControlInterrupt
  wiring above generates VSYNC (timer from the v1 path now, head ISR at
  gate 5) and flip latches complete. Discriminator: v1 type-3 enables with
  no v2 counterpart, `SetVisI` gaps at timeout/vsync cadence. **[A]**
- **H3 (fence stall): terminates when the fence advances.** Same
  SUCCESS-everywhere shape; the unblock is `QueryCurrentFence` progress,
  not a visibility status. Discriminator: present-call counts vs frozen
  fence in the same run. **[A]**

**[A]** Net: land the `ID_ALL`→SUCCESS fold (it is correct under every
hypothesis — an owned-id blank must confirm), then read the
`SetVisC/D/E/I` + `QcsC` + `KdAddrGt`/`KdCommitR` buckets from one guest
run to see whether H2/H3 progress work is additionally required. A status
change alone terminates only the H1 variant; claiming otherwise would be
a guess about dxgkrnl internals. **[A]**

## Field reconciliation: G5-5 ↔ G5-1 ctxdma ↔ G5-2 window methods

**[A]** Three models meet at the first flip. G5-1
([`evo_channel_model.rs`](../src/nvidia/src/gpu/display/evo_channel_model.rs))
binds an `IsoCtxDma` handle, VRAM/RDWR target/access, and inclusive
address range. The G6 KMD translator consumes the flip-chain
`ProgramFlip { address, segment, pitch_bytes, format, ... }` together
with registered-buffer metadata and live channel bindings, then builds a
`WindowFlipRequest`. It derives the C67E `surface_offset` by resolving the
flip's address/segment against the registered scanout allocation and ISO
binding; it supplies the bound ISO handle, semaphore DMA descriptor, and
fence-linked release value from KMD-owned resources. The builder encodes
`SET_CONTEXT_DMA_ISO(0)` (`0x240`), `SET_OFFSET(0)` (`0x260`, offset in
256-byte units), `SET_PLANAR_STORAGE(0)` (`0x230`, pitch in 64-byte
units), and X8R8G8B8 format `0xe6`. It checks ranges and alignment, but
does not prove that flip metadata, allocation, descriptors, route, and
fence bookkeeping refer to the same live objects. The G5-5 row of the
map: **[A]**

| G5-5 field | G5-1 (ctxdma) | G5-2 (method batch) | C67E method |
|---|---|---|---|
| `ProgramFlip.address` + segment | Registered `ScanoutAlloc` and ISO range resolve a DMA-relative `surface_offset` | `surface_offset` | `SET_OFFSET(0)` `0x260` = `surface_offset >> 8` |
| RM handle (KMD-owned) | `IsoCtxDma.handle` from the live binding | `iso_dma.handle` | `SET_CONTEXT_DMA_ISO(0)` `0x240` |
| `ProgramFlip.pitch_bytes` | Registered buffer layout supplies storage geometry | `pitch_bytes`, `storage` | `SET_PLANAR_STORAGE(0)` `0x230` = `pitch >> 6` |
| `ProgramFlip.format` | Format is checked against registered buffer metadata | Builder currently emits X8R8G8B8 (`0xe6`) | `SET_PARAMS` `0x22c` |
| `ProgramFlip.token` | KMD fence binding allocates semaphore slot and release value | `release.dma`, `release.offset_dwords`, `release.value` | `SET_SEMAPHORE_*` `0x218/0x20c/0x214` |
| `is_programmable` → `note_resident` | channel/ctxdma lifetime (sequencer) | "ready and resident" precondition | latch gate (program only while resident) |

**[A]** `IsoProgram { ctx_dma, offset_units, pitch_units, format }` is the
pure seam between the rows: `context_dma = ctx_dma`, `byte_offset =
offset_units << 8`, `pitch_bytes = pitch_units << 6`, format word direct.
Agreed everywhere: pitch 7680 (120 × 64 B), units ≤ `0x1fff`, pitch ≥
width × 4, offset < 2^40, ctxdma 0 = disable. Deltas requiring a
decision: **[A]**

1. **Offset alignment: 1024 B (G5-5) vs 256 B (G5-2 builders,
   `evo_method_stream` and legacy `evo_window`) vs 4 KiB ctxdma (G5-1/RM).**
   The 1024 B rule is the open nvkms assert before the shared `>> 8`
   conversion; the pure builders accept a broader range. The KMD
   translator must reject offsets not aligned to at least 1024 bytes
   (4 KiB FB allocations satisfy all three consumers); this binding gate
   is mandatory even when an encoder accepts the packet. **[A]**
2. **Format coverage: registered format vs XRGB-only flip builder.**
   `ProgramFlip.format` is part of the chain outcome, but the current
   `WindowFlipRequest` builder emits X8R8G8B8 (`0xE6`) only. The translator
   must reject unsupported primary formats; B8G8R8A8 support needs an
   additive builder field and its own golden vectors. No conversion is
   implied. On-screen correctness remains UNVERIFIED until a VM run.
   **[A]**
3. **Residency/lifetime seam.** `ScanoutAlloc.is_programmable` feeds
   `session.note_resident`; the G5-6 forward plan holds the same
   resources as step-6 `AllocIsoResources` (ISO ctxdma, notifier DMA,
   pinned surface), and rollback frees surface pin (step 7) and ISO
   ctxdma (step 9) only after channel teardown (step 5) — matching the
   session rule that TDR/teardown never free. **[A]**
4. **Window instance.** Session source 0, G5-2 `Route.window`, and the G5-1
   channel instance must name the same window; instances come from the RM
   `windowPresentMask` static-info query, never hardcoded — live values
   UNVERIFIED until the RM route runs. **[A]**
5. **G5-1 D1 (`pbTargetAperture` 2→3)** is the pushbuffer-registration
   path and orthogonal to the scanout surface, but the gate-5 kick
   depends on that fix for coherent rings. No field interaction. **[A]**

## Locking, IRQL, and stack notes

**[A]** Every session consult is pure (no locks, no blocking, scalar
locals plus fixed structs) with a trivial stack footprint, so the
PASSIVE_LEVEL pattern stays: consult under `state_lock` via
`lock_raise_to_dpc` exactly like the existing `present_gate` calls. The
miniport advertises `FlipOnVSyncMmIo`, so `SetVidPnSourceAddress` may run
at DIRQL for flips: the DIRQL path must use a DIRQL-safe consult (no
pageable locks, no paged-pool touch) — the KMD lead owns that pattern;
this spec only notes that the model side already satisfies it. No new
klog tags are proposed; the existing change-only records (`KdAddrGt`,
`KdCommitR`, `SetVisC/D/E/I`, `QcsC`, `FlipVis`, `GateKick`) carry the
needed discrimination. **[A]**

## Gate-6 flip translator seat

**[A]** The KMD translator that consumes `FlipChainOutcome::ProgramFlip`
must translate only the gate-6 `VsyncLocked` path. The chain's
`ProgramFlip` is produced at a hardware-vblank boundary; the miniport
does not advertise immediate-flip capability. Keep
`PresentBeginMode::Immediate` available in the pure encoder for packet
coverage, but fail closed in the KMD translator if it is selected
(`debug_assert!` plus a trivial runtime gate). The translator then joins
the outcome to its registered-buffer allocation and live ISO/semaphore
bindings to construct `WindowFlipRequest` as described above. This is a
KMD integration requirement, not an encoder change. **[A]**

## Open questions (wiring-specific; never guess)

1. dxgkrnl's exact blank-retry policy (which failure re-issues
   `SetVisibility(FALSE)`, at what cadence): private scheduler behavior,
   inferred from guest counters only. OPEN.
2. Whether dxgkrnl ever sends `D3DDDI_ID_ALL` to visibility/address DDIs:
   UNVERIFIED until the `SetVisC` FAll bucket is observed on a guest.
3. TRUE-visibility while unlatched/non-resident: this spec proposes
   SUCCESS-with-deferred-light-up; failing it has no documented retry
   status. KMD-lead decision. UNVERIFIED.
4. `SetVidPnSourceAddressMpo3` layout past the 4-dword header subset:
   UNVERIFIED; single-plane address parse waits on the WDK proof.
5. `DxgkDdiPresent` first-argument identity (adapter context?):
   UNVERIFIED in-repo; queue feeding waits on the proof. No fake flips.
6. DIRQL-safe session consult pattern for MMIO flips: model side ready,
   KMD lock pattern owned by the KMD lead. OPEN.
7. Live window instance, ctxdma handles, and RM route values: UNVERIFIED
   until the GSP-RM path runs on the target VM.
8. B8G8R8A8 primary support in the method builder: integration decision
   (item 2 above). UNVERIFIED on hardware either way.
9. Live `[VM]`/`[H]` execution of any wired path: none performed;
   offline `[A]`/`[V]` only. UNVERIFIED.
10. S3/S4 vs D3Hot firmware differences (re-POST, VRAM retention,
    channel re-alloc needs): the join pins uniform mechanics;
    divergences UNVERIFIED until a sleep/resume VM run.
11. Measured power/TDR transition costs: the join spends mirrored
    rollback bounds as conservative allowances; real latencies
    UNVERIFIED (guest `KdStopP` / `TdrPlan` timings decide).

## See also

- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — the session,
  placement, and ISO model this spec wires. **[A]**
- [`SETVIS_LOOP_ANALYSIS.md`](SETVIS_LOOP_ANALYSIS.md) — H1-H5 hypotheses
  and guest-bucket decision table. **[A]**
- [`EVO_METHOD_STREAM.md`](EVO_METHOD_STREAM.md) — G5-2 C67D/C67E method
  batches and open questions. **[A]**
- [`GATE5_ROLLBACK.md`](GATE5_ROLLBACK.md) — TDR/stop undo order the
  session reset plugs into. **[A]**
- [`DISPLAY_SCANOUT_CONTRACT.md`](DISPLAY_SCANOUT_CONTRACT.md) — WDK
  paging/present/flip-cap contract. **[A]**
