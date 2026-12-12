# Gate-5 Rollback Safety Net

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`gate5_rollback_model.rs`](../src/nvidia/src/gpu/display/gate5_rollback_model.rs) (unit tests in [`gate5_rollback_model/tests.rs`](../src/nvidia/src/gpu/display/gate5_rollback_model/tests.rs), seeded property sweep in [`fuzz_gate5_rollback.rs`](../src/nvidia/tests/fuzz_gate5_rollback.rs)) and the extracted journal ring [`gate5_journal.rs`](../src/nvidia/src/gpu/display/gate5_journal.rs) (tests in [`gate5_journal/tests.rs`](../src/nvidia/src/gpu/display/gate5_journal/tests.rs) and [`fuzz_gate5_journal.rs`](../src/nvidia/tests/fuzz_gate5_journal.rs)): the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of what happens when the first real-panel modeset (gate 5, displayId `0x800`, 1920x1080@60 DP) fails or hangs partway. The guarantee: every gate-5 mutation unwinds in exact order, `hw_gate` returns to DENY, the hardware-vblank chain is disarmed before anything it could notify about is torn down, the result is either clean, OS-reclaimable, or explicitly held for a confirmed reset — and a write-ahead journal survives in the klog ring's shadow so the failing step can be bisected from logs alone. **[A]**

## Forward Mutations Being Undone (`[A]`)

**[A]** The forward sequence is RM-only and G5-3-aligned (`gate5_rm_sequence_model` order plus `evo_bringup` allocation/publish/arm): the `hw_gate` decision comes **first**, RM root objects exist before link training, and the link steps are RM controls — `DP_CTRL` writes the sink link config itself, so there are no raw host AUX/DPCD writes to undo behind RM's back (journal step-id space **v2**; the 16-byte entry layout and undo ids 16..30 are unchanged, ids 13 and 31 are new — older dumps decode structurally but forward-step meanings differ, and dumps are per-attempt ephemeral evidence). Legacy names `AuxPowerD0`/`WriteLinkConfig`/`TrainLink` remain resolvable as associated-constant aliases (`SinkPowerD0`/`AssignSor`/`DpCtrlTrain`) so concurrent callers keep compiling. Each step acquires named holdings (`Resource` bits); rollback clears exactly the holdings the completed prefix took. **[A]**

| # | Forward step | Holdings acquired |
|---|---|---|
| 0 | `HwGateAllow` | `hw_gate` in-progress latch |
| 1 | `AllocRootCaps` | RM common + root caps objects |
| 2 | `AssignSor` | RM SOR assignment / link config |
| 3 | `SinkPowerD0` | RM sink power (DP_CTRL sequencing) |
| 4 | `DpCtrlTrain` | Trained link state |
| 5 | `ConfigStream` | `DP_CONFIG_STREAM` (0x731362) stream params |
| 6 | `RegisterPushBuffers` | Registered Core/Window pushbuffer DMA |
| 7 | `AllocChannels` | Core + Window EVO channels |
| 8 | `AllocIsoResources` | ISO ctxdma, notifier DMA, pinned scanout surface |
| 9 | `ArmNotifiers` | Armed channel notifiers |
| 10 | `PublishCore` | Core UPDATE published (PUT attempted) |
| 11 | `PublishWindow` | Window UPDATE published |
| 12 | `ArmHead` | Head armed in vblank chain, VSYNC IRQ on, flip queued |
| 13 | `SetVisible` | Source visible |

## Exact Undo Order (`[A]`)

**[A]** `plan_undo(completed)` emits the conditional prefix, then release tiers, then the gate/journal tail. The full-prefix plan is 16 steps; its per-step budgets sum to 2285 ms inside the shared 5000 ms `StopBudget`. **[A]**

| Order | Undo step | Budget | Class | Releases |
|---|---|---|---|---|
| 1 | `DisarmVblankChain` (iff step 12 ran) | 0 ms | local | head armed |
| 2 | `MaskInterrupts` (iff step 9+ ran) | 10 ms | local | — |
| 3 | `BlankHead` (iff step 10 ran) | 25 ms | bounded | visible |
| 4 | `ProveQuiesce` (iff step 10 ran) | 250 ms | quiesce gate | — |
| 5 | `TeardownEvoChannels` | 750 ms | bounded | channels, notifiers armed, both published bits |
| 6 | `ReleasePushBuffers` (id 21; no RM control is sent — X9) | 400 ms | bounded | pushbuffers |
| 7 | `FreeSurfacePin` | 100 ms | bounded | surface pin |
| 8 | `FreeNotifierDma` | 100 ms | bounded | notifier DMA |
| 9 | `FreeIsoCtxdma` | 100 ms | bounded | ISO ctxdma |
| 10 | `FreeRootCaps` | 300 ms | bounded | root caps |
| 11 | `SorDpPowerDown` | 100 ms | bounded | trained link |
| 12 | `ClearDpConfigStream` (id 31) | 50 ms | bounded | stream config |
| 13 | `ClearLinkConfig` | 50 ms | bounded | link config |
| 14 | `AuxPowerD3` | 50 ms | bounded | AUX power |
| 15 | `ReturnGateDeny` (iff step 0 ran) | 0 ms | local | gate latch |
| 16 | `SealJournal` | 0 ms | local | — (seals `Terminal`) |

**[A]** Ordering rationale, each link load-bearing: disarm before mask before blank, so once rollback starts no hardware vblank can emit a notify or complete a flip (the composed `VblankNotifyChain` fails `hardware_vblank` closed while disarmed, and software ticks never advance it). Blank + quiesce before channel teardown, because a PUT was attempted and `evo_bringup::teardown` refuses teardown without scanout quiescence. Channel teardown before the ISO frees — the one deviation from strict reverse-forward order: a live channel may still reference its ctxdma, notifier DMA, and pinned surface, so those frees wait for teardown, exactly as pushbuffer DMA waits in `evo_bringup::unwind` (channels, then DMA, then root/common). The link tail (SOR/DP power-down, config clear, AUX D3) runs last among GPU steps: cutting the link under a possibly-scanning head is never the first move. One further tier deviation, pinned by cross-model test X9 (`gate5_cross_model.rs`): G5-3's strict-reverse rollback (`gate5_rm_sequence_model::rollback_plan`) runs the main-link power-down (undo of `MainLinkPowerUp`, which follows `DpConfigStream` in the happy order) *before* `RbDpConfigStreamDisable`, and the stream disable before `RbDpCtrlDisableLinkConfig`. G5-6 bundles the power-down and DP_CTRL-disable halves into the single `SorDpPowerDown` step placed at the power-up-undo slot, so its DP_CTRL-disable half moves earlier than strict reverse (before the stream clear). Both models agree the stream config is cleared after main-link power-down. REA over both open clients (G5-6f) found no teardown ordering to copy: nouveau's GSP-RM client issues `DP_CONFIG_STREAM` only in its `dp_sst`/`dp_vcpi` enable paths (`r535/disp.c` dp_sst/dp_vcpi; r570 likewise) and `DP_CTRL` only in `r535_dp_train_target`; nvkms DPLib's `EvoMainLink::configureSingleStream`/`configureMultiStream` (`dp_evoadapter.cpp`) likewise only ever set `bEnableOverride=NV_TRUE`. Neither tree ever issues a stream-disable, and `DP_CMD_DISABLE_LINK_CONFIG` exists only as a bit definition (nouveau `disp.h:550`), never set by any open client. Per `ctrl0073dp.h:1439-1441`, with `bEnableOverride=0` "none of the remaining settings have any effect", so the modelled stream-clear encoding is inert as a disable either way (the header's `NV_ERR_GENERIC` "when this command has already been called" note further suggests a second `DP_CONFIG_STREAM` may simply error). Splitting `SorDpPowerDown` would therefore invent an ordering no open source makes: the bundling is kept, and the hardware behaviour stays UNVERIFIED. **[A]** `ReturnGateDeny` and `SealJournal` are local CPU steps and run even after budget expiry or a held failure, so `hw_gate` is deny-by-default again and the journal always seals. **[A]**

**[A]** The persisted `hw_gate` kick counter is monotonic and is never rewound by rollback; returning to DENY means clearing the in-progress latch so the next request re-evaluates the gate from scratch. **[A]**

## Behaviour at Every Failure Point (`[A]`/`[V]`)

**[A]** Three fault shapes, one deterministic answer each: **[A]**

- **Forward failure at step k** (`FailedAt`): step k never applied; rollback unwinds the completed prefix only. With no injected rollback fault this always ends `Clean` — resources fully unwound, gate (if taken) back to DENY. This is proven for all 14 prefix lengths (0..13 plus the completed run) in the property test. **[V]**
- **Unconfirmed PUT** (`PutUnconfirmed` at step 10): the plan gains `BlankHead` + `ProveQuiesce` before teardown. If quiescence never proves, the terminal is `Held`: channels, pushbuffers, surface, notifier, ctxdma, and root stay pinned (nothing a live engine may touch is freed), the gate still returns to DENY, and release happens only via `release_after_confirmed_reset` after the platform proves engine/firmware reset destroyed the objects — the same contract as `evo_bringup`'s Held state. **[A]**
- **Rollback-step failure**: `BlankHead` / `ProveQuiesce` / `TeardownEvoChannels` / `ReleasePushBuffers` failures (including unverified pushbuffer retirement, the `ResetRequired` case) freeze every remaining holding as `Held`. Failures in the free/link tail leak only their own resource (`LeakedSafe`): the OS reclaims it at unload, and stop/remove + device-stack restart recovers the VM with no guest restart. Budget expiry behaves like the `StopBudget` phases it reuses: bounded steps skip (`SkippedBudget`, first skip recorded), local steps always run. **[A]**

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

**[A]** The D3/hibernate prefix retains EVO channels and the SOR/link configuration for resume. TDR/stop keep the trained SOR link powered until `ProveQuiesce` succeeds; only then does the bounded link tail run. The rollback model has no SOR-unassign operation, so `SorDpPowerDown`/`ClearLinkConfig` do not claim that RM SOR ownership was released. **[A]**

**[V]** `gate5_rollback_lifecycle_contract.rs` composes a DDI-accepted tracked flip, an address-proof shed, the TDR undo plan, `FlipCompletionModel::disarm` (`FailedHonest` / `AbandonedOnReset`), and proof-epoch reset on re-arm. It checks the TDR plan at every completed forward prefix and confirms SOR power-down follows scanout quiescence. This is lifecycle integration, not the C4 publisher acknowledgement seam: accepted here means accepted by the DDI model, and the G5-5 `submit_with_head` / CP-3 publisher outcome remains a later integration dependency. **[V] [A]**

## Watchdog Journal: Bisecting a Hang From the Ring Alone (`[A]`)

**[A]** The 16 KiB klog ring is overwritten in normal operation, so the gate-5 journal is structured state, not text: a 64-entry x 16-byte ring (1024 B) in nonpaged adapter context, implemented as the standalone pure ring in `gate5_journal` (the rollback model re-exports it). The discipline is write-ahead: an `Intent` entry is recorded **before** a step runs and its outcome (`Ok`/`Failed`/`SkippedBudget`/`SkippedDependency`/`Held`) after. A hang inside a step therefore leaves exactly one unclosed intent — `last_unclosed()` names the hung step, and everything before it is proven `Ok`. The final entry seals the attempt (`SealedClean`/`SealedLeaked`/`SealedHeld`) and makes the journal immutable (`record` refuses after sealing). Worst case per attempt is 61 entries (14 forward intent+outcome pairs, 16 undo pairs, seal); step-id space is v2 (forward 0..13, undo 16..31), inside the 64-entry cap; older attempts wrap out, which is fine because the in-flight attempt is always the newest. `seq` is the ring-wide append counter (starts at 0, saturating); `elapsed_ms` is the attempt tick at record time; `detail` carries the completed-mask (rollback) or step-local payload. **[A]**

### Exact byte layout (`[A]`)

**[A]** One entry is 16 bytes, little-endian, no padding ambiguity (`gate5_journal::encode_entry`/`decode_entry`, offsets exported as `OFF_*`): **[A]**

| Offset | Size | Field | Encoding |
|---|---|---|---|
| 0 | 4 | `seq` | u32 LE append counter |
| 4 | 2 | `step_id` | u16 LE; forward 0..=12, undo 16..=30 |
| 6 | 1 | `status` | u8 code: 0 Intent, 1 Ok, 2 Failed, 3 SkippedBudget, 4 SkippedDependency, 5 Held, 6 SealedClean, 7 SealedLeaked, 8 SealedHeld |
| 7 | 1 | reserved | must be 0 (decoder rejects nonzero) |
| 8 | 4 | `elapsed_ms` | u32 LE attempt tick |
| 12 | 4 | `detail` | u32 LE (completed_mask for rollback) |

**[A]** Golden vector: entry `{seq 0x01020304, step 20, Ok, elapsed 1250, detail 0x1fff}` encodes to `04 03 02 01 14 00 01 00 e2 04 00 00 ff 1f 00 00`. The dump format (`encode_journal`) is retained entries in chronological order (oldest first), entry-granular truncation only. **[A]**

**[A]** Decoder contract (`decode_journal` -> `JournalDecode`): each 16-byte chunk is validated (reserved zero, known status, step id in space); invalid chunks and any entry after a seal count as `malformed_entries` and are dropped, never panicked on. A trailing partial chunk counts once in `truncated_bytes`. Valid `seq` values must ascend by 1 (wrapping `u32`); discontinuities count in `seq_gaps` without dropping entries, so a torn dump still bisects. The result retains up to 64 valid entries in order and answers `hung_step_id()` (the unclosed intent's step), `last_entry()`, and `sealed`. **[A]**

### Text mirror + vm_evidence hook (`[A]`)

**[A]** Text klog stays change-only. Undo-step outcomes mirror as `G5Rb`, failures/holds as `G5Fail`, the seal as `G5Jnl`, and the four forward checkpoints (gate allow step 0, `PublishCore` 10, `ArmHead` 12, `SetVisible` 13) emit **both** an intent and an outcome `G5Jnl` record — intent-first in text too, so a hang bisects from the text ring alone when no binary dump exists. Fields pack as `a = step_id | status_code << 16`, `b = elapsed_ms`, `c = completed_mask`, `d = budget_remaining_ms` (`klog_fields`). Worst case is 24 records (15 undo outcomes + seal + 4x2 checkpoint records, ~1.25 KiB, ~8% of the ring) per attempt regardless of retries. `vm_evidence::decode` folds these into `g5_records`, `g5_failures`, `g5_last_step_id/status/elapsed_ms`, `g5_sealed_status`, and `g5_unclosed_step_id` (intent opens, matching outcome closes); `vm_evidence::decode_gate5_journal` decodes the binary dump. Nothing per-vblank, per-flip, or per-poll is ever recorded — quiesce polling records only its final outcome. **[A]**

### Host-side mirror (`tools/vmrun/g5_journal.py`) (`[A]`)

**[A]** The same decoder exists host-side in pure python (stdlib only, no Rust build needed on the evidence machine): [`g5_journal.py`](../tools/vmrun/g5_journal.py) mirrors the 16-byte layout/step-id space v2, `decode_journal` accounting, and the `update_gate5` text fold, and combines both inputs in `summarize()` (binary hung step wins; text unclosed checkpoint is the fallback). Standalone use: `python3 tools/vmrun/g5_journal.py --klog nvwin_klog.txt --journal nvwin_g5_journal.bin --json`. `tools/vmrun/gate_escalation.py` accepts the same dump via `--g5-journal`: the report gains a top-level `g5_journal` summary and, for steps 5/5a/5b, a `g5_journal_summary` inside `training_sub_evidence`; verdicts are unchanged (evidence only, never a hard stop). Golden-vector parity with the Rust decoder is pinned in [`test_vmrun_g5_journal.py`](../tests/parity/test_vmrun_g5_journal.py) (shared vectors with `gate5_journal/tests.rs` and the `vm_evidence` fold tests). **[A]** `tools/vmrun/collect_hang_evidence.py` also auto-collects the dump beside the klog (`C:\Windows\Temp\nvwin_g5_journal.bin`, base64 copy + hash, written host-side as `raw/guest_g5_journal_copy.bin`) and embeds the `summarize()` bisect (hung step + source + seal) under `guest.g5_journal` in the hang report — read-only, synthetic-fixture tested. **[A]** Rust↔Python differential parity over seeded random/structured journal dumps is pinned by generated vectors in [`g5_journal_diff_vectors.json`](../tests/parity/g5_journal_diff_vectors.json) (generated by `build_diff_vectors_json` in `src/nvidia/tests/fuzz_gate5_journal.rs`; regenerate with `G5_JOURNAL_DIFF_OUT=tests/parity/g5_journal_diff_vectors.json cargo test -p nv-win-core --test fuzz_gate5_journal write_diff_vectors_when_requested`, never hand-edit; a Rust drift test pins the file to the generator and `DiffVectorTests` pins the Python mirror to the Rust fields). **[A]**

### KMD wiring recipe (`[A]`)

**[A]** For the KMD lead. Two write classes: **J** = binary journal append (plain store into the nonpaged ring; no file IO, no flush call needed — the store IS the durability point for a later dump/KDNET read), **T** = text `klog::record`. Rule: the J-intent for a step must be stored **before** the step's first hardware-touching instruction (MMIO write, RM/AUX RPC, publish PUT, IRQ enable). There are no exceptions for "read-only" forward steps 0-2: they mutate sink state. File flush happens only at seal and on `StopDevice` (PASSIVE_LEVEL, existing dump mechanism) — never inside a step. **[A]**

**[A]** Forward sequence (step ids 0..13): for every step, J-intent(step) before, J-outcome(step, Ok/Failed) after. Additionally T-intent/T-outcome (`G5Jnl`, status Intent/Ok) around the four checkpoints only: step 0 `HwGateAllow` (intent before the gate latch is taken, outcome before any publish is planned), step 10 `PublishCore` (intent **before the PUT**, outcome after interlock readback), step 12 `ArmHead` (intent before enabling the VSYNC interrupt, outcome after the flip is queued), step 13 `SetVisible` (intent before visibility write, outcome after). On any forward failure: J-outcome(Failed) for the step, then enter rollback below. **[A]**

**[A]** Rollback sequence (undo ids 16..31): for every undo step in plan order, J-intent(id) before, J-outcome(id, Ok/Failed/Skipped*/Held) after, plus T-outcome (`G5Rb`, or `G5Fail` when Failed/Held) after each. Flush-before-mutating highlights: J-intent(30 `SealJournal`) is itself local; the load-bearing ones are J-intent(20 `TeardownEvoChannels`) before the first channel-free RPC, J-intent(21 `ReleasePushBuffers`) before the retirement proof + DMA release (no RM control is sent — X9), J-intent(26 `SorDpPowerDown`) before SOR power-down, J-intent(31 `ClearDpConfigStream`) before clearing the stream config. The disarm (16) and mask (17) intents must precede their MMIO writes so a hang there still bisects. Seal writes J(30, Sealed*) + T(`G5Jnl` seal) and then triggers the dump-file flush. **[A]**

**[A]** Bisect from a captured text ring alone: last `G5Jnl` seal present => attempt finished (status in `a`); absent + `g5_unclosed_step_id` set => hung at that checkpoint step; absent + no unclosed checkpoint => hung inside a non-checkpoint step or rollback leg — the highest `G5Rb`/checkpoint outcome bounds it above, and the binary dump (or KDNET read of the ring) names it exactly. **[A]**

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
2. Emit the change-only text records (`G5Rb`/`G5Jnl`/`G5Fail`) per the wiring recipe above via `klog_fields`: undo outcomes + seal always; forward checkpoints (steps 0/10/12/13) intent+outcome. Intents for non-checkpoint steps stay binary-only.
3. Order the existing teardown paths to the pinned plan: disarm chain + mask interrupts before blank/teardown/frees in `StopDevice`, TDR reset, and D3 entry; prove quiescence (bounded notifier poll) before channel teardown after any PUT.
4. Wire `plan_for_event` subsets into `DxgkDdiResetFromTimeout`/`RestartFromTimeout`, `StopDevice`/`RemoveDevice`, and `SetPowerState` D3/resume (resume with invalid saved head state = full rollback).
5. Source `verified_pushbuffer_retirement` from the existing PB-retirement proof before releasing pushbuffer DMA; otherwise take the Held path.
6. Flush the binary journal (existing dump-file mechanism, new `nvwin_g5_journal.bin`) on `StopDevice` and on seal, so a hang survives without KDNET.

## Verification (`[V]`)

**[V]** Unit tests pin the exact 16-step full plan and its 2285 ms budget, subset plans per prefix, the all-failure-points property (every forward failure unwinds `Clean`, gate DENY iff latch taken, zero stale vblank), every undo-step failure disposition (`Held` freeze vs `LeakedSafe` leak), unconfirmed-PUT and unverified-retirement holds, budget-expiry skipping with local steps still sealing, lifecycle interplay rows, and determinism. The seeded sweep (4000 cases) re-asserts the invariants through the public API. Journal tests pin the golden 16-byte vector, status/step validation, malformed/truncated/gap accounting, wrap retention, and hang bisection; the journal fuzz sweep (2000 random-byte + 500 round-trip cases) and the `vm_evidence` G5 text-fold tests cover the decoder hook both ways. **[V]**

## UNVERIFIED Items

- Real RPC/MMIO/AUX step timings on hardware are UNVERIFIED; per-step budgets are model bounds, not measurements. **[A]**
- The quiesce proof (notifier poll semantics for this exact route) stays with `evo_bringup`; this model consumes its verdict. **[A]**
- The BasicDisplay runbook uses public `pnputil` behaviour only; guest replay is UNVERIFIED until a VM run executes it. **[A]**
- Journal durability across a guest bugcheck mid-step (dump-file completeness) is UNVERIFIED; the in-memory ring design assumes collection via the dump flush or KDNET. **[A]**
- No kernel wiring exists yet (see proposed changes); all execution evidence is offline (`[V]`), never `[VM]`/`[H]`. **[A]**
