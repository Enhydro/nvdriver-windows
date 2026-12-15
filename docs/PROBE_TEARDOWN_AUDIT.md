# Probe Teardown Audit: End-of-Run Paths in `kernel-wddm`

Evidence tag: `[A]` static analysis only. No VM, hardware, or guest
execution was performed; no fix in this document is applied. Base:
`53cb4966` (`main`). Context: the pinned probe image (`.sys`
`0f48ce4e…`) runs 1800 s and is then torn down; this audit traces every
end-of-run path (Stop / Remove / TDR / power-down / unload) at the
pinned base, prices each blocking step from the constants in the
source, lists resources not unwound on partial failure, and ranks the
ways the guest can hang at shutdown. Companion documents:
[STOP_DEVICE_LATENCY.md](STOP_DEVICE_LATENCY.md) (B2 census + bounded
StopBudget, post-fix total ≲5 s + residuals on the R620 path) and
[POWER_LIFECYCLE_MODEL.md](POWER_LIFECYCLE_MODEL.md) (pure lifecycle
model). This audit re-verifies those claims against the pinned base
and extends them to the paths B2 did not bound.

## Entry-point trace (pinned base)

| Entry | Location | What actually runs at teardown |
|---|---|---|
| `DxgkDdiStopDevice` | [dxgk.rs:2223](../kernel-wddm/src/dxgk.rs:2223) | Budget-bounded phases 0–4: vsync stop → poller join (250 ms) → channel teardown (deadline-clamped RPCs) → `stop_live` → local cleanup → klog flush. Returns SUCCESS on every degraded path. |
| `DxgkDdiStopDeviceAndReleasePostDisplayOwnership` | [dxgk.rs:7695](../kernel-wddm/src/dxgk.rs:7695) | Zeroes the 0x28 display-info buffer, delegates verbatim to StopDevice. A second stop is fast and safe (see Partial-init matrix). |
| `DxgkDdiRemoveDevice` | [dxgk.rs:2373](../kernel-wddm/src/dxgk.rs:2373) | **Pre-budget**: vsync stop + full klog flush, _then_ `stop_trace::begin()` ([dxgk.rs:2397](../kernel-wddm/src/dxgk.rs:2397)). Channel teardown with `gsp=None` (local only), session `destroy` (not `stop_live`), BAR unmap, ctx pool free, admin-device destroy. |
| `DxgkDdiUnload` | [dxgk.rs:3850](../kernel-wddm/src/dxgk.rs:3850) | vsync stop + klog flush + admin destroy. **Nothing else** — no poller join, no ctx/hw_exec/GSP teardown (see P2). |
| `DxgkDdiSetPowerState` (D3/D0) | [dxgk.rs:3667](../kernel-wddm/src/dxgk.rs:3667) | Model plan logged only; vblank drain seat; pure `wddm_state` store. No quiesce/drain/GSP stop executes (see P8). Itself non-blocking. |
| `DxgkDdiResetFromTimeout` / Restart | [dxgk.rs:7177](../kernel-wddm/src/dxgk.rs:7177), [dxgk.rs:7236](../kernel-wddm/src/dxgk.rs:7236) | Local, wait-free: vblank TDR drain under `state_lock`, ≤16-channel fence fixup loop with semaphore volatile writes + sync notifies, model state store. No GSP/channel rebuild executes despite the model plan. |
| `DxgkDdiNotifySurpriseRemoval` | [dxgk.rs:7773](../kernel-wddm/src/dxgk.rs:7773) | Model plan logged (zero GPU steps), vblank software drain (`hw_permit=false`), active-ctx cleared. **Stops nothing**: poller, vsync timer, GSP all keep running until RemoveDevice (see P6). |
| Shutdown notification | — | None registered (no `IoRegisterShutdownNotification` in `kernel-wddm/src/`); shutdown arrives as ordinary PnP D3→Stop→Remove→Unload sequencing. |

## Blocking census at `53cb4966` (post-B2 constants)

StopDevice phases and budgets are as censused in
[STOP_DEVICE_LATENCY.md](STOP_DEVICE_LATENCY.md): 5 s total budget
(`STOP_BUDGET_MS`, [stop_budget_model.rs:21](../src/nvidia/src/gpu/stop_budget_model.rs:21)),
250 ms poller join ([stop_budget_model.rs:27](../src/nvidia/src/gpu/stop_budget_model.rs:27),
[dxgk.rs:5498](../kernel-wddm/src/dxgk.rs:5498)), in-flight RPC clamping
via `rpc_deadline_us`/`effective_deadline`
([gsp_session.rs:90](../kernel-wddm/src/gsp_session.rs:90)), R620
`stop_live` HALTED waits 5 s + 2 s clamped
([gsp_session.rs:749](../kernel-wddm/src/gsp_session.rs:749)). The
following steps were **not** bounded by B2 and remain live at teardown:

| # | Step | Bound at base | Worst case |
|---|---|---|---|
| 1 | Ampere/R570 unload RPCs: display-client free 3 s ([ampere.rs:2874](../kernel-wddm/src/gsp_session/ampere.rs:2874)) + `UNLOADING_GUEST_DRIVER` 3 s + MAILBOX0 wait 2 s ([ampere.rs:2897](../kernel-wddm/src/gsp_session/ampere.rs:2897)) | Own constants only; `ampere.rs` contains **zero** `rpc_deadline_us` references — the StopBudget deadline never reaches this path | ≥8 s **after** the 5 s budget is already consumed by phases 2/3 gating; phase gate controls only when it may _start_ |
| 2 | Ampere WPR teardown: FWSEC-SB + Booter Unload poll loops (`POLL_LIMIT = 4_000_000` MMIO iterations, [ampere.rs:217](../kernel-wddm/src/gsp_session/ampere.rs:217); loops in [ga10x_boot.rs:122](../src/nvidia/src/gpu/ga10x_boot.rs:122)/[ga10x_boot.rs:138](../src/nvidia/src/gpu/ga10x_boot.rs:138), no sleep) + driver-store firmware reads ([firmware.rs:153](../kernel-wddm/src/firmware.rs:153), synchronous `ZwCreateFile`/`ZwReadFile`) | Iteration-bounded, not time-bounded; file IO unbounded | Seconds per poll loop at VFIO MMIO latency (4 M iterations × several loops in reset+run); file reads stall unboundedly on a wedged volume stack |
| 3 | `kmdod::vsync::stop()` → `KeFlushQueuedDpcs` ([vsync.rs:152](../kernel-wddm/src/dxgk/kmdod/vsync.rs:152)) | No timeout parameter exists in the API | Unbounded iff the vsync DPC (dxgkrnl callback at DIRQL) wedges. In StopDevice it is phase 0 (marked after); in RemoveDevice/Unload it runs **before** `begin()` — invisible to KdStopP `b=` |
| 4 | `klog::flush_to_file()` ([klog.rs:177](../kernel-wddm/src/klog.rs:177)): sync `ZwCreateFile`/`ZwWriteFile`/`ZwClose` to `\SystemRoot\Temp\nvwin_klog.txt`, no timeout | Unbounded sync IO | Nominal ms; late-shutdown volume dismount stalls for seconds–minutes. Runs at StopDevice _after_ the final KdStopP mark ([dxgk.rs:2368](../kernel-wddm/src/dxgk.rs:2368)), at RemoveDevice entry _before_ the budget ([dxgk.rs:2382](../kernel-wddm/src/dxgk.rs:2382)), and at Unload ([dxgk.rs:3856](../kernel-wddm/src/dxgk.rs:3856)) |
| 5 | Poller thread body ([dxgk.rs:5237](../kernel-wddm/src/dxgk.rs:5237)): checks `poller_stop` once per iteration; iteration may block in `submit_d3d_async`/sync-exec notify against a wedged GPU | Join bounded at 250 ms, but Stop/Remove then return SUCCESS with the thread still live (see P2/P5) | Join itself ≤250 ms; the _consequence_ (live thread at unload) is unbounded |
| 6 | `state_lock` spinlock acquisitions in Stop/Remove/TDR/power ([dxgk.rs:2249](../kernel-wddm/src/dxgk.rs:2249) et al.) | Spinlock: unbounded spin if a holder wedges at DISPATCH on another CPU | µs nominal; hangs only behind a wedged DDI holder. GetScanLine double-lock (B4 F1) is already fixed at this base — single acquisition ([dxgk.rs:3502](../kernel-wddm/src/dxgk.rs:3502)) |

Checked-safe at this base (no action): ResetFromTimeout/Restart contain
no waits at all (≤16 local fixups); `stop_vblank` drain is bounded by
the staged-flip count and its only MMIO is one EN read/write under
`hw_permit` ([vblank_chain.rs:1766](../kernel-wddm/src/vblank_chain.rs:1766));
`destroy_admin_device` is local bookkeeping ([admin.rs:824](../kernel-wddm/src/admin.rs:824));
`MappedBar0` unmapped reads return `u32::MAX`, writes no-op, `unmap`
idempotent ([pci.rs:24](../kernel-wddm/src/pci.rs:24)) — double-stop and
stop-then-remove unmaps are safe.

### Post-B2 worst-case teardown totals

| Scenario | Worst case at `53cb4966` |
|---|---|
| Healthy stop (either arch) | ≪1 s; all KdStopP `c=0` |
| R620/GB202, wedged GSP | 5 s budget + phase-0 residual + final flush (items 3–4) |
| Ampere/GA10x, wedged GSP (the VFIO probe target) | ≤5 s clamped channels + ≥8 s unclamped unload RPCs/MB wait + WPR poll spins + driver-store reads ⇒ realistically **15–45 s**, file-IO tail unbounded |
| Remove after poller-timeout degraded stop | Pre-budget vsync flush + entry klog flush unbounded; join 250 ms; then SUCCESS with live poller (P2) |

## Partial-init unwind matrix

Every `StartDevice` failure return and every degraded teardown state,
traced to what Stop/Remove later does with it. "Clean" = teardown
releases everything Start acquired; leaks named explicitly are
leak-safe by design (never freed under a live GSP/poller).

| Init state when teardown arrives | Stop/Remove behaviour | Verdict |
|---|---|---|
| AddDevice pool alloc fails | No ctx exists; PnP never calls Start/Stop/Remove for it | Clean |
| `DxgkCbGetDeviceInformation` fails ([dxgk.rs:1852](../kernel-wddm/src/dxgk.rs:1852)) | Return before BAR map; `bar0_map` still the zeroed unmapped value; hw_exec/GSP session exist (AddDevice allocations, all-zero channels) | Clean: Remove frees manager+session+ctx, unmap no-ops |
| BAR0 `MmMapIoSpaceEx` fails ([dxgk.rs:1882](../kernel-wddm/src/dxgk.rs:1882)) | Same as above | Clean |
| Identity probe fails ([dxgk.rs:1904](../kernel-wddm/src/dxgk.rs:1904)) | BAR0 unmapped exactly once before return; no poller/GSP started | Clean (same teardown as above) |
| FLR/SBR remap after reset fails ([dxgk.rs:2036](../kernel-wddm/src/dxgk.rs:2036), [dxgk.rs:2108](../kernel-wddm/src/dxgk.rs:2108)) | `bar0_map` left unmapped, but StartDevice **continues**: `try_start_live` runs against an unmapped BAR (reads `MAX`, fails soft), poller started, SUCCESS returned | **Not unwound — silent dead device** (P9). Teardown itself is safe (unmapped guards) |
| FLR returns `STATUS_PENDING` (SBR restart pending, [dxgk.rs:2026](../kernel-wddm/src/dxgk.rs:2026)) | GSP boot skipped on the dying instance; poller still started; SUCCESS. PnP stop/removes this instance onto the reset GPU | Safe; poller joins normally at Stop |
| GSP boot fails, FLR retry fails ([dxgk.rs:2094](../kernel-wddm/src/dxgk.rs:2094)) | StartDevice still returns SUCCESS (local RmServer fallback); session DMA state is whatever the failed boot left; `stop_live` early-outs or HALTED-checks then `release_dma` | Clean enough: Stop handles `!ready && !fsp_sent` |
| Poller join times out in Stop ([dxgk.rs:2273](../kernel-wddm/src/dxgk.rs:2273)) | Early SUCCESS return: `hw_exec`/`gsp_session` pointers **not** nulled, BAR0 stays mapped, poller thread ref kept, fences not zeroed | **Degraded-live** (P5): next StartDevice reuses the wedged poller (`start_hw_completion_poller` early-outs on non-null thread, [dxgk.rs:5452](../kernel-wddm/src/dxgk.rs:5452)) and resets fences under it |
| Poller join times out in Remove ([dxgk.rs:2410](../kernel-wddm/src/dxgk.rs:2410)) | Early SUCCESS: ctx **not freed** (correct — poller dereferences it), but PnP believes the device is gone; DriverUnload follows with the poller still live | **Escalates at Unload** (P2) |
| Budget blown before ChannelTeardown (Stop/Remove) | `hw_exec` pointer nulled, manager + all channel DMA **leaked** (never freed); GSP DMA stays valid memory | Leak-safe by design; but see P3 for the _within_-channel case, and P7 for restart |
| Budget blown inside channel teardown | Loop breaks between channels; remaining channels' DMA leaked with the manager pool — **but** `teardown_and_free` always frees the manager pool itself ([hw_exec.rs:2845](../kernel-wddm/src/hw_exec.rs:2845)), and the in-flight channel's DMA was already `.take()`-freed by `destroy_channel` (P3) | Mixed: between-channel leak-safe, within-channel not |
| Budget blown before GspStop | `gsp_session` pointer nulled without `stop_live`/`destroy`; session struct + DMA leaked | Leak-safe by design |
| Double Stop (Stop + AndRelease-delegated Stop, or Stop→Start→Stop) | Second pass: vsync stop again, poller null→stopped, `stop_vblank(hw_permit=true)` against unmapped BAR (guarded), hw_exec null, `stop_live` early-out (`fsp_sent=false`) | Safe and fast |
| Remove without prior Stop (surprise/failure) | Channels torn down with `gsp=None`: no RPCs, but `destroy_channel` still `.take()`-frees **all** channel/vaspace DMA while the GSP session is still live; then session `destroy` (skips `release_dma` iff `fsp_sent`, else frees DMA + struct) | **DMA freed under live GSP** (P3) |
| Stop→Start restart, same instance | `hw_exec` was pool-freed by the first teardown and nulled; **never reallocated** (only allocation site is AddDevice, [dxgk.rs:1774](../kernel-wddm/src/dxgk.rs:1774)). All hw paths null-check and silently no-op forever | **Channels permanently lost after first stop** (P7); teardown stays safe |
| DriverUnload after any of the above | vsync stop + flush + admin destroy only; ctx/hw_exec/GSP/poller untouched; vsync timer block never freed (`free()` is `#[allow(dead_code)]`, [vsync.rs:162](../kernel-wddm/src/dxgk/kmdod/vsync.rs:162)) | Relies entirely on PnP Stop+Remove having run clean (P2) |

## Ranked findings (harm order) and minimal fix proposals

Fixes are **proposed only** — none applied by this audit. Each names
the smallest change that removes the harm.

**P1 — Ampere/R570 unload is completely outside the StopBudget.**
`ampere.rs` never reads `rpc_deadline_us` (zero references at base):
free-client RPC 3 s + unload RPC 3 s + MAILBOX0 2 s + FWSEC/Booter
`POLL_LIMIT` MMIO spins + driver-store `ZwReadFile`
([ampere.rs:2897](../kernel-wddm/src/gsp_session/ampere.rs:2897)). On
the Ampere VFIO probe target this is the live phase-3 path on every
teardown, so phase 3 can burn ~15–45 s after the 5 s budget expires —
bounded, but the single largest remaining shutdown latency and a
false "budget blown" signal in KdStopP (`a=3` elapsed ≫5000 with
`c=0`). _Fix (KMD-lead-owned file — owner approval needed):_ clamp
`ampere_rpc_r570` timeouts and the MAILBOX0/FWSEC/Booter waits with
`effective_deadline(rpc_deadline_us)` exactly as the R620 helpers do;
or, minimally, arm a dedicated unload deadline at `stop_live` entry
and skip WPR teardown (keep DMA pinned) once it expires.

**P2 — `DriverUnload` can unload the image under a live poller
thread.** Unload ([dxgk.rs:3850](../kernel-wddm/src/dxgk.rs:3850))
never joins the poller and never tears down ctx/hw_exec/GSP. The
normal PnP sequence (Stop→Remove→Unload) makes this safe _unless_
Remove took the poller-timeout degraded path (ctx deliberately
leaked, poller live — the exact path designed for a wedged poller):
Unload then tears down the admin device and returns while the poller
keeps executing `hw_completion_poller` in the unloading image —
bugcheck/hang at shutdown, indistinguishable from a guest wedge.
_Fix:_ in Unload, if `LIVE_ADAPTER_COUNT > 0` or any active ctx
exists, run the same bounded poller join first and, on timeout, leak
everything (skip admin destroy too) rather than completing unload
teardown; at minimum log a distinct `KdUnloadLive` tag so the next
run names it. (True fix for a wedged thread in an unloading image is
impossible — the proposal only makes the degraded choice explicit
and observable instead of silent.)

**P3 — `destroy_channel` frees DMA under a possibly-live GSP.**
After the serial RPCs (each `let _ =`, results ignored), the tail
unconditionally `.take()`s every channel/sibling/vaspace DMA handle
([hw_exec.rs:2454](../kernel-wddm/src/hw_exec.rs:2454) ff.), and
`DmaAllocation`'s `Drop` frees the contiguous allocation
([dma.rs:158](../kernel-wddm/src/dma.rs:158)). When the RPCs timed
out at the stop deadline, or when Remove passes `gsp=None` while the
session is still live, the GSP may still hold channel references to
pages just returned to the memory manager — DMA into freed pages.
B2's leak-safe claim holds only _between_ channels (loop breaks),
not within the in-flight one. _Fix:_ track whether the channel's RPC
sequence completed (any `Err`/timeout → skip the `.take()`s, leak
the handles with the manager); same guard when `gsp` is `None` but a
live session exists. Smallest form: pass a `completed: bool` from the
RPC block to the free tail.

**P4 — Pre-budget unbounded steps in Remove are invisible to
KdStopP.** RemoveDevice runs `vsync::stop()` (`KeFlushQueuedDpcs`,
no timeout exists) and a full klog flush to file _before_
`stop_trace::begin()` ([dxgk.rs:2380](../kernel-wddm/src/dxgk.rs:2380)–[dxgk.rs:2397](../kernel-wddm/src/dxgk.rs:2397)).
A hang there shows as a `RemoveDevice` tag followed by silence — no
phase line can ever name it. _Fix:_ move `begin()` to RemoveDevice
entry (before vsync stop, mirroring StopDevice phase 0) and mark
phase 0 after it; keep the entry flush but move it after the budget
marks (or accept it as a named residual with its own tag pair).

**P5 — Poller-timeout degraded stop poisons the next Start.**
Stop returns SUCCESS with `hw_exec`/`gsp_session` live, BAR0 mapped,
and `poller_thread` non-null ([dxgk.rs:2273](../kernel-wddm/src/dxgk.rs:2273)).
The next StartDevice resets fences/queues under the still-running
poller and `start_hw_completion_poller` early-outs, so the wedged
thread becomes the permanent poller. Bounded (each re-stop costs
250 ms) but every later teardown inherits the wedge, feeding P2.
_Fix:_ on poller timeout, null nothing (current, correct) but record
the degraded state in the ctx (e.g. reuse `poller_stop` + a klog tag
already emitted as `a=1 c=2`) and have StartDevice fail fast with a
distinct status instead of silently adopting the wedged thread — or
explicitly document adopt-and-continue as the intended semantics.

**P6 — SurpriseRemoval stops nothing.** It logs the CPU-only model
plan and drains vblank state, but the poller keeps MMIO-reading and
submitting to a vanished device, and the vsync timer keeps firing,
until RemoveDevice joins the poller (250 ms bounded). Combined with
a poller-timeout Remove it feeds P2. _Fix:_ set `poller_stop` and
call `vsync::stop()` in NotifySurpriseRemoval (both are
device-gone-safe: atomic store + timer cancel/flush, no MMIO), so
the only live thread across the surprise→remove window is none.

**P7 — `hw_exec` is never reallocated; Stop→Start loses hardware
channels permanently.** Sole allocation is AddDevice
([dxgk.rs:1774](../kernel-wddm/src/dxgk.rs:1774)); teardown frees the
pool and nulls the pointer; StartDevice never reallocates, and every
consumer null-checks into a silent no-op. Not a hang — a probe that
stop/starts the device mid-run (PnP restart, FLR SBR cycles creating
a _new_ instance are fine; same-instance restarts are not) silently
loses all hw submission. _Fix:_ in StartDevice, if `hw_exec` is null,
`HwExecManager::alloc_uninit()` (and likewise re-create `gsp_session`
if the GspStop skip-branch nulled it — today that branch leaks the
struct _and_ loses the session for the next start).

**P8 — SetPowerState D3 executes none of the lifecycle model's
quiesce/drain/GSP-stop.** The kernel logs `PwrPlan` then stores
`wddm_state` ([dxgk.rs:3690](../kernel-wddm/src/dxgk.rs:3690)–[dxgk.rs:3715](../kernel-wddm/src/dxgk.rs:3715)):
poller and GSP keep running across D3, D0 does not restart them.
D3→Stop at shutdown is still bounded via StopDevice, so this is not
itself a shutdown hang; the risk is a D3→D0 cycle during the 1800 s
probe wedging the poller in submits against a powered-down GPU,
feeding P5. _Fix (design decision):_ either execute the model's
QuiesceSubmissions+DrainFences(5 s) at D3, or explicitly waive it in
both the model doc and a klog tag so `PwrPlan` stops implying a
drain that never happens.

**P9 — StartDevice returns SUCCESS with BAR0 unmapped after FLR
remap failure.** Both FLR retry sites fall through with an unmapped
BAR ([dxgk.rs:2036](../kernel-wddm/src/dxgk.rs:2036),
[dxgk.rs:2108](../kernel-wddm/src/dxgk.rs:2108)): GSP boot fails soft
on `MAX` reads, poller starts, SUCCESS returned. Teardown remains
safe (unmapped guards), but the probe silently runs 1800 s against a
dead device and every later symptom is misattributed. _Fix:_ if the
remap returns `None`, unmap-and-return `INSUFFICIENT_RESOURCES`
(mirroring the initial map failure at [dxgk.rs:1882](../kernel-wddm/src/dxgk.rs:1882))
instead of continuing.

**P10 — Final klog flush after the last KdStopP mark can hang the
return.** StopDevice marks phase 4 complete, resets the gate, then
synchronously creates/writes/closes `\SystemRoot\Temp\nvwin_klog.txt`
([dxgk.rs:2368](../kernel-wddm/src/dxgk.rs:2368),
[klog.rs:177](../kernel-wddm/src/klog.rs:177)). A late-shutdown volume
stall hangs StopDevice _after_ an all-fast KdStopP sequence —
operator-visible as a stop hang with a clean trace. This is the
evidence-preservation step, so removing it would lose the trace;
_Fix (optional):_ emit one post-flush tag (`KdStopDone`) so a hang in
the flush is separable from post-DDI dxgkrnl time, and/or skip the
flush when `StopBudget` observed a poller timeout (the ring is read
via the admin IOCTL path anyway).

## What the probe teardown should show (KdStopP reading guide)

Healthy Ampere teardown within budget: five `KdStopP` lines `c=0`,
phase-4 `b=` ≪5000, followed within a second by PnP Remove/Unload
tags. Discriminating failure shapes at the pinned base:

| Pattern | Meaning |
|---|---|
| `a=2 b≈5000 c=0` then `a=3 b=` jumps to ≫5000 before `c=0` | **P1**: Ampere unload running past the budget (its own 3 s+3 s+2 s+spins). Confirm with `AmpUnl*` tags after the phase-3 mark |
| `a=1 c=2`, `a=4 c=3`, then Unload tag with guest wedge | **P2** poller-timeout degraded remove + unload under live poller |
| `RemoveDevice` tag, long silence, first `KdStopP a=1` | **P4**: pre-budget vsync flush and/or entry klog flush (RemoveDevice [dxgk.rs:2380](../kernel-wddm/src/dxgk.rs:2380)–[dxgk.rs:2397](../kernel-wddm/src/dxgk.rs:2397)) |
| All-fast KdStopP, StopDevice return delayed | **P10** post-mark flush, or dxgkrnl/PnP time outside the DDI |
| `GspLeakDm` present | GSP never confirmed HALTED; DMA pinned (correct) — teardown after this is local-only and fast |
| No `KdStopP` at all for a stop | Delay is before `begin()` (P4 sites) or outside the DDI entirely |

## Evidence and scope notes

- All line citations verified by reading the pinned-base sources in
  this worktree; every timeout above is quoted from its constant at
  `53cb4966`. No code was changed by this audit.
- `ampere.rs` is KMD-lead-owned and listed do-not-edit for this lane;
  P1's fix is therefore a proposal to its owner, not a local patch.
- B2's bounded-stop claims re-verify at this base for the R620 path;
  the B5 race audit (fence notify vs stop) was not re-litigated here
  beyond the Unload interaction in P2.
