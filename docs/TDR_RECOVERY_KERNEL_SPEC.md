# TDR recovery kernel spec (WDDM timeout detection and recovery)

**[A]** Static analysis and clean-room specification only. No VM execution
(`[VM]`), no hardware execution (`[H]`). Sources are public Microsoft Learn
pages, the open-source `NVIDIA/open-gpu-kernel-modules` tree, and in-repo
open-header-derived models — no proprietary NVIDIA code or binaries were
read. Repository state audited: `main` at `53cb4966`. Line numbers below
are on that tree unless stated otherwise. **[A]**

Scope: the seven timeout-related DDIs — `DxgkDdiQueryDependentEngineGroup`,
`DxgkDdiQueryEngineStatus`, `DxgkDdiResetEngine`,
`DxgkDdiResetFromTimeout`, `DxgkDdiRestartFromTimeout`,
`DxgkDdiCollectDbgInfo`, `DxgkDdiPreemptCommand` — plus the adjacent
`DxgkDdiResetHwEngine` seat,
the pure-model decisions behind them, the exact drain order a correct
wiring must follow, the GSP/FLR exclusion, post-mortem logging, and ranked
smallest honest wiring commits. **[A]**

## 1. The Microsoft contract [D]

All statements in this section are from public Microsoft Learn pages
(cited by URL at the end); none is measured stock-driver behavior. **[D]**

### 1.1 Detection and levels

- The *dxgkrnl* GPU scheduler detects a task that exceeds its permitted
  time, tries to preempt it, and applies a *preempt wait* timeout. The
  default is **2 seconds** (`TdrDelay`); if the GPU cannot complete or
  preempt within it, the OS diagnoses a frozen GPU. Vendor guidance is
  that DMA-buffer completion take no more than ~2 s in end-user scenarios.
- `TdrLevel` selects the level: `0`=Off (detection disabled),
  `1`=Bugcheck (no recovery), `2`=RecoverVGA (not implemented),
  `3`=Recover (default).
- Repeated hangs escalate: by default the OS bugchecks on the sixth (or
  more) GPU hang when five or more hangs+recoveries occur within one
  minute (`TdrLimitCount`=5, `TdrLimitTime`=60 s). Engine timeouts
  (live dump `0x141`) do not count toward the GPU-hang count, but the OS
  may *promote* an engine timeout to a GPU hang if engine reset fails;
  the engine-reset path blocks the offending process and logs `0x142`.
- `TdrDdiDelay` (default **5 s**) bounds how long threads may remain
  inside the driver once recovery starts; expiry is `0x116`.
- `TdrDebugMode`: 0=break to debugger before recovery, 1=ignore timeout,
  2=recover no prompt (default), 3=recover unconditional.
- KMDOD-only companions: `TdrDodPresentDelay` (default 2 s) and
  `TdrDodVSyncDelay` (default 2 s) bound display-only present/vsync
  progress reporting before a forced TDR. **[D]**

### 1.2 Adapter-wide reset: ResetFromTimeout → RestartFromTimeout

- `DxgkDdiResetFromTimeout`: PASSIVE_LEVEL, should be pageable. Called
  by the GPU scheduler on detected timeout (typically a delayed preempt
  response). **Contract: by the time it returns, the GPU is reset and is
  not reading or writing any memory.** Returning non-`STATUS_SUCCESS`
  makes the OS bugcheck and restart. **[D]**
- Synchronization guarantee: the call runs synchronously with every other
  KMD function except runtime-power functions; no other thread runs in
  the driver concurrently. **Interrupts and DPCs do continue** during the
  call; `KeSynchronizeExecution` is the sanctioned sync mechanism against
  the ISR. Applications cannot access the frame buffer during the call.
  **[D]**
- After it returns, OS cleanup calls (paging-buffer eviction notifies with
  zero-size transfers / aperture unmaps, `ReleaseSwizzlingRange`) must
  not touch the GPU unless absolutely necessary. **[D]**
- `DxgkDdiRestartFromTimeout`: PASSIVE_LEVEL, pageable; called after OS
  cleanup completes. The driver may access the GPU again and release
  driver-managed resources. **It must be implemented; returning
  immediately with `STATUS_SUCCESS` is explicitly sufficient.** Non-
  success bugchecks. **[D]**
- Desktop recovery side effects are OS-owned: VidMm purges VRAM
  allocations, the KMD resets hardware state, user sees a flicker and
  the "display driver stopped responding and has recovered" message;
  legacy apps may need restart (Device Remove handling). **[D]**

### 1.3 Per-engine reset (Windows 8 / WDDM 1.2+)

- Opt-in: setting `DXGK_DRIVERCAPS.SupportPerEngineTDR` requires
  implementing **all three** of `DxgkDdiQueryDependentEngineGroup`,
  `DxgkDdiQueryEngineStatus`, `DxgkDdiResetEngine`, plus level-zero
  synchronization support in `DxgkDdiCollectDbgInfo`
  (see §1.5). Node count is reported via
  `GpuEngineTopology.NbAsymetricProcessingNodes`. **[D]**
- `DxgkDdiQueryEngineStatus`: PASSIVE_LEVEL, pageable, level-1 sync
  guaranteed by the OS; "**should always succeed**". Purpose: report the
  progress/responsiveness of a node on a physical adapter (engine).
  **[D]**
- `DxgkDdiResetEngine`: PASSIVE_LEVEL, pageable, level-1 sync. Return
  only when: reset complete, nothing remains in the hardware queue, and
  the node accepts new packets. **[D]**
- Scheduler's successful engine-reset sequence: (1) preempt attempt,
  (2) timeout detected, (3) scheduler snapshots last submitted/completed
  fences and ignores timed-out-engine interrupts as one atomic
  device-interrupt-level operation, (4) exits if the queue drained,
  (5) flushes queued DPCs, (6) prepare, (7) call `DxgkDdiResetEngine`,
  (8) validate `LastAbortedFenceId` ∈ [last completed, last submitted] —
  out of range is **bugcheck 0x119 parameter-1 = 0xA**, (9) on success,
  recovery proceeds; if a *paging* packet was affected, an adapter-wide
  reset follows. **[D]**
- Fence-advance rules: last-completed advances on packet completion, on
  successful engine reset (to the returned `LastAbortedFenceId`), and —
  **for adapter-wide reset, on all nodes to the last submitted fence at
  reset time**. **[D]**
- Failure handling: a driver that cannot reset (invalid state /
  incapable hardware) returns failure and the OS performs the pre-Windows-8
  adapter-wide reset. Promotion is observable in WinDbg as
  `TdrReason = TdrEngineTimeoutPromotedToAdapterReset (9)`. Even
  per-engine drivers must still implement Reset/RestartFromTimeout with
  unchanged semantics. **[D]**
- Resubmission rules after engine reset: paging packets keep original
  fence IDs and order and go first; render packets get new fence IDs.
  **[D]**

### 1.4 PreemptCommand

- `DxgkDdiPreemptCommand`: **DISPATCH_LEVEL, nonpageable**. Success is
  mandatory: any error return bugchecks as **0x119 with parameter 1 =
  0x2** (parameter 2 = the NTSTATUS, parameter 3 = the arg block).
- If the hardware already finished everything and completions were
  already reported, the driver should raise to interrupt level (e.g. via
  `DxgkCbSynchronizeExecution`), report the preemption information
  (`DXGKARGCB_NOTIFY_INTERRUPT_DATA` DMA-preempted payload, including
  `LastCompletedFenceId`), and not submit a preempt fence. **[D]**

### 1.5 CollectDbgInfo

- Called by *dxgkrnl* whenever a driver debug report is generated —
  immediately before TDR work **or immediately before a bugcheck**.
  `Reason` carries the bugcheck-style code; copy up to `BufferSize` bytes
  into `pBuffer`; return `STATUS_SUCCESS`/`STATUS_NO_MEMORY`/
  `STATUS_UNSUCCESSFUL`; no system-defined maximum time, but return
  quickly. **[D]**
- IRQL is undefined generally, **except** for reasons
  `VIDEO_TDR_TIMEOUT_DETECTED (0x117)` (adapter-wide) and
  `VIDEO_ENGINE_TIMEOUT_DETECTED (0x141)` (node reset), where the driver
  must be pageable at PASSIVE_LEVEL with **synchronization level zero**.
  **[D]**
- Newer WDDM 3.2 (Windows 11 24H2+) adds `DxgkDdiCollectDbgInfo2` with
  `DXGK_TDR_TYPE` reasons: 0 Unknown (reserved — a `CollectDbgInfo2`
  implementation shouldn't receive it), 1 Forced, 2 PreemptTimeout, 3
  VsyncTimeout, 4 DodPresentForced, 5 DodPresentTimeout, 6 EngineTimeout,
  7 DodVsyncForced, 8 DodVsyncTimeout, **9 EngineTimeoutPromoted**, 10
  PageFault, 11 InvalidFence, 12 EnginePageFault, 13 DisplayEngineFault.
  **[D]**

### 1.6 Bugchecks in this family

| Code | Meaning [D] | Cause relevant to this KMD |
|---|---|---|
| `0x116` VIDEO_TDR_FAILURE | Reset/recovery attempt failed (real bugcheck) | Threads do not leave the driver within `TdrDdiDelay` (5 s default); or >5 TDRs in 60 s. Params: 1=TDR_RECOVERY_CONTEXT (if available), 2=driver-module/owner pointer, 3=last failed NTSTATUS (if available), 4=internal data (if available). |
| `0x117` VIDEO_TDR_TIMEOUT_DETECTED | Driver failed to respond in time (**live dump only, never a real bugcheck**) | Param 1=context (if available), 2=owner, 3=driver bucketing key, 4=internal data (if available). |
| `0x141` VIDEO_ENGINE_TIMEOUT_DETECTED | One engine failed to respond (live dump only) | Same shape as 0x117 (params 1/4 "if available"); secondary tag `{270A33FD-3DA6-460D-BA89-3C1BAE21E39B}` holds extra TDR data (`.enumtag`). |
| `0x119` VIDEO_SCHEDULER_INTERNAL_ERROR | Fatal scheduler-detected driver violation; param 1 identifies it | 0x1 invalid fence ID; **0x2 failed submit/preempt** (non-success from `DxgkDdiPreemptCommand`); 0x5 failed system/paging command; 0x9 failed cancel; **0xA invalid aborted fence** (ResetEngine range violation); 0x10 unexpected interrupt after engine reset before OS resumes engine; 0x11 incorrect suspend fence; 0x12/0x13 monitored/current fence update failures. 0x400/0x1000/0xA000/0x10000 are internal OS state errors (typically corruption/bad hardware); **0xE00 is separate** — the OS ran out of memory for pre-allocated packets handling passive flip requests. |

WinDbg entry points [D]: `!analyze -v`;
`dt dxgkrnl!_TDR_RECOVERY_CONTEXT <arg1>` exposes `TimeoutReason`
(`DXGK_TDR_TYPE`), `pAdapter`, `DbgOwnerTag`, `pDbgBuffer`,
`pDbgInfoExtension`; `lmvm <module>` for the faulting driver; the 0x116
stack runs `TdrBugcheckOnTimeout → ADAPTER_RENDER::Reset →
DXGADAPTER::Reset → TdrResetFromTimeout → VidSchiRecoverFromTDR`.

## 2. What this repo does today on `53cb4966` [A]

All seven DDIs are registered in the driver initialization table
(`kernel-wddm/src/dxgk.rs`): PreemptCommand `:1406`, ResetFromTimeout
`:1411`, RestartFromTimeout `:1412`, CollectDbgInfo `:1414`,
QueryDependentEngineGroup `:1437-1438`, QueryEngineStatus `:1439`,
ResetEngine `:1440`. Slot offsets are
compile-time asserted for PreemptCommand (`+0x0d8`, `:1218`),
Reset/RestartFromTimeout (`+0x100`/`+0x108`, `:1223`/`:1224`),
CollectDbgInfo (`+0x118`, `:1226`), and the adjacent ResetHwEngine
(`+0x3a0`, `:1319`) — but **QueryEngineStatus/ResetEngine (`+0x248`/
`+0x250`, fields `:1043-1047`) have no `offset_of!` asserts**. **[A]**

### 2.1 Caps: per-engine TDR is not advertised

`fill_driver_caps_baseline` (`src/nvidia/src/rmapi/mod.rs:1862-1909`)
zero-fills `DXGK_DRIVERCAPS`, writes
`GpuEngineTopology.NbAsymetricProcessingNodes = 6` (`:1890-1891`) and
`WDDMVersion = 0x2600` (`:1892-1893`), and never writes
`SupportPerEngineTDR` (no occurrence of that name anywhere in
`kernel-wddm/src`). **[A]** The fetched Learn pages state the converse
direction only — bit set ⇒ the three engine DDIs must be implemented
(§1.3); they do **not** state bit-clear ⇒ never called. The working
inference "bit clear ⇒ OS takes the adapter-wide path and the registered
engine handlers are unreachable" is therefore **OPEN O1/O2** (§8), to be
settled by VM probe (the `DdiQEng`/`ResetEng` klog tags below make any
engine-DDI call observable). Do not set the bit by guessing an offset —
but the offset is narrowable from in-repo anchors (O1).

Node-count inconsistency to resolve before any advertizing: caps say 6
nodes; `AMPERE_WDDM_NODES` has 8 entries
(`src/nvidia/src/gpu/submit_model.rs:1662`) and `fill_node_metadata`
defaults ordinals ≥6 to Compute (`rmapi/mod.rs:1836-1844`). **[A]**

### 2.1b QueryDependentEngineGroup (`dxgk.rs:3719-3746`) [A]

The third per-engine handler required by §1.3 **is** implemented and
registered (`:1437-1438`). PASSIVE_LEVEL documented (`:3719`); contract
noted in-tree as "must return STATUS_SUCCESS; mask is a ULONGLONG
including the reset node itself" (`:3720-3724`). It writes the full u64
verdict of `submit_model::dependent_node_mask(node)` at mask offset +8
(`:3739-3742`, klog `DdiQDEG` `:3743`) and returns SUCCESS including on
null args. The mask is honestly **self-bit only** (`1u64 << node` for
node < 64, else 0; rationale comment `submit_model.rs:1740-1743`, fn
`:1744-1750`) — i.e. it asserts no cross-node reset dependencies exist.
That is a claim R7 must re-examine before advertizing (a dependent
paging/display engine reset propagating only to self would be wrong);
for today, with the caps bit clear, the handler is dormant like its two
siblings. Slot offset has no `offset_of!` assert (same gap as §2.2/§2.3;
field docs at `dxgk.rs:1040-1042`). **[A]**

### 2.2 QueryEngineStatus (`dxgk.rs:3749-3793`) [A]

- PASSIVE_LEVEL documented (`:3747-3748`). Always returns
  `STATUS_SUCCESS`, including on null args — matches "should always
  succeed" (§1.3). Counted via `ddi_count(9)` (`:3753`).
- Responsive bit = `lookup_ampere_node(node_ordinal).is_some()`
  (`:3768-3774`, table lookup `submit_model.rs:1752-1756`): a **static
  existence check, not progress**. `engine_ordinal` is read only for the
  klog (`:3782-3788`), and a genuinely hung node still reports
  Responsive=1. Layout is pinned (`wddm_args.rs:385-394`, 12 B,
  `ENGINESTATUS_RESPONSIVE=1<<0`). Gap: responsiveness must eventually
  reflect observed progress (model `check_hang`, §3), not table
  membership — ranked commit R3 is the smallest honest step.

### 2.3 ResetEngine (`dxgk.rs:3794-3848`) [A]

- Reads NodeOrdinal/EngineOrdinal/LastAbortedFenceId as raw dwords
  (`:3798-3805`; no pinned ABI struct — `DXGKARG_RESETENGINE` has no
  mirror in `wddm_args.rs`). For each in-use channel on the node it
  writes the submitted fence into the channel semaphore VA, raises
  `notified_fence`, then folds in `ctx.fences.last_submitted(node)` and
  `raise_notified` (`:3812-3834`), and returns the maximum as
  `LastAbortedFenceId` (`:3838`). Always `STATUS_SUCCESS`.
- Gaps: **no `state_lock` is taken** (races the poller thread and DPC);
  no IRQL doc — it is a `missing_irql_doc` entry in
  `tools/irql_baseline.json:282`; if `hw_exec` is null or no channel
  matches, it returns `LastAbortedFenceId = 0`, which is < last-completed
  whenever any fence ever completed ⇒ **0x119/0xA per §1.3 step 8 if
  ever called**; and it "completes" work by semaphore write without any
  doorbell/channel quiesce (§4 step 5 is entirely absent). The returned
  max-submitted value is in-range *iff* the bookkeeping above it is
  consistent — nothing clamps or checks it. Ranked commit R4.

### 2.4 PreemptCommand (`dxgk.rs:6592-6637`) [A]

- Null-context/args ⇒ `INVALID_PARAMETER` (`:6596-6598`); otherwise logs
  `Preempt` (fence, node, engine, flags, `:6606-6612`) plus changed-only
  `KdPreemD` (`:6613-6627`), captures `last_notified(node)` (`:6628`),
  calls `wddm_state.preempt_command` under `state_lock` (`:6629-6633`),
  then emits the DMA-preempted notify via `DxgkCbSynchronizeExecution`
  after unlocking (`:6635`, helper `:6555-6591`).
- The core step (`src/nvidia/src/wddm_state.rs:436-440`) only increments
  a counter and sets `last_completed_fence = preemption_fence_id`. On the
  non-null path it always returns `NvStatus::OK`, so the handler returns
  SUCCESS and the mandatory-success contract (§1.4) holds today; the
  0x119/0x2 path is unreachable **except** via the null check above:
  null ctx/args returns `INVALID_PARAMETER` (`:6596-6598`) — precisely
  the error-return shape that triggers 0x119 p1=0x2 (§1.4). Unreachable
  if *dxgkrnl* honours its side, but "always SUCCESS" would be wrong as
  written. No hardware preempt is submitted — the
  notify is synthesized from bookkeeping. That is the documented
  "already finished" shortcut shape (§1.4), but it is taken
  unconditionally, including when work is genuinely still queued; on the
  current bookkeeping-only submit path there is no queued hardware work
  to distinguish. **[A]**
- No IRQL doc (`irql_baseline.json:216` `missing_irql_doc`); MS requires
  DISPATCH_LEVEL nonpageable (§1.4) — the handler's lock acquisition
  (`lock_raise_to_dpc`) is consistent with DISPATCH, but the contract is
  unstated in-tree.

### 2.5 ResetFromTimeout (`dxgk.rs:7177-7234`) — today's exact order [A]

1. `TdrRst` klog with **all-zero fields** (`:7185`) — no counters.
2. Under one `state_lock` hold: unconditional CRTC_VSYNC EN clear via
   `control_vblank(..., false, true)` — the K3 de-init rule, never
   permit-gated (`:7190-7199`) — then `vblank_chain::tdr_reset`
   (`:7200`): flip-chain drain as `DrainReason::TdrReset`, remember the
   armed head in `tdr_head`, disarm, clear readiness + unbind notifier,
   discard handoff (`vblank_chain.rs:1796-1809`, `clear_readiness`
   `:1488-1495`).
3. **Unlocked** channel loop over `hw_exec.channels`: for every channel
   with submitted > notified, write submitted fence to the semaphore VA,
   store notified, and emit DMA_COMPLETED via
   `notify_dma_completed_sync` (`:7202-7220`, helper `:5185-5231`).
4. `present_gate.note_tdr(true)` under a *fresh* lock hold (`:7225-7229`)
   → `TdrPlan` klog `(to_state, plan_len, 0, 0)` (`:7230`). This is the
   log-only model step (§3.1): permits are cleared and the lifecycle
   advances **after** the fence fixup in step 3.
5. `wddm_state.reset_from_timeout()` under another fresh lock hold
   (`:7231-7233`): clears pending fence interrupts and
   `watchdog.begin_tdr_reset()` (`wddm_state.rs:739-745`,
   `src/nvidia/src/gpu/rc_watchdog.rs:86-90`).

Returns the mapped `wddm_state` status (always OK today on the non-null
path; null context returns `INVALID_PARAMETER`, `:7180-7182`). Gaps vs
§1.2/§1.3:
no CollectDbgInfo is consumed (OS-side, fine); step 3 synthesizes
completion for **all** channels/nodes without doorbell disable, channel
halt, preempt, or engine reset — for the adapter-wide path the
advance-to-submitted semantics actually match MS's documented rule
(§1.3), but nothing quiesces the channels first, and the driver-owned
completion poller thread (`hw_completion_poller`, `:5237`) is not a DDI
and is **not paused**, so it can race step 3 (MS's "no other thread in
the driver" guarantee does not cover our own thread). Drain counts are
discarded: `tdr_reset` returns `()`, `control_vblank`'s result is
`let _ =` (`:7193`). No IRQL doc (`irql_baseline.json:288`).

### 2.6 RestartFromTimeout (`dxgk.rs:7236-7264`) [A]

Under one lock hold: `present_gate.note_tdr(false)` (`:7249`), then
`vblank_chain::restart_after_tdr` with its return **discarded**
(`let _ =`, `:7257`); `TdrPlan` logs `(to_state, plan_len, 1, 0)`
(`:7260`) — the restart code (0 ok / 1 no chain / 2 wrong state / 3 no
head armed) is **neither propagated nor logged**. Then
`wddm_state.restart_from_timeout()` (`:7261-7263`) clears the watchdog
flag. Per §1.2 the DDI must return SUCCESS — on the non-null path it does
(mapped `wddm_state` status, always OK today, `:7263`); null context
returns `INVALID_PARAMETER` (`:7239-7241`). Discarding the
`restart_after_tdr` code is therefore contract-safe on the non-null
path — but a refused re-arm (e.g. code 3: TDR
before any head was armed, or code 2) then leaves a silently stopped
chain, which is the DWM-hang shape, not a bugcheck. `restart_after_tdr`
itself re-arms proof chain first, flip chain second, clearing readiness
at entry so nothing is proven early (`vblank_chain.rs:1817-1852`).
Ranked commit R1 logs the code. No IRQL doc
(`irql_baseline.json:300`).

### 2.7 CollectDbgInfo (`dxgk.rs:7452-7497`) [A]

Null args return `INVALID_PARAMETER` (`:7453-7455`) — **not** among
Learn's three documented returns (`STATUS_SUCCESS`/`STATUS_NO_MEMORY`/
`STATUS_UNSUCCESSFUL`, §1.5); unreachable if *dxgkrnl* honours its side,
but a real deviation to fold into R5. Otherwise lock-free, bounded 32 B
write into the OS buffer: magic
`0x4E56_4442_4731_3031`, `Reason`, zero, `BufferSize`, and a monotonic
call counter (`:7461-7484`); `pExtension` left untouched; changed-only
`KdDbgInf` klog (reason, buffer_size, written, call_no, `:7485-7495`).
IRQL PASSIVE documented for the 0x117/0x141 reasons (`:7447-7451`),
matching §1.5; because it takes no locks it trivially satisfies
level-zero sync. Post-mortem value today is near zero: no node/channel,
no fence triple, no GPGET/GPPUT, no watchdog counters (ranked commit
R5). ABI mirror pinned at `wddm_args.rs:372-378` (32 B,
`buffer_size`@16, `extension`@24), tests `:620-624`.

### 2.8 Adjacent seat: ResetHwEngine (`dxgk.rs:7922-7935`) [A]

Registered at slot 116 (`+0x3a0`, `:1138-1139`, assert `:1319`). The
handler reads `node_ordinal`, then calls the *adapter-wide* model reset
(`wddm_state.reset_from_timeout()`, result discarded) and logs
`RstHwEng` — i.e. a hardware-engine reset request flips the whole
adapter watchdog into TDR state with no engine-scoped work. Its
caller/IRQL contract is not in-tree (`irql_baseline.json:294`
`missing_irql_doc`); whether *dxgkrnl* reaches it via the
QueryDependentEngineGroup family or a distinct path is **OPEN O3**.

## 3. What the pure models decide [A] ([V] where a test is cited; decide ≠ execute)

Nothing in this section has executed on hardware; offline tests are cited
per-subsection where they exist (`[V]`), everything else here is an `[A]`
code read. The recurring pattern: **models decide and the KMD logs; only
the seats named in §2 execute.** **[A]**

### 3.1 Lifecycle: `present_gate::note_tdr` + `power_lifecycle_model`

`note_tdr(reset)` (`kernel-wddm/src/dxgk/kmdod/present_gate.rs:339-353`)
clears gate-6 permits and advances the permit epoch
(`clear_gate6_permits`, `:132-136`) on *both* reset and restart, then
transitions the lifecycle: `RunningD0 --TdrReset--> TdrResetting`
(`power_lifecycle_model.rs:311-314`) and `TdrResetting --TdrRestart-->
RunningD0` with `UnblankHeads`+`ResumeSubmissions` (`:315-319`).
Submissions are allowed **only** in `RunningD0` (`:260-262`) — but be
precise about what the permits/epoch clear does **today**: it does
**not** close the kick/present paths, because no live DDI path consumes
the lifecycle decision. `consult_kick` is a log-only consult invoked
*after* the flip already executed (its own doc: "Never kicks on its
own; the KMD must still gate the real write", `present_gate.rs:106-108`;
seats log the decision only on change, `dxgk.rs:2952-2955` and
`:3115-3118`, the latter after `flip_primary` at `:3103-3109`), and
`note_present` — the only `submissions_allowed(lifecycle)` consumer in
`present_gate` — is explicitly "NOT YET CALLED" (`present_gate.rs:161-165`).
The seats that *do* enforce a decision (`consult_gate6` callers) deny by
default independent of `note_tdr` (`opt_in_present: false`,
`present_gate.rs:144-154`). So `note_tdr` today advances lifecycle/epoch
state and logs a plan; actually gating flips on it is future wiring
(§4 step 1, R2 as restated). The reset plan itself is
`ForcePreempt, AbandonFences, ResetGspRm, ReinitializeChannels,
RestoreHeadState` (`plan_tdr_reset`, `:249-256`) — **log-only in the KMD**
(`TdrPlan` carries only `to_state`/`plan_len`). A bad transition yields
`(0xFFFF, 0)`, which the KMD logs but does not act on. State codes:
`TdrResetting = 9` (`present_gate.rs:382`). **[A]** (no test pin for
`note_tdr` semantics is cited in-tree; the transition table itself is
exercised via `power_lifecycle_model` tests.)

### 3.2 Watchdog + `wddm_state`

`RcWatchdog::poll_channel` (`rc_watchdog.rs:51-84`) reports
`TriggerXid8Rc{chid, stalled_ms}` when a channel's completed sequence
stalls past `timeout_ms` (default 8000 ms, `:40`) — a *model* policy
threshold, **not** the OS 2 s `TdrDelay`; `WarnStall` at half. On TDR,
`begin_tdr_reset`/`complete_tdr_restart` (`:86-94`) only flip
`tdr_in_progress` and count resets. `wddm_state.reset_from_timeout`
additionally clears `pending_fences` (`wddm_state.rs:739-745`); a unit
test pins the flag round-trip (`:955-960`). The watchdog is never fed
live channel progress from the KMD polling paths today. **[V]**

### 3.3 Scheduler / HW-queue hang + plan models (not instantiated in KMD)

- `submit_model::SchedulerModel::check_hang` (`:1415-1454`): work pending
  (`gp_get != gp_put` or submitted > completed) with neither GPGET nor
  completed-fence advancing for `timeout_ticks` ⇒ `HangVerdict::Hung`.
  `[V]` unit tests: `submit_model/tests.rs:269-287`.
- `plan_tdr_reset` (`:1457-1506`) emits the model order (`[V]` unit tests
  `submit_model/tests.rs:305-317`):
  `DisableRunlistDoorbell → StopChannel → PreemptRunlist → ResetEngine
  → FailFence* → SynthesizeCompletion → ReinitChannelRing →
  MarkRestartReady` (steps enum `:1174-1202`); restart just clears
  `tdr_in_progress` (`:1508-1514`).
- `hw_queue_model::HwTdrPlan` (`:970-1055`) is the priority-band variant
  (Realtime→Low suspend order, doorbell off, fail+fence-synthesize per
  queue, reinit, ready), frozen until `restart_from_timeout` (`:1059`);
  `export_tdr_into_submit` maps it onto `submit_model` steps (`:1101`).
- **Neither model is instantiated anywhere in `kernel-wddm`** (no
  `SchedulerModel`/`plan_tdr_reset`/`check_hang` references there): the
  KMD uses only `lookup_ampere_node` + the static node table (§2.2) and
  DMA-preempt/completion bookkeeping. The SimGPU oracle applies
  `TdrResetPlan` steps offline (`sim_gpu_model.rs:1473-1507`). **[A]**

### 3.4 Flip chain drain [V]

`docs/FLIP_CHAIN_MODEL.md:70-83`: TDR/stop `drain(ts_ns)` retires every
staged token exactly once — caller-cancelled `Cancelled`, superseded
`Superseded`, still-queued `FailedHonest` (never `Flipped`) — and TDR
drain (unlike terminal stop drain) permits `restart_after_tdr` with
monotonically continuing token ids. Kernel seat:
`vblank_chain::tdr_reset` (§2.5 step 2); readiness/notifier invalidity
is structural (`clear_readiness` zeroes notifier PA/VA,
`vblank_chain.rs:1488-1495`), so no stale proof survives a reset. **[V]**

## 4. Exact drain order: required vs today [A]

Normative order for any wiring commit. "Today" cites §2; deltas are the
ranked commits in §7. Source class per row: **[D]** = Microsoft contract
step; **[A]** = repo design synthesis (the MS 9-step engine sequence in
§1.3 contains no permit-gate step and does not number `CollectDbgInfo`
among its steps — that call is debug-report-triggered, §1.5). **[A]**

| # | Step | Required semantics | Today |
|---|---|---|---|
| 0 | OS pre-stage **[D]** | Fence snapshot, timed-out-engine interrupts ignored, DPCs flushed (§1.3 steps 3–5). `CollectDbgInfo` may precede TDR work as a debug-report call (§1.5) but is not one of the numbered engine-reset steps | OS-owned; KMD records only reason/call# |
| 1 | **Lifecycle flip first** **[A]** | `note_tdr(true)`: permits cleared, epoch advanced, lifecycle→`TdrResetting` — model intent is "new submits/kicks rejected", but today no DDI path consumes that decision (§3.1 correction), so this step's value is state coherence + single-lock discipline, not gate closure | **Late**: after fence fixup (`dxgk.rs:7225`) — R2 |
| 2 | EN clear **[A]** | CRTC_VSYNC EN cleared unconditionally (de-init/K3 repo rule; never on surprise) | Correct, `:7193-7199` |
| 3 | Flip drain **[A]** | `drain(TdrReset)` exactly-once, before DMA fence fixup while buffers still owned | Correct order, `:7200`; count unlogged — R1 |
| 4 | Notifier unbind **[A]** | Binding epoch invalidated, readiness cleared, snapshot PA/VA zeroed | Inside `tdr_reset` via `clear_readiness(...,true)` |
| 5 | Channel/engine quiesce **[A]** | Model order (§3.3): doorbell off → stop channel → preempt runlist → reset engine (node scope) | **Absent** — semaphore writes only |
| 6 | Fence disposition **[D]** | Adapter: advance last-completed to last-submitted on all nodes (§1.3). Engine: `LastAbortedFenceId` clamped to [last-completed, last-submitted]. Pending fences failed distinctly where the OS distinguishes them | Adapter semantics approximated (`:7202-7220`); engine path unclamped (§2.3) — R4 |
| 7 | Core state flip **[A]** | `wddm_state.reset_from_timeout` (watchdog begin + clear pending interrupts) | Same result, but a *separate later* lock hold (`:7232`) — fold into step-1 hold (R2) |
| 8 | Rebuild **[A]** | Reinit channel rings, restore head state, `MarkRestartReady` (model plan, §3.1) | Rings/heads not rebuilt; `restart_after_tdr` re-arms proof+flip chains only |

Restart order (required = today except logging): `note_tdr(false)` →
`restart_after_tdr` (proof chain re-armed first, flip chain reopened
second, readiness cleared at entry) → `wddm_state.restart_from_timeout`;
return `STATUS_SUCCESS` on the non-null path (§1.2; null context returns
`INVALID_PARAMETER` today, §2.6), but **log the `restart_after_tdr`
code** (R1).

Concurrency discipline during reset [D][A]: interrupts/DPCs continue
during `ResetFromTimeout` (§1.2). The DPC takes `state_lock`
(`lock_at_dpc`, `dxgk.rs:7155`; `sync.rs:55`) so it is serialized against
steps 1–4/7 **iff** those run under one hold; the ISR is lock-free by
design (`isr_claim_and_notify`, `:7139-7143`, with the 0x119 warning at
`:7132-7138`) and may run throughout — completions must funnel through
`notify_dma_completed_sync`'s DIRQL sync-exec bracket
(`note_dma_pending`, `:5219-5230`) so DMA notifies stay ordered ahead of
CRTC notifies. The driver-owned poller thread is the one unguaranteed
actor: spec requires a transient TDR pause gate checked by the poller
before step 6 (R6; **OPEN O4**). Honest limit (F1 correction): the
`kick` seats (`consult_kick`, `:2952`/`:3115`) are **log-only consults
after the flip**, not permit-gated enforcement (§3.1) — step 1 does not
close them, and no new wiring is avoided: actually gating a kick
requires moving the consult (or a lifecycle check) *before* the flip
write and honouring a Deny. That is a separate, larger commit than R2's
reordering and is not claimed by it.

## 5. GSP / FLR: allowed paths and the hard exclusion [A]

- FLR exists in exactly one place: `try_function_level_reset`
  (`kernel-wddm/src/pci.rs`), called only from `StartDevice`'s GSP boot
  block, only when `live_gsp_boot_supported()` — **Blackwell2 only**
  (`src/nvidia/src/gpu/chip_arch.rs:123-125`) — gate at
  `dxgk.rs:1981` (GA104 comment `:1979-1980`: "stay passive after the
  identity probe: no reset"). Variant selection picks FLR bits 5/0 only;
  secondary-bus reset is deliberately excluded (D18, `pci.rs:307-323`).
  **GA104 is therefore statically unreachable to FLR today.** **[A]**
- **TDR must never reach FLR.** FLR is a PnP device reset (Stop/Remove/
  Start semantics via `pci.sys`), not a DDI-level engine/adapter reset:
  it cannot satisfy §1.2's return-contract, it would bounce the adapter
  under a live OS cleanup, and on a host GPU it is a wedging hazard
  (standing machine-safety rules). No TDR handler may call
  `try_function_level_reset`. **[A]**
- The lifecycle model's `ResetGspRm` TDR step (`power_lifecycle_model.rs:252`)
  has **no GA104 executor**: `requires_gsp()` is Hopper-and-later only
  (`chip_arch.rs:110-115`), and `live_gsp_boot_supported()` is false for
  Ampere. Wiring rule: on GA104 the step is log-only/no-op; on future
  GSP architectures the executor is the open GSP-RM channel/engine reset
  RPC sequence (§5.1), gated by the same VM-stage approvals as any live
  boot path — never FLR. **[A]**

### 5.1 GA10x engine-vs-adapter reset from open sources [A]

Linux open driver (`NVIDIA/open-gpu-kernel-modules`, `main`):
`krcRcAndNotifyAllChannels_IMPL` in `kernel/gpu/rc/kernel_rc.c` does
robust-channel (RC) recovery in two passes — pass 1 halts all channels
(`kfifoStartChannelHalt`), pass 2 waits bounded by the default GPU
timeout (`kfifoCompleteChannelHalt`) and then sets RC notifiers so
clients fail deterministically; Xid reporting attributes pid/name/channel
(`krcReportXid_IMPL`), and the NvLog dump list includes Xid 13 (GR
exception), 31/32 (MMU/PBDMA), 43, 62, **79 (fallen off bus), 119 (GSP
RPC timeout), 120 (GSP error)**. The RC watchdog declares "GPU is
probably locked" with a 7-second notify timeout and emits **Xid 8**
(channel stall) — public issue reports show the exact banner
(`krcWatchdog_IMPL: RC watchdog: GPU is probably locked! Notify Timeout
Seconds: 7` + `Xid …: 8`). GPFIFO caveat from `nvidia-push.c`: unlike
non-GPFIFO channels, RC recovery cannot reset GET to 0 for GPFIFO
channels. URLs in §9. **[A]**

Windows mapping [A]: per-engine TDR ≈ RC channel/engine halt+notify
(stop channel, preempt runlist, reset engine, fail/synthesize fences —
the `submit_model` order §3.3); adapter reset ≈ RC-all-channels
(`krcRcAndNotifyAllChannels` with kernel channels included, the
fallen-off-bus shape). GSP-RM on GA10x runs FIFO/engine control via RPC;
a wedged GSP surfaces as RPC timeout (Xid 119-class) — but on GA104 this
KMD has no live GSP boot (§5), so handler-level engine reset must be
built from open GA10x FIFO registers via the existing channel state
(`HwChannel`, `hw_exec.rs:203-247`: `gp_put`, `submitted/notified_fence`,
`sem_cpu_va`, stall/hung fields), **OPEN O7** for the exact
halt/reset register sequence.

## 6. Post-mortem logging

### 6.1 Klog records that exist today [A]

| Tag | Site | Fields (a,b,c,d) |
|---|---|---|
| `DdiQEng` | `dxgk.rs:3782` | node, engine, responsive, 0 |
| `ResetEng` | `dxgk.rs:3839` | node, engine, last_fence, 0 |
| `Preempt` / `KdPreemD` | `dxgk.rs:6606` / `:6618` | fence,node,eng,flags / key=node\|eng<<16\|valid<<40, node, eng, valid, flags |
| `TdrRst` | `dxgk.rs:7185` | 0,0,0,0 (empty) |
| `TdrPlan` | `dxgk.rs:7230`, `:7260` | lifecycle to_state, plan_len, is_restart, 0 |
| `KdDbgInf` | `dxgk.rs:7487` | reason, buffer_size, written, call_no |
| `RstHwEng` | `dxgk.rs:7933` | node, 0,0,0 |
| `HwTout` | `hw_exec.rs:1999` | gp_get, gp_put_rd, pb_get, node (+ `CePb` pushbuffer dump, `:2025`) |
| `FlrBus`/`FlrDone`/`FlrTrig`/`FlrPend`/`FlrPost`/`GspFlr` | `pci.rs:299`, `:364` and `:412` (second `FlrDone` site, legacy reset-iface path); `dxgk.rs:2021/2029/2052/2095` | FLR selection/result bookkeeping (boot path only) |

`HwTout` is the one existing hang snapshot (USERD GP_GET/GPPUT + PB_GET
read at `hw_exec.rs:1989-1996`); `HwChannel` has no `gp_get` field —
GPGET is read volatile from USERD on demand. **[A]**

### 6.2 Records the spec requires adding (no code in this commit) [A]

1. `TdrRst`: last `CollectDbgInfo` reason, reset sequence number (new
   atomic, same pattern as `DBGINFO_CALLS` `dxgk.rs:7461`), flip-retired
   delta from the drain, watchdog `tdr_reset_count` before/after.
2. Per-node fence triple at reset (submitted / notified / last-completed
   from `ctx.fences`), one record per touched node; per-channel snapshot
   (chid, node, `gp_put`, submitted, notified, `hung_logged`) in the
   `HwTout` shape.
3. `TdrPlan.d` = `restart_after_tdr` return code on restart (R1);
   `ResetEng` additionally logs the pre-clamp last-completed/last-
   submitted window so a would-be 0x119/0xA is visible before it happens
   (R4).
4. CollectDbgInfo payload (R5): keep 32 B bound; fill with reason +
   lock-free atomic mirrors (reset count, rc triggers, node-0 fence
   triple). State in `wddm_state` is behind `state_lock`, so the payload
   must be fed by atomics written at the DDI seats — reading the lock
   inside a level-zero callback is not acceptable (§1.5).

### 6.3 WinDbg side [D]

`!analyze -v`; `dt dxgkrnl!_TDR_RECOVERY_CONTEXT` (TimeoutReason =
`DXGK_TDR_TYPE`, `pDbgBuffer` = our 32 B, `pDbgInfoExtension` = extension
we leave untouched today); for 0x141, `.enumtag` on secondary tag
`{270A33FD-3DA6-460D-BA89-3C1BAE21E39B}`; `lmvm` for the faulting
module; stacks per §1.6. Klog ring is flushed to file at StopDevice
(`dxgk.rs:2367-2368`); whether the TDR path may flush is **OPEN O8** —
records must at minimum be ring-resident until Restart flushes or the
next Stop. **[A]**

## 7. Ranked smallest honest wiring commits [A]

Each is independently landable, behavior-preserving unless stated, with
an offline proof. None touches hardware, FLR, or caps advertizing.

- **R1 — log what restart/drain already decided.** Capture
  `restart_after_tdr`'s code into `TdrPlan.d`; put drain-retired count
  into `TdrRst.b` (requires `tdr_reset` to return the count it already
  computes, `vblank_chain.rs:1798-1799`). Proof: kernel host type-check
  (`docs/KERNEL_WDDM_HOST_CHECK.md` gate) + a `gate5_review`-style
  source pin asserting the assignment exists. Effort: trivial.
- **R2 — lifecycle flip first, one lock hold (ordering hygiene, NOT gate
  closure).** Move `note_tdr(true)` to the top of `ResetFromTimeout`,
  merging steps 1–4+7 (§4) into the existing first `state_lock` hold;
  keep EN-clear→flip-drain order inside it. Honest benefit, restated
  after F1: lifecycle/epoch state advances before any completion is
  synthesized and the DPC is serialized against the whole drain under
  one hold. It does **not** close kick/present paths — `consult_kick`
  is log-only post-flip and `note_present` is not called (§3.1), so an
  order pin alone would pin a near-no-op ordering if claimed as gate
  closure. Real closure (consult/check *before* the flip write, honour
  Deny) is a separate larger commit, deliberately not folded into R2.
  Proof: host check + existing flip/vblank test suites green + source-
  order pin (note_tdr precedes the `hw_exec` loop) — pinning ordering
  only. Effort: small; behavior change is ordering-only.
- **R3 — honest engine responsiveness.** `QueryEngineStatus`: report
  not-responsive when `present_gate` lifecycle is `TdrResetting` (state
  already in ctx), keeping the static-table rule otherwise; also log
  `engine_ordinal`-validity. Proof: host check + pin. (Full progress-
  based reporting needs a live `SchedulerModel` — larger, later.)
- **R4 — ResetEngine fence safety.** Take `state_lock`; clamp the
  returned `LastAbortedFenceId` into [last_notified, last_submitted]
  (fall back to last-notified when no channel matched — never 0 when
  completions exist); log the window. Add the missing slot `offset_of!`
  asserts (slots 73/74) and an IRQL doc line (shrinks
  `irql_baseline.json`). Proof: host check + baseline-shrinks audit +
  pin. Still unreachable-by-caps until R7/O1 — this is defense, not
  advertizing.
- **R5 — CollectDbgInfo payload.** Add lock-free atomic mirrors written
  at Reset/Restart/Preempt seats; encode reason+counters+fence triple
  into the existing 32 B. Put the encoder in pure core with unit tests
  (`[V]`), kernel seat stays a bounded copy. Also fix the null-args
  return (§2.7) to a Learn-documented code. Proof: core unit tests +
  `wddm_args` layout tests stay green.
- **R6 — poller pause during reset.** Add a `tdr_active` atomic on the
  adapter ctx; poller skips notify while set; `ResetFromTimeout` sets it
  before step 6 and `RestartFromTimeout` (and Stop) clear it. Proof:
  host check + source pin (poller cannot be unit-tested offline —
  stated limit).
- **R7 — decide advertizing, last.** Only after O1 (caps offset) and O2
  (VM-observed call pattern) are resolved and R3/R4 have landed: either
  set `SupportPerEngineTDR` (+ node-count reconciliation) as its own
  reviewed commit, or remove the engine-slot registrations. Prerequisites
  include evaluating **all three** required handlers (§1.3): QDEG's
  self-bit-only mask (§2.1b) must be re-examined for cross-node
  dependencies, QES responsiveness (R3) and ResetEngine clamping (R4)
  must land first. Never set the bit silently. Proof: caps unit tests in
  `rmapi` + VM probe stage.
- **Non-goals:** no doorbell/channel-halt MMIO wiring, no GSP-RM reset
  RPCs, no FLR from any TDR path (§5) — each needs its own open-source
  REA spec + VM stage approval.

## 8. OPEN questions [A]

- **O1** `DXGK_DRIVERCAPS.SupportPerEngineTDR` offset — narrowable, not
  wholly open: repo pins `SupportNonVGA` at `+0x218`
  (`rmapi/mod.rs:1901-1902`, under the header-verified comment `:1861`),
  and Learn's `DXGK_DRIVERCAPS` order after `PreemptionCaps` is
  `SupportNonVGA, SupportSmoothRotation, SupportPerEngineTDR` consecutive
  BOOLEANs — candidate `+0x21A`, pending a header confirm (count from
  the anchor; do not write the bit on the candidate alone). Also
  reconcile nodes=6 (caps) vs 8-entry table (§2.1).
- **O2** Does *dxgkrnl* call Query/ResetEngine with the caps bit clear?
  Decidable in one VM probe from `DdiQEng`/`ResetEng` counts
  (`ddi_count(9)`, `dxgk.rs:3753`).
- **O3** `DxgkDdiResetHwEngine` (slot 116): caller, IRQL, and expected
  scope — WDK contract not in-tree; current seat conflates it with
  adapter reset (§2.8).
- **O4** Poller pause mechanism naming/shape (R6) — `poller_stop` exists
  for Stop only (`dxgk.rs:5245`); transient gate design is KMD-lead work.
- **O5** GPGET snapshot at reset time: USERD VA per channel exists
  (`userd_dma`, `hw_exec.rs:241`; read pattern `:1989-1994`) but a
  reset-time read under the §4 lock order is unverified.
- **O6** `CollectDbgInfo2`/`DXGK_TDR_TYPE` (WDDM 3.2) adoption vs the
  classic `Reason` codes this handler echoes (§2.7); repo comment cites
  0x117/0x141 (`dxgk.rs:7448`), matching MS [D].
- **O7** Exact open-header GA10x channel halt / runlist preempt / engine
  reset register sequence (§5.1) — required before step 5 of §4 can be
  more than log-only.
- **O8** Klog flush points on the TDR path (§6.3) and the §4 lock-hold
  duration vs the 5 s `TdrDdiDelay` budget (§1.1) with maximal channel
  counts.
- **O9** `restart_after_tdr` code 3 (no head armed before reset):
  benign-when-TDR-precedes-modeset, or a lost-arm defect? Needs the R1
  counter in the field before it can be classified.

## 9. Sources

Microsoft Learn [D] (accessed for this spec):

- TDR overview: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/timeout-detection-and-recovery
- TDR in Windows 8 and later (per-engine): https://learn.microsoft.com/en-us/windows-hardware/drivers/display/tdr-changes-in-windows-8
- Thread synchronization and TDR: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/thread-synchronization-and-tdr
- Registry keys/testing: https://learn.microsoft.com/en-us/windows-hardware/drivers/display/tdr-registry-keys
- `DxgkDdiResetFromTimeout`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_resetfromtimeout
- `DxgkDdiRestartFromTimeout`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_restartfromtimeout
- `DxgkDdiQueryEngineStatus`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_queryenginestatus
- `DxgkDdiResetEngine`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_resetengine
- `DxgkDdiPreemptCommand`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_preemptcommand
- `DxgkDdiCollectDbgInfo`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_collectdbginfo
- `DXGK_TDR_TYPE`: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-dxgk_tdr_type
- `DXGK_DRIVERCAPS` (field order for O1): https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps
- BugCheck 0x116: https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/bug-check-0x116---video-tdr-failure
- BugCheck 0x117: https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/bug-check-0x117---video-tdr-timeout-detected
- BugCheck 0x119: https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/bug-check-0x119---video-scheduler-internal-error
- BugCheck 0x141: https://learn.microsoft.com/en-us/windows-hardware/drivers/debugger/bug-check-0x141---video-engine-timeout-detected

Open-source NVIDIA [A]:

- RC recovery (halt passes, Xid report/dump): https://raw.githubusercontent.com/NVIDIA/open-gpu-kernel-modules/main/src/nvidia/src/kernel/gpu/rc/kernel_rc.c
- GPFIFO GET-reset caveat: https://github.com/NVIDIA/open-gpu-kernel-modules/blob/main/src/common/unix/nvidia-push/src/nvidia-push.c
- RC watchdog banner + Xid 8 (public issue report): https://github.com/NVIDIA/open-gpu-kernel-modules/issues/1159

In-repo [A]/[V]: §2–§4 citations; `docs/FLIP_CHAIN_MODEL.md`,
`docs/POWER_LIFECYCLE_MODEL.md`, `docs/SUBMIT_MODEL.md`,
`docs/HW_QUEUE_MODEL.md`, `docs/KERNEL_WDDM_HOST_CHECK.md`.
