# StopDevice Latency: Blocking-Step Census and Bounded Teardown

Evidence tag: `[A]` static analysis of this repository's Rust sources plus
public Microsoft WDK documentation contracts (named per row). No VM or
hardware execution was performed for this document (`[V]` host tests cover
only the pure budget model). Context: a guest `shutdown /r /t 5` restart
took ~9m11s with the installed `nvdriver_wddm.sys` and no kd stack; this
document enumerates every wait on the stop/remove/power/unload paths,
prices each from the constants in the source, and names the suspects.

## Paths in scope

| Entry | Location | Waits? |
|---|---|---|
| `DxgkDdiStopDevice` | [kernel-wddm/src/dxgk.rs:2190](../kernel-wddm/src/dxgk.rs:2190) | Yes — full teardown (below) |
| `DxgkDdiStopDeviceAndReleasePostDisplayOwnership` | [kernel-wddm/src/dxgk.rs:6449](../kernel-wddm/src/dxgk.rs:6449) | Delegates verbatim to `StopDevice` |
| `DxgkDdiRemoveDevice` | [kernel-wddm/src/dxgk.rs:2324](../kernel-wddm/src/dxgk.rs:2324) | Poller join + local teardown (no GSP RPCs: `gsp=None`) |
| `DxgkDdiSetPowerState` (D3/D0) | [kernel-wddm/src/dxgk.rs:3037](../kernel-wddm/src/dxgk.rs:3037) | **None** — pure model store (`wddm_state::set_power_state`, `src/nvidia/src/wddm_state.rs:454`) |
| `DxgkDdiUnload` (`DriverUnload`) | [kernel-wddm/src/dxgk.rs:3162](../kernel-wddm/src/dxgk.rs:3162) | klog flush file IO + `IoDeleteSymbolicLink`/`IoDeleteDevice` only |
| Shutdown notification | — | **None registered**: no `IoRegisterShutdownNotification` anywhere in `kernel-wddm/src/`; shutdown arrives as ordinary PnP stop/remove/power sequencing from dxgkrnl |

## Every blocking step on StopDevice (pre-fix constants)

Phase ids below match the new `KdStopP` klog field `a=` (see "Tracing").

### Phase 0 — VSync stop (`kmdod::vsync::stop`, [kernel-wddm/src/dxgk/kmdod/vsync.rs:152](../kernel-wddm/src/dxgk/kmdod/vsync.rs:152))

`KeCancelTimer` + `KeFlushQueuedDpcs`. Per public WDK docs
`KeFlushQueuedDpcs` blocks until every queued DPC has completed; the DPC
([vsync.rs:67](../kernel-wddm/src/dxgk/kmdod/vsync.rs:67)) calls
`DxgkCbSynchronizeExecution` into dxgkrnl at DIRQL. No timeout parameter
exists. Nominal: sub-ms to a few ms. Worst: unbounded only if the dxgkrnl
callback itself wedges during shutdown. **Not separately fixable** (no
bounded variant); now timed by the `KdStopP` phase-0 mark.

### Phase 1 — Poller thread join (`stop_hw_completion_poller`, [kernel-wddm/src/dxgk.rs:4609](../kernel-wddm/src/dxgk.rs:4609))

Pre-fix: `KeWaitForSingleObject(thread, 0, 0, 0, NULL)` — **NULL timeout =
infinite wait**. The poller thread (`hw_completion_poller`,
[dxgk.rs:4374](../kernel-wddm/src/dxgk.rs:4374)) checks `poller_stop` once per iteration and
sleeps 100 µs (work pending) / 1 ms (idle) via `KeDelayExecutionThread`
(reported in 100 ns units: `-1_000` / `-10_000`), so a healthy join takes
≤ ~1 ms plus one iteration. The iteration body, however, calls
`DxgkCbSynchronizeExecution` notify and `submit_d3d_async` against the
live GPU; a wedged GPU/dxgkrnl callback makes that iteration — and the
pre-fix join — hang forever. **This is the only literally unbounded wait
in the stop path.** Fixed: 250 ms bounded wait (`POLLER_JOIN_TIMEOUT_MS`);
on timeout the thread reference is kept and all teardown/free/unmap is
skipped (the poller may still dereference the adapter context).

### Phase 2 — Channel/VASpace teardown (`HwExecManager::teardown_and_free`, [kernel-wddm/src/hw_exec.rs:2781](../kernel-wddm/src/hw_exec.rs:2781) → `destroy_channel` [hw_exec.rs:2294](../kernel-wddm/src/hw_exec.rs:2294))

Serial, synchronous GSP-RM RPCs. Per channel, worst case (all handles
non-zero):

| Step | Count | Source constant |
|---|---|---|
| Poller-epoch quiesce wait | ≤ 20 ms | `now_us() + 20_000`, 100 µs sleeps |
| `drain_events_to_klog` ([gsp_session.rs:2213](../kernel-wddm/src/gsp_session.rs:2213)) | ≤ 128 msgs, breaks on first error; each recv slice 1 ms but a partial multi-page message waits ≤ 1 s for remaining pages | `recv_msg_620` page deadline 1 s |
| `CTRL_CHAN_STOP_CHANNEL` siblings + primary | 7 + 1 | `GR0_SIBLING_COUNT = 7` ([hw_exec.rs:48](../kernel-wddm/src/hw_exec.rs:48)) |
| `CTRL_GPU_EVICT_CTX` | ≤ 1 | — |
| Object frees (primary 6 + siblings 4×7 + TSG 1) | ≤ 35 | compute/gr3d/i2m/twod/copy/chan per sibling |
| VASpace free (when last channel of the VA space) | ≤ 1 | — |
| **RPC total per channel** | **≤ 45** | |

Per-RPC worst case (pre-fix), from
[enqueue_scratch_cmdq](../kernel-wddm/src/gsp_session.rs:278),
[forward_rm_control_obj_live](../kernel-wddm/src/gsp_session.rs:1899) and
[forward_rm_free_live](../kernel-wddm/src/gsp_session.rs:2115):

- cmdq-space wait: **2 s** (`now_us() + 2_000_000`) when the GSP is not
  consuming (dead/hung GSP ⇒ every push pays this);
- reply wait: **500 ms** (`now_us() + 500_000`), polled in 25 ms slices;
- partial-message page wait: up to **+1 s** beyond the caller's slice
  (fresh deadline inside `recv_msg_620`).

So per RPC: **0.5 s** timeout-only (push ok, no reply), **2 s**
enqueue-stall (dead GSP, push never succeeds), **3.5 s** absolute worst.
Multiplied out (`MAX_HW_CHANNELS = 16`, [hw_exec.rs:33](../kernel-wddm/src/hw_exec.rs:33); plus ≤16
VASpace frees at 0.5–3.5 s each in the second loop):

| Scenario | Channels | Wall time |
|---|---|---|
| Timeout-only, 2 channels | 2 | ~45×0.5×2 ≈ 45 s |
| Timeout-only, 4 channels | 4 | ~90 s |
| Enqueue-stall, 4 channels | 4 | ~45×2×4 ≈ 360 s (6 min) |
| Enqueue-stall, 6 channels | 6 | ~540 s (**9 min — matches the incident**) |
| Absolute worst, 16 channels | 16 | ~16×(45×3.5 s) ≈ 42 min |

All RPC results are ignored (`let _ =`) in the teardown loops, so a dead
GSP converts the entire loop into pure timeout burn with no early exit.
This phase is the ranked prime suspect (below).

### Phase 3 — GSP unload (`GspRuntimeSession::stop_live`, [kernel-wddm/src/gsp_session.rs:673](../kernel-wddm/src/gsp_session.rs:673))

R620/GB202 path: `GSP_UNLOAD` push (enqueue ≤ 2 s) + HALTED wait loop
**5 s** (5 ms recv slices + 2 ms sleeps) + final HALTED wait **2 s** ⇒
≤ ~9 s. DMA is freed only when HALTED is confirmed; otherwise pinned
(`GspLeakDm`) — correct behaviour, preserved.

Ampere/R570 path (`ampere_unload_r570`,
[gsp_session/ampere.rs:2756](../kernel-wddm/src/gsp_session/ampere.rs:2756), **not modified by this ticket**):
display-client free RPC **3 s** + `UNLOADING_GUEST_DRIVER` RPC **3 s** +
MAILBOX0 wait **2 s** + WPR teardown (FWSEC-SB then Booter Unload; poll
loops bounded by `POLL_LIMIT = 4_000_000` MMIO iterations,
[ampere.rs:102](../kernel-wddm/src/gsp_session/ampere.rs:102), loops in
`src/nvidia/src/gpu/ga10x_falcon_ctl.rs` with no sleep ⇒ ~seconds per loop
at MMIO latency, plus driver-store file reads) ⇒ order **10–40 s** worst.
This path ignores the new RPC deadline (its RPC helper lives in the
KMD-lead-owned file); phase gating still bounds when it may start.

### Phase 4 — Local cleanup + klog flush

`adapter.stop()` (pure state store), BAR0 unmap, `present_gate` reset —
all local, sub-ms. Then `klog::flush_to_file`
([klog.rs:162](../kernel-wddm/src/klog.rs:162)): synchronous `ZwCreateFile`/`ZwWriteFile` to
`\SystemRoot\Temp\nvwin_klog.txt` at PASSIVE_LEVEL with no timeout.
Nominal ms; during late shutdown (volume dismount) filesystem IO is a
credible multi-second stall and is **not** budget-gated (it is the
evidence-preservation step; gating it would lose the trace). The same
flush runs at `RemoveDevice` entry and `DriverUnload`.

Also on the path: `state_lock` spinlock for the stop plan
(`lock_raise_to_dpc`) — held only for model bookkeeping by the DPC tick
and DDIs; contention is µs-scale. Not a suspect.

## Ranked suspects for the 9m11s restart

1. **Phase 2 serial RPC timeouts against a dead/hung GSP** — the only
   step whose arithmetic naturally produces minutes: ~45 RPCs/channel ×
   0.5–2 s × channels, no early exit, results ignored. Six channels in
   enqueue-stall ≈ 9 min. `[A]`
2. **Phase 1 unbounded poller join** — would hang forever, not 9 min,
   unless the poller was wedged in a submit/notify that eventually
   completed (GPU reset/TDR during shutdown could release it late).
   Unproven either way without a stack; now bounded at 250 ms and
   self-describing in klog. `[A]`
3. **Phase 3 GSP unload waits** — ≤ ~9 s (R620) or ~10–40 s (Ampere);
   contributor, not the whole delay. `[A]`
4. **klog flush file IO during shutdown** — unbounded sync IO, plausibly
   seconds; cannot alone explain 9 min unless the volume stack stalled. `[A]`
5. **Phase 0 `KeFlushQueuedDpcs`** — bounded by DPC runtime in practice;
   suspect only under a wedged dxgkrnl callback. `[A]`

`RemoveDevice` note: with `gsp=None` its channel teardown is local-only
(≤16×20 ms epoch waits + DMA frees), so a slow shutdown that reached
RemoveDevice was most likely already delayed in StopDevice (PnP stop
precedes remove) — or in the unbounded poller join both share.

## Fix: bounded stop budget (this change)

Pure model `StopBudget`
([src/nvidia/src/gpu/stop_budget_model.rs:1](../src/nvidia/src/gpu/stop_budget_model.rs:1), host-tested `[V]`) +
kernel wiring in `kernel-wddm/src/dxgk/stop_trace.rs` (tick =
`KeQueryUnbiasedInterruptTime/10_000`, IRQL PASSIVE_LEVEL):

- **Total budget 5 s** (`STOP_BUDGET_MS`) from Stop/Remove entry. Each
  phase is gated before it starts (`stop_trace::proceed`); on expiry the
  remaining RPC/free phases are skipped.
- **Poller join bounded at 250 ms** (`POLLER_JOIN_TIMEOUT_MS`, relative
  timeout to `KeWaitForSingleObject`; `STATUS_TIMEOUT` detection in the
  pure model). Timeout ⇒ skip *all* teardown/free/unmap and, for
  RemoveDevice, do not free the adapter context — the poller may still
  dereference it. Leak-safe degraded path, returns SUCCESS.
- **In-flight clamping**: the budget deadline is armed as the session
  `rpc_deadline_us` during channel teardown and `stop_live`, clamping
  cmdq-enqueue (2 s), reply (500 ms / caller timeout), multi-page recv
  (1 s overshoot removed), and both HALTED waits. Between channels and
  VASpaces the teardown loops also stop starting new RPCs past the
  deadline, abandoning remaining manager/DMA ownership (leaked, never
  freed under a live GSP) instead of timing out serially.
- **Cleanup phase** (adapter stop/remove, BAR0 unmap, gate reset) still
  runs after expiry **iff** the poller is confirmed stopped; the klog
  flush always runs (evidence preservation).
- Skipped phases null the `hw_exec`/`gsp_session` pointers exactly as a
  completed teardown does (the state `StartDevice` already handles);
  DMA stays pinned/leaked — never freed while GSP or poller may touch it.

Post-fix worst case (R620 path): 5 s budget + ≤ ~25 ms in-flight slice
overshoot + poller join inside budget + local cleanup, **plus** the two
honest residuals that cannot be gated: `KeFlushQueuedDpcs` (phase 0, no
bounded variant exists) and the sync klog flush file IO; plus the
Ampere/R570 unload's own timeouts (phase 3, KMD-lead-owned file) if that
path is live. Expected shutdown stop latency: **≲ 5 s + residuals**,
instead of minutes or forever.

## Tracing: what the next VM run will show

One tag, `KdStopP`, emitted once per phase boundary from the single
`mark()` helper in `stop_trace.rs` (≤ 6 lines per stop; no
per-iteration logging):

`KdStopP a=<phase> b=<elapsed_ms> c=<code> d=<remaining_ms>`

- `a`: 0 VsyncStop, 1 PollerJoin, 2 ChannelTeardown, 3 GspStop, 4 Cleanup
- `c`: 0 = phase completed, 1 = skipped (budget blown), 2 = poller join
  timed out, 3 = cleanup skipped (poller unconfirmed)

On a healthy stop all phases read `c=0` with small `b` deltas. On a
repeat of the incident: a large `b` jump between two consecutive marks
names the slow phase; `a=1 c=2` proves the wedged-poller hypothesis;
`a=2 c=1` proves RPC timeout burn was cut off by the budget. Read the
ring with the existing admin klog IOCTL or either klog dump file (note
the flush at StopDevice end still runs, so the trace survives).

## B5 addendum: post-merge review (stop bounded — what remains?)

State at `d04c81b` (StopBudget + KdStopP merged, no-fake-vblank landed):
the stop path is budget-bounded in the kernel, and the pure sequence is
now host-proven (`stop_budget_model` tests: lifecycle chain
Start→D0→D3→Stop→Stopped step-exact with reverse teardown tags
5,4,3,2,1,1 and the 5 s drain bound; simulated executor over
healthy/channel-wedge/gsp-wedge/poller-wedge/vsync-overrun scripts
proving bounded total, phase order, and leak-safe unwind —
nothing freed/unmapped unless the poller is confirmed stopped).
The lifecycle model intentionally has no RemoveDevice/DriverUnload
events (its kmdod consumer is KMD-lead owned and was not touched):
RemoveDevice reuses the same StopBudget phases, DriverUnload is
terminal bookkeeping after Stopped.

### What the next in-place guest run should show (KdStopP expectations)

Healthy stop — five lines, all `c=0`, total `b=` at phase 4 ≪ 5000,
`d=` decreasing to ~5000−elapsed:

```
StopDevice ...
KdStopP a=0 b=<~0-5>    c=0 d=<~4995>
KdStopP a=1 b=<~1-10>   c=0 d=<~4990>
KdStopP a=2 b=<~10-300> c=0 d=<...>     (channel RPCs completing)
KdStopP a=3 b=<...+0-9000 clamped to budget> c=0
KdStopP a=4 b=<total ≤ ~5000> c=0
```

Discriminating failure shapes:

| Pattern in klog | Meaning | Next action |
|---|---|---|
| `a=1 c=2`, then `a=4 c=3`, **no** a=2/a=3 lines | Poller wedged >250 ms; teardown skipped leak-safe (B2 degraded path) | kd stack of poller thread: expect inside `submit_d3d_async`/sync-exec notify |
| `a=2 b≈5000 c=0`, `a=3 c=1`, `a=4 c=0` | Channel RPC wedge clamped at deadline; GSP stop skipped (DMA pinned) | GSP-alive check; per-channel wedge now bounded — remaining delay is elsewhere |
| `a=0 b=` large (≫10) | Phase-0 residual: `KeFlushQueuedDpcs` waiting on the vsync DPC/dxgkrnl callback | Only unclampable phase; kd stack of the DPC |
| Gap **after** last `a=4 c=0` before StopDevice returns | `klog::flush_to_file()` sync IO (runs after the phase-4 mark) | Volume/filesystem stall during shutdown, not GPU teardown |
| **No KdStopP lines at all** but StopDevice tag present | Delay is *before* the budget begins (nothing precedes it in StopDevice) or in dxgkrnl/PnP sequencing outside the DDI | Guest-side timing of the `shutdown /r` call vs StopDevice tag; suspect OS shutdown services/other devices |
| Repeated `StopDevice` tags | Double-stop (e.g. via StopDeviceAndReleasePostDisplayOwnership at [dxgk.rs:6799](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:6799) delegating into StopDevice) | Second stop is fast (`stop_live` early-outs on halted GSP); count them before attributing the 9 min |
| RemoveDevice: first KdStopP is `a=1` (no a=0 line) | Expected: RemoveDevice stops vsync *before* `begin()` (B5 fix) and pre-existing entry flush also precedes the budget | A long gap between `RemoveDevice` tag and first `KdStopP a=1` = the entry `flush_to_file`, outside the budget |

If a repeat ~9-minute restart now shows an all-fast KdStopP sequence,
the remaining latency is **outside** `DxgkDdiStopDevice` proper:
dxgkrnl/PnP sequencing between DDIs, the post-mark flush, OS shutdown
services, or firmware/VM restart phases — the KdStopP brackets above
are how each is separated. `DriverUnload` emits no KdStopP lines by
design (only the `Unload` tag + flush).

### B5 race audit (no-fake-vblank paths vs stop/TDR)

| # | Race | Verdict |
|---|---|---|
| R-A | Stale fence notified after stop: `QueryCurrentFence` ([dxgk.rs:6690](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:6690)) notifies when `completed != 0 && !is_stale(notified, completed)` | **Safe**: StopDevice zeroes `last_completed_fence` right after the poller join ([dxgk.rs:2245](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:2245)) and StartDevice resets both arrays ([dxgk.rs:1791](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:1791)); in the stop→start window completed reads 0 → no notify, returns 0. Concurrent query during teardown can notify at most once (DIRQL accept gate, R-C). Residual note: fence id 0 is the tracker's "none recorded" sentinel, so a legitimate fence-0 completion is never notified by QueryCurrentFence — consistent with existing tracking, not a regression. |
| R-B | Poller-timeout degraded stop: early return skips the `last_completed_fence` zeroing, poller may still notify | **Consistent**: context is deliberately not freed/unmapped on that path, so late notifies still target live memory; dxgkrnl sees completions for a device it believes stopped — kernel-safe, flagged by `a=1 c=2` + `a=4 c=3` lines for the next run. |
| R-C | Double-notify (poller vs SubmitCommand fast-path vs QueryCurrentFence vs ResetFromTimeout) | **Safe**: all paths funnel through `notify_dma_completed_sync` ([dxgk.rs:4515](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:4515)) → `DxgkCbSynchronizeExecution` serializes at DIRQL on this device → `sync_notify_dma_completed` ([dxgk.rs:4480](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:4480)) returns 0 without calling `DxgkCbNotifyInterrupt` when `accept_completion` rejects the fence as stale/ahead-of-submitted. The pre-check in the caller is racy but the DIRQL gate is authoritative. |
| R-D | VSync timer DPC after remove (display-only) — **FIXED** | RemoveDevice never stopped the timer; `timer_dpc` dereferences the context via the CTX atomic after RemoveDevice freed it. Fixed in `2add16c`: `kmdod::vsync::stop()` at RemoveDevice + DriverUnload entry (dxgk.rs only; kmdod untouched). Full-WDDM path unaffected (timer no longer started there after e11ab8e; GetScanLine now reports a frozen raster — a DWM busy-poll symptom, not a kernel hang; `ScanC` every-1024-calls klog is the evidence instrument). |
| R-E | TDR (ResetFromTimeout [dxgk.rs:6445](/home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:6445)) racing the poller | **Safe-ish**: ResetFromTimeout's plain `notified_fence` store can lose the poller's CAS (poller then skips its notify — the TDR notify covers the fence); reverse order is caught by the DIRQL accept gate (R-C). Poller may still drain the D3D queue during the TDR window (pre-existing; submits are quiesced by dxgkrnl protocol). Stop during TdrResetting is a legal model arm (tested). |
| R-F | DPC (`dxgk_ddi_dpc_routine`) after remove | dxgkrnl-owned DPC: the OS stops interrupt/DPC delivery before RemoveDevice per the WDDM removal contract; no driver-side queue persists past remove. No fix indicated. |
| R-G | StopDeviceAndReleasePostDisplayOwnership double-stop into an already-stopped context | Second pass is bounded and fast: poller already null (join returns stopped), hw_exec null, `stop_live` early-outs on a halted GSP (`fsp_sent=false`, `ready=false`). No action. |

## Verification evidence

- `[V]` Host unit tests for `StopBudget` (elapsed/remaining saturation,
  inclusive expiry boundary, phase proceed/skip + sticky first-blown,
  cleanup gating on poller-stopped, deadline arithmetic, join-timeout
  conversion/status) in
  [stop_budget_model.rs](../src/nvidia/src/gpu/stop_budget_model.rs:1).
- `[A]` This census. No VM/hardware run was performed (per ticket
  constraints); the KdStopP trace above is the instrument for the next
  run.
- `[V]` B5: full-sequence executor + lifecycle-chain tests in
  `stop_budget_model` (bounded/ordered/leak-safe unwind on partial
  failure); race-audit fix `2add16c` gated by fmt/clippy/kernel-check
  and the unsafe/IRQL audits. Still no VM run — the KdStopP patterns
  in the B5 addendum are the discriminating evidence for the next
  in-place guest restart.
