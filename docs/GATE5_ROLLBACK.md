# Gate-5 Rollback Safety Net

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`gate5_rollback_model.rs`](../src/nvidia/src/gpu/display/gate5_rollback_model.rs) (unit tests in [`gate5_rollback_model/tests.rs`](../src/nvidia/src/gpu/display/gate5_rollback_model/tests.rs), seeded property sweep in [`fuzz_gate5_rollback.rs`](../src/nvidia/tests/fuzz_gate5_rollback.rs)): the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of what happens when the first real-panel modeset (gate 5, displayId `0x800`, 1920x1080@60 DP) fails or hangs partway. The guarantee: every gate-5 mutation unwinds in exact order, `hw_gate` returns to DENY, the hardware-vblank chain is disarmed before anything it could notify about is torn down, the result is either clean, OS-reclaimable, or explicitly held for a confirmed reset — and a write-ahead journal survives in the klog ring's shadow so the failing step can be bisected from logs alone. **[A]**

## Forward Mutations Being Undone (`[A]`)

**[A]** The forward sequence mirrors `first_modeset_model` plus `evo_bringup` (`advance_allocation` -> `arm_notifiers` -> `kick_interlocked` -> head arm). Each step acquires named holdings (`Resource` bits); rollback clears exactly the holdings the completed prefix took. **[A]**

| # | Forward step | Holdings acquired |
|---|---|---|
| 0 | `AuxPowerD0` | AUX link power |
| 1 | `WriteLinkConfig` | DPCD link config |
| 2 | `TrainLink` | Trained link state |
| 3 | `AllocRootCaps` | RM common + root caps objects |
| 4 | `RegisterPushBuffers` | Registered Core/Window pushbuffer DMA |
| 5 | `AllocChannels` | Core + Window EVO channels |
| 6 | `AllocIsoResources` | ISO ctxdma, notifier DMA, pinned scanout surface |
| 7 | `ArmNotifiers` | Armed channel notifiers |
| 8 | `HwGateAllow` | `hw_gate` in-progress latch |
| 9 | `PublishCore` | Core UPDATE published (PUT attempted) |
| 10 | `PublishWindow` | Window UPDATE published |
| 11 | `ArmHead` | Head armed in vblank chain, VSYNC IRQ on, flip queued |
| 12 | `SetVisible` | Source visible |

## Exact Undo Order (`[A]`)

**[A]** `plan_undo(completed)` emits the conditional prefix, then release tiers, then the gate/journal tail. The full-prefix plan is 15 steps; its per-step budgets sum to 2235 ms inside the shared 5000 ms `StopBudget`. **[A]**

| Order | Undo step | Budget | Class | Releases |
|---|---|---|---|---|
| 1 | `DisarmVblankChain` (iff step 11 ran) | 0 ms | local | head armed |
| 2 | `MaskInterrupts` (iff step 7+ ran) | 10 ms | local | — |
| 3 | `BlankHead` (iff step 9 ran) | 25 ms | bounded | visible |
| 4 | `ProveQuiesce` (iff step 9 ran) | 250 ms | quiesce gate | — |
| 5 | `TeardownEvoChannels` | 750 ms | bounded | channels, notifiers armed, both published bits |
| 6 | `UnregisterPushBuffers` | 400 ms | bounded | pushbuffers |
| 7 | `FreeSurfacePin` | 100 ms | bounded | surface pin |
| 8 | `FreeNotifierDma` | 100 ms | bounded | notifier DMA |
| 9 | `FreeIsoCtxdma` | 100 ms | bounded | ISO ctxdma |
| 10 | `FreeRootCaps` | 300 ms | bounded | root caps |
| 11 | `SorDpPowerDown` | 100 ms | bounded | trained link |
| 12 | `ClearLinkConfig` | 50 ms | bounded | link config |
| 13 | `AuxPowerD3` | 50 ms | bounded | AUX power |
| 14 | `ReturnGateDeny` (iff step 8 ran) | 0 ms | local | gate latch |
| 15 | `SealJournal` | 0 ms | local | — (seals `Terminal`) |

**[A]** Ordering rationale, each link load-bearing: disarm before mask before blank, so once rollback starts no hardware vblank can emit a notify or complete a flip (the composed `VblankNotifyChain` fails `hardware_vblank` closed while disarmed, and software ticks never advance it). Blank + quiesce before channel teardown, because a PUT was attempted and `evo_bringup::teardown` refuses teardown without scanout quiescence. Channel teardown before the ISO frees — the one deviation from strict reverse-forward order: a live channel may still reference its ctxdma, notifier DMA, and pinned surface, so those frees wait for teardown, exactly as pushbuffer DMA waits in `evo_bringup::unwind` (channels, then DMA, then root/common). The link tail (SOR/DP power-down, config clear, AUX D3) runs last among GPU steps: cutting the link under a possibly-scanning head is never the first move. `ReturnGateDeny` and `SealJournal` are local CPU steps and run even after budget expiry or a held failure, so `hw_gate` is deny-by-default again and the journal always seals. **[A]**

**[A]** The persisted `hw_gate` kick counter is monotonic and is never rewound by rollback; returning to DENY means clearing the in-progress latch so the next request re-evaluates the gate from scratch. **[A]**

## Behaviour at Every Failure Point (`[A]`/`[V]`)

**[A]** Three fault shapes, one deterministic answer each: **[A]**

- **Forward failure at step k** (`FailedAt`): step k never applied; rollback unwinds the completed prefix only. With no injected rollback fault this always ends `Clean` — resources fully unwound, gate (if taken) back to DENY. This is proven for all 14 prefix lengths (0..13 plus the completed run) in the property test. **[V]**
- **Unconfirmed PUT** (`PutUnconfirmed` at step 9): the plan gains `BlankHead` + `ProveQuiesce` before teardown. If quiescence never proves, the terminal is `Held`: channels, pushbuffers, surface, notifier, ctxdma, and root stay pinned (nothing a live engine may touch is freed), the gate still returns to DENY, and release happens only via `release_after_confirmed_reset` after the platform proves engine/firmware reset destroyed the objects — the same contract as `evo_bringup`'s Held state. **[A]**
- **Rollback-step failure**: `BlankHead` / `ProveQuiesce` / `TeardownEvoChannels` / `UnregisterPushBuffers` failures (including unverified pushbuffer retirement, the `ResetRequired` case) freeze every remaining holding as `Held`. Failures in the free/link tail leak only their own resource (`LeakedSafe`): the OS reclaims it at unload, and stop/remove + device-stack restart recovers the VM with no guest restart. Budget expiry behaves like the `StopBudget` phases it reuses: bounded steps skip (`SkippedBudget`, first skip recorded), local steps always run. **[A]**

**[V]** The 4000-case seeded sweep asserts, for random prefixes/faults/budgets: journal seals to the terminal status, `vblank_at_seal == 0` (no stale notify after rollback, including with a flip queued at `ArmHead`), gate returns to DENY iff the latch was taken, held/leaked masks are disjoint subsets of the initial holdings, local steps are always `Ok`, and the no-fault/full-budget path always ends `Clean`. **[V]**

## Lifecycle Interplay While the Head Runs (`[A]`)

**[A]** `plan_for_event` decides the undo subset for external events arriving with the head running, in `power_lifecycle_model` vocabulary: **[A]**

| Event | Undo subset | Lifecycle | Head saved? | Guest restart |
|---|---|---|---|---|
| `DxgkDdiResetFromTimeout` | full rollback (disarm first) | `TdrResetting` | no | no |
| `DxgkDdiRestartFromTimeout` | none (forward re-runs from scratch; stays `TdrResetting` while holdings remain) | `RunningD0` iff mask 0 | no | no |
| `DxgkDdiStopDevice` | full, bounded by the same 5 s budget | `Stopping` | no | no |
| `DxgkDdiRemoveDevice` | full, bounded; local cleanup still requires the poller-stopped rule | `Stopping` | no | no |
| `SetPowerState` D3 / hibernate entry | disarm + mask + blank only; all holdings retained | `TransitioningD3` | yes | no |
| Resume D0, saved state valid | disarm + mask only (chain stays disarmed until revalidated) | `ResumingD0` | yes | no |
| Resume D0, saved state invalid | full rollback | `ResumingD0` | no | no |
| Surprise removal | CPU-only subset (no GPU-touching step) | `SurpriseRemoved` | no | no |

**[A]** Two rules deserve emphasis. TDR never restores head state into a stale vblank chain: restart re-runs the forward gate-5 sequence. And no valid transition requires a guest restart — the only `guest_restart_required = true` outcome is a bad (state, event) pair where no plan exists at all. Hibernate preserves the journal in the memory image; the resume rules above treat it exactly like D3. **[A]**

## Watchdog Journal: Bisecting a Hang From the Ring Alone (`[A]`)

**[A]** The 16 KiB klog ring is overwritten in normal operation, so the gate-5 journal is structured state, not text: a 64-entry x 16-byte ring (1024 B) in nonpaged adapter context. Each entry is `[seq u32 LE][step_id u16 LE][status u8][reserved u8][elapsed_ms u32 LE][detail u32 LE]`; step ids are forward indices 0..12 and undo ids 16..30 (stable enums in the model). The discipline is write-ahead: an `Intent` entry is recorded **before** a step runs and its outcome (`Ok`/`Failed`/`SkippedBudget`/`SkippedDependency`/`Held`) after. A hang inside a step therefore leaves exactly one unclosed intent — `last_unclosed()` names the hung step, and everything before it is proven `Ok`. The final entry seals the attempt (`SealedClean`/`SealedLeaked`/`SealedHeld`) and makes the journal immutable. Worst case per attempt is 57 entries (13 forward intent+outcome pairs, 15 undo pairs, seal), inside the 64-entry cap; older attempts wrap out, which is fine because the in-flight attempt is always the newest. **[A]**

**[A]** Text klog stays change-only and small. Every journal *outcome* (never intents) mirrors to one `klog::record` line: tag `G5Rb` for undo outcomes, `G5Jnl` for the seal and the four forward checkpoints (gate allow, core publish, head arm, visible), `G5Fail` for `Failed`/`Held` outcomes. Fields pack as `a = step_id | status_code << 16`, `b = elapsed_ms`, `c = completed_mask`, `d = budget_remaining_ms` (`klog_fields`). Worst case is 19 records (~1 KiB, ~6% of the ring) per attempt regardless of retries. Bisect procedure from a captured ring alone: find the last `G5Jnl` seal (or its absence), then the highest-sequence `G5Rb` outcome; the next step id with no outcome is where it hung, and `b`/`d` say how long it had and how much budget remained. **[A]**

**[A]** What the KMD must log at each gate-5 step, minimally: binary intent+outcome for every forward and undo step (journal only, zero text bytes); text record on outcome change for undo steps and seal; text checkpoint only at the four forward milestones above. Nothing per-vblank, per-flip, or per-poll — quiesce polling records only its final outcome. **[A]**

## BasicDisplay Fallback Runbook (No Guest Restart) (`[A]`)

**[A]** Goal: a wedged gate-5 attempt leaves the VM on the Microsoft Basic Display Driver so the guest stays usable and the crash/hang evidence (klog dump file + journal flush) can be collected. Official-tooling sequence, guest-side, after the journal seals `Clean` or `LeakedSafe` (if `Held`, do the confirmed-reset path first or power-cycle the VM — do not pull the driver under a held engine): **[A]**

1. Stop the device stack: `pnputil /stop-device <instance-id>` (bounded by the same stop budget; this is where `LeakedSafe` still stops cleanly). **[A]**
2. Remove our driver package: `pnputil /delete-driver nvdriver_wddm.inf /uninstall`. **[A]**
3. Rescan: `pnputil /scan-devices`. Windows PnP binds the inbox Basic Display driver to the GPU with no reboot. **[A]**
4. Verify in Device Manager: *Display adapters* shows the GPU as "Microsoft Basic Display Driver", and the display works at a basic mode. **[A]**
5. Collect evidence before any reinstall: the `nvwin_klog.txt` dump and the journal dump (proposed kernel change below). **[A]**
6. Roll back to `nvdriver_wddm.sys` when ready: `pnputil /add-driver packaging\inf\nvdriver_wddm.inf /install`, then `pnputil /enable-device <instance-id>` (or `/restart-device`). **[A]**

**[A]** If step 1 itself wedges past the OS stop timeout, the honest fallback is a VM power-cycle from the hypervisor, not a guest restart command — the guest never gets to run one. **[A]**

## Proposed Kernel Changes (Not in This Ticket) (`[A]`)

**[A]** `kernel-wddm` is untouched here. For the KMD lead, in dependency order: **[A]**

1. Add the 1024 B journal to adapter context; record intent before and outcome after every gate-5 forward/undo step, with the monotonic tick as `elapsed_ms`.
2. Emit the change-only text records (`G5Rb`/`G5Jnl`/`G5Fail`) from the same outcome points via `klog_fields`; keep intents binary-only.
3. Order the existing teardown paths to the pinned plan: disarm chain + mask interrupts before blank/teardown/frees in `StopDevice`, TDR reset, and D3 entry; prove quiescence (bounded notifier poll) before channel teardown after any PUT.
4. Wire `plan_for_event` subsets into `DxgkDdiResetFromTimeout`/`RestartFromTimeout`, `StopDevice`/`RemoveDevice`, and `SetPowerState` D3/resume (resume with invalid saved head state = full rollback).
5. Source `verified_pushbuffer_retirement` from the existing PB-retirement proof before unregistering; otherwise take the Held path.
6. Flush the binary journal (existing dump-file mechanism, new `nvwin_g5_journal.bin`) on `StopDevice` and on seal, so a hang survives without KDNET.

## Verification (`[V]`)

**[V]** Unit tests pin the exact 15-step full plan and its 2235 ms budget, subset plans per prefix, the all-failure-points property (every forward failure unwinds `Clean`, gate DENY iff latch taken, zero stale vblank), every undo-step failure disposition (`Held` freeze vs `LeakedSafe` leak), unconfirmed-PUT and unverified-retirement holds, budget-expiry skipping with local steps still sealing, journal write-ahead bisect/encoding/ring-wrap/immutability, lifecycle interplay rows, and determinism. The seeded sweep (4000 cases) re-asserts the invariants through the public API. **[V]**

## UNVERIFIED Items

- Real RPC/MMIO/AUX step timings on hardware are UNVERIFIED; per-step budgets are model bounds, not measurements. **[A]**
- The quiesce proof (notifier poll semantics for this exact route) stays with `evo_bringup`; this model consumes its verdict. **[A]**
- The BasicDisplay runbook uses public `pnputil` behaviour only; guest replay is UNVERIFIED until a VM run executes it. **[A]**
- Journal durability across a guest bugcheck mid-step (dump-file completeness) is UNVERIFIED; the in-memory ring design assumes collection via the dump flush or KDNET. **[A]**
- No kernel wiring exists yet (see proposed changes); all execution evidence is offline (`[V]`), never `[VM]`/`[H]`. **[A]**
