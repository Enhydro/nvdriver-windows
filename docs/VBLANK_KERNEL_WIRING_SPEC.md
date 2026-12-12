# Hardware-vblank kernel wiring spec (gate 5, G5-4 follow-up)

**[D]** Precise, implementable wiring from the G5-4 pure models
(`irq_demux_model` head-timing layer + `DisplayIrqRouter`,
`vblank_notify_model` notify chain) into `kernel-wddm`, with exact
register words, per-function IRQL/lock/stack contracts, the
head→source→target map, the timer-removal cutover, and the
synthetic-events-auditor compliance argument. This document
implements nothing: **no `kernel-wddm` file is modified**.
`[A]` = open-source / repo fact, `[D]` = deduction / prescribed
design, `[V]` = offline model proof. Open questions are explicit
and never guessed. **[D]**

Baseline: `main 86baf4a` (G5-4 merged). Companion:
[docs/VBLANK_HW_PATH.md](VBLANK_HW_PATH.md) (mechanism decision +
OQ-1..OQ-7, still authoritative for the hardware analysis).

## 0. Ownership decision (which path this spec wires)

**[A]** `DisplayIrqRouter::for_arch(Ampere) == HostDirectPdisp`:
nouveau proves GSP-RM leaves head-timing interrupts and their
enables to the host (`nvkm/engine/disp/tu102.c` comment,
`ga102.c:147-165` GSP binding covering GA102..GA107, GH100,
AD102..AD107, `gb202.c:173-190` for Blackwell), routed as a host
stall vector (`r535/disp.c` `nvkm_gsp_intr_stall`). Turing uses the
same binding (`tu102.c:307-322`); Maxwell..Volta predate GSP-RM.
Hopper/Rubin resolve to `Unknown` (no open ownership evidence
surveyed) and shed both sources. **[A]**

**[D]** This spec wires the host-direct path end to end (§1–§7) and
specifies the GSP-RM-event fallback as dormant-but-tested (§8):
`resolve_ownership` never selects `GspRmEvents` today, and the
router sheds RM events with sticky counters on GA104. Promoting
the fallback requires closing OQ-1 (GSP queue event delivery
format) with new open evidence. **[D]**

## 1. Register and notifier words (GA104 / DISP v04.01)

**[A]** All offsets pinned in `irq_demux_model` with `file:line`
provenance (see `docs/VBLANK_HW_PATH.md` §(b)). BAR0 is mapped
uncached at StartDevice (`MappedBar0::map`, `dxgk.rs:1825-1850`)
and reachable from ISR/DPC via `ctx.bar0_map.read32/write32`
(`MmioAccess` pattern in `gsp_session/ampere.rs:159-165`).

| Step | Word | Offset | Access | Value |
|---|---|---|---|---|
| Latch summary | `FE_RM_INTR_DISPATCH` | `0x611EC0` | R32 | bit `i` = head `i` timing pending |
| Latch per set head | `FE_RM_INTR_STAT_HEAD_TIMING(i)` | `0x611C00 + 4*i` | R32 | bit 1 `LAST_DATA` (vblank); bit 2 `VBLANK` iff panel replay |
| Ack per decoded head | `FE_EVT_STAT_HEAD_TIMING(i)` | `0x611800 + 4*i` | W32 | `0x2` (`LAST_DATA RESET`, W1C — plain overwrite, never RMW) |
| Enable (ControlInterrupt) | `FE_RM_INTR_EN_HEAD_TIMING(i)` | `0x611D80 + 4*i` | RMW32 | set/clear bit 1; write EVT `0x2` FIRST (RM + nouveau both do) |
| Running check | `FE_CORE_HEAD_STATE(i)` | `0x612078 + 2048*i` | R32 | bits `9:8 == 2` (`AWAKE`) = driving |
| MC top (claim path) | Fetched vector's leaf word | `0x1000 + 4*(v/32)` | R | bit `v%32`, where `v` = DISP `vectorStall` from `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE (0x20800a5c)` (OQ-2 closed G5-4c; `find_stall_vector` + `vector_to_leaf`) |

`i` ranges `0..8` (model rejects `>= 8` with `None`); only the
armed head (0..3, `MAX_VBLANK_HEADS`) can notify (§5). Panel
replay switches the predicate to STAT bit 2 (default false,
OQ-4). **[A]**

## 2. ISR: `dxgk_ddi_interrupt_routine` (DIRQL, no locks)

> **Superseded for CRTC_VSYNC placement (§10.1, rows C-1/C-2):** the
> notify is now issued from the ISR body and followed by QueueDpc. The
> DPC `SynchronizeExecution` notify below is used only for the deferred
> case (C-3, DMA pending). Other content in this section stands.

**[D]** Current state (`dxgk.rs:6433-6443`) returns 0
unconditionally. Prescribed replacement (full-WDDM adapter only;
display-only KMDOD keeps its timer, §7):

1. `ddi_count(6)` (keep).
2. If `ctx` null or BAR0 unmapped → return 0 (not ours).
3. `dispatch = bar0.read32(0x611EC0) & 0xFF`. If 0 → return 0.
   (OQ-2: if the MC/CPU-intr top word must be claimed first on
   GA104, latch-and-clear it here before the PDISP read; the
   return value stays "nonzero iff any PDISP head decoded".)
4. For each set bit `i` (ascending): `stat[i] =
   bar0.read32(0x611C00 + 4*i)`; build `HeadTimingSnapshot`.
   Skip STAT reads for clear bits (RM and nouveau both do).
5. `classify_head_timing(&snap, panel_replay)`:
   `NotOurs` → return 0 (spurious; no ack, no ring write).
6. For each decoded head: `bar0.write32(0x611800 + 4*i, 0x2)`
   (from `ack_head_timing`; descriptor `None` is impossible
   here since decode only yields `i < 8`, but check anyway).
7. `ring.enqueue_head_timing(&snap, panel_replay)` into the
   driver-owned `IrqRing` in `WddmAdapterContext`; log
   `dropped_now > 0` via the storm klog (throttled).
8. Latch `STATE = bar0.read32(0x612078 + 2048*i)` per decoded
   head and stash it with the ring item (or a per-head cache)
   so the DPC can call `set_head_running(i,
   head_state_is_awake(STATE))` without a second MMIO read.
9. `DxgkCbQueueDpc` (existing pattern) and return 1.

IRQL/lock/stack: DIRQL; NO `state_lock` (DISPATCH_LEVEL — the
existing comment at `dxgk.rs:6438-6442` forbids it); only the
lock-free ring push + BAR0 MMIO + `QueueDpc`. Stack: two `u32`
words + snapshot (36 B) + outcome — far under 1024 B. No
`DxgkCbNotifyInterrupt` at ISR time (notify happens at DIRQL
inside the DPC via `SynchronizeExecution`, §3 — the stock RM
Windows aggressive path notifies inline from the ISR, but our
auditor-compliant shape notifies from the DPC; both keep the
hardware latch as the source of truth). **[D]**

## 3. DPC: `dxgk_ddi_dpc_routine` (DISPATCH_LEVEL)

> **Superseded for CRTC_VSYNC placement (§10.1, rows C-1/C-2):** the
> notify is now issued from the ISR body and followed by QueueDpc. The
> DPC `SynchronizeExecution` notify below is used only for the deferred
> case (C-3, DMA pending). Other content in this section stands.

**[D]** Current state (`dxgk.rs:6445-6467`) drains the GSP message
queue and calls `dxgk_cb_notify_dpc`. Prescribed insertion AFTER
the GSP drain, under the existing `lock_at_dpc` guard:

```text
while let Some(event) = ring.dequeue_dpc() {
    let head = event.to_vblank_head() else continue; // legacy bit has no head: skip
    chain.set_head_running(head, awake_cache[head])?; // from ISR STATE latch (§2.8)
    let Some(source) = chain.head_to_vidpn_source(head) else continue; // unarmed head
    let Some(target) = target_for_source(source) else continue; // only source 0 -> 0x100
    // DIRQL notify with a FRESH latch (auditor MMIO, see §6):
    SynchronizeExecution(dirql_notify_hw_vblank, { head, target })
    // dirql_notify_hw_vblank (DIRQL, no locks):
    //   hw = latch_scanout_address(head)   // MMIO read  <- read32/read_volatile HERE
    //   plan = chain.hardware_vblank_latched(head, hw)?  // AddressMismatch sheds torn latches
    //   for NotifyInterrupt op: DxgkCbNotifyInterrupt{CRTC_VSYNC, target, hw}
    //   DxgkCbQueueDpc()
    // back at DISPATCH: pair CompleteFlip ops by address via take_completion; note_dpc_drained()
}
```

`latch_scanout_address` is OQ-3, CLOSED as a negative result
(G5-4c): no surface-address readback exists in surveyed open code
(see `docs/VBLANK_HW_PATH.md` OQ-3), and the RG semaphore payload
echoes the release VALUE, never an address. The DPC therefore
proves the latch with `hardware_vblank_proven(head, address,
class, notifier_words)`: the address is the software-tracked
program (same as nvkms/nouveau), proven applied by the EVO UPDATE
completion-notifier snapshot decoding `Finished` plus this
retrace's `LAST_DATA`. The DIRQL callback snapshots the armed
notifier slot's 16-byte record (a real MMIO/coherent-memory read
— the auditor's depth-0 evidence, §6) and passes the raw words;
decode happens inside the chain. Any other status, torn
snapshot, or mismatch sheds via `UpdateNotComplete` /
`AddressMismatch` before anything advances. **[D]**

## 4. `ControlInterrupt{,2,3}` (PASSIVE..DIRQL as called)

**[D]** Current state (`dxgk.rs:3128-3205,5951-5982`): records
`display.control_vsync` + `wddm_state.control_interrupt` +
`present_gate.note_control`; starts NO timer on the full-WDDM
path (already correct). Prescribed additions, inside the existing
locked regions:

- v1 (`type, enable`): source = 0.
- v2 (`type, state`): source = 0; `enable = state == 0` (kept).
- v3 (`type, state, vid_pn_source_id`): source = arg (must be 0;
  nonzero → record + success, program nothing — the single-path
  miniport has no head for it).
- For `interrupt_type == 3` (`INTERRUPT_CRTC_VSYNC`, new
  `const INTERRUPT_CRTC_VSYNC: u32 = 3` for auditor type
  resolution): `chain.control_interrupt(CrtcVsync, enable)` and
  program the EN word — enable: `write32(EVT, 0x2)` then set EN
  bit 1; disable: clear EN bit 1 (RMW32). Map
  `vid_pn_source_id -> head` via the armed head (§5); if no head
  is armed, record the enable and program nothing (enable
  without a source emits nothing — the honest stall from
  `docs/PRESENT_HANG_AUDIT.md` §"No-scanout obligations").
- Never `vsync::control` (timer) on this path — §7.

ControlInterrupt may run up to DIRQL; MMIO writes are DIRQL-safe;
the chain calls are pure. No sleeping, no allocation. **[D]**

## 5. Head → VidPnSourceId → VidPnTargetId map

**[A]** Single-path miniport, three independent repo facts that
agree: `dxgk_ddi_is_supported_vid_pn` supports only the `0 ->
0x100` path (`dxgk.rs:2690`); ChildRelations reports target
`0x100` (`kmdod/vsync.rs:22-23`, `KdEnum` dump); `target 0x100`
is `VIDPN_TARGET_ID_SOURCE0` in the chain. `dxgkrnl` addresses
sources (`vid_pn_source_id` in v3, flip/visibility DDIs) and the
notify carries the target. **[A]**

**[D]** Mapping (all fail-closed, all unit-tested):

```text
PDISP head i (0..8, ISR decode)
  -> armed? (chain.head_to_vidpn_source: armed head -> source 0; else None)
  -> source 0 -> target 0x100 (target_for_source; else None)
  -> CRTC_VSYNC notify { target 0x100, PhysicalAddress = DIRQL latch }
```

Heads 1..3 decode and ack normally but notify only if armed
(single-source miniport: exactly one armed head). Re-arming a
different head requires a VidPN re-commit (out of scope; the
chain's `arm_head` + running reset already models the state
transition). `GetScanLine` keeps reading the chain raster for
source 0; the `ScanDiv` tripwire still discriminates "no vblank
arrived" (frozen) from "vblank without notify" (raster moves,
`notified_vblank` frozen). **[D]**

## 6. Synthetic-events-auditor compliance (static proof)

**[A]** Auditor mechanics (`tools/audit_synthetic_events.py`):
a `dxgk_cb_notify_interrupt` site is `hardware_sourced` iff the
enclosing function or a name-referencer within depth 2 contains
`read_volatile|write_volatile|\bread32\s*\(|\bwrite32\s*\(`;
interrupt types resolve from `interrupt_type :=` or
`buf[0] = u64::from(CONST)` with module-level `const NAME: u32 =
N`; unresolved types are `unknown_type` violations; any resolved
type `!= 5` without MMIO is `synthetic_event`; the ONLY
allowlist is `kmdod/vsync.rs` + type 5. Precedent:
`sync_notify_dma_completed` (`dxgk.rs:4531`) is `hardware_sourced`
via a depth-2 MMIO referencer despite `timer_sourced=yes`
(MMIO wins over the name heuristic). **[A]**

**[D]** Compliance by construction for the new CRTC_VSYNC site:

1. New file `kernel-wddm/src/dxgk/kmdod/hw_vblank.rs` (NOT
   `vsync.rs` — the allowlist must keep covering exactly the
   display-only timer): `const INTERRUPT_CRTC_VSYNC: u32 = 3;`
   plus `dirql_notify_hw_vblank` built on the `vsync.rs`
   zeroed-`[u64; 32]` buffer pattern (`buf[0] =
   u64::from(INTERRUPT_CRTC_VSYNC)` so the type resolves to
   `{3}`, never `unknown_type`). CRTC arm byte layout
   (VidPnTargetId / PhysicalAddress offsets) is OQ-W1: the
   display-only arm has VidPnTargetId at `+0x08`; the CRTC arm
   MUST be pinned from `dispmprt.h`/WDK before wiring (see the
   `0x119` lesson in `vsync.rs:41-45` — a truncated buffer is a
   bugcheck).
2. The DIRQL callback snapshots the armed EVO completion-notifier
   slot's 16-byte record with `bar0.read32(..)` (or
   `core::ptr::read_volatile`) IN ITS OWN BODY before notifying —
   depth 0, so no referencer-chain reasoning is needed. (Depth
   counting matters: the ISR's MMIO does NOT count, because the
   DPC does not name-call the ISR; a DPC-body read would count at
   depth 1 via the `SynchronizeExecution` callback reference, but
   depth 0 in the callback is airtight and also the honest latch
   read per §3.)
3. No other notify site is touched: the existing three sites keep
   their classifications (`hardware_sourced` DMA, `dpc_trace`,
   `allowlisted_display_only`). After wiring, the KMD lead
   regenerates `docs/SYNTHETIC_EVENTS_AUDIT.md` with
   `python3 tools/audit_synthetic_events.py --markdown
   docs/SYNTHETIC_EVENTS_AUDIT.md` (generator only, never
   hand-edit): the new site must read `hardware_sourced` with
   types `[3]`. Any `synthetic_event` or `unknown_type` verdict
   is a stop-ship wiring bug, not a baseline entry.
4. Name the callback `dirql_notify_hw_vblank`, NOT `sync_notify*`:
   the auditor's timer heuristic matches `sync_notify`,
   `tick_vblank`, `vsync`, `timer_dpc` substrings, and while MMIO
   wins over the heuristic (per the `sync_notify_dma_completed`
   precedent), a clean `timer-sourced=no` row keeps the audit
   self-evidently honest. Likewise the new file must NOT be
   `kmdod/vsync.rs` (that path + type 5 is the only allowlist).

## 7. Timer cutover (full-WDDM replaces software vsync)

**[D]** Today the full-WDDM path starts no timer (already correct
per §4) and notifies nothing; the display-only KMDOD path runs the
60 Hz `vsync::control` timer. Cutover, in order:

1. Land ISR (§2) + DPC (§3) + EN programming (§4) with NO head
   armed: behavior is bit-identical to today (every decode sheds
   at `head_to_vidpn_source`), so this step is zero-risk and
   auditor-neutral (no new notify site until the callback file
   lands).
2. Land `hw_vblank.rs` + wire the DPC notify: still silent until
   a head arms AND runs (both gates fail closed).
3. Arm head 0 + observe `AWAKE` at the first gate-5 modeset:
   `CRTC_VSYNC` notifies begin; `present_gate.tick_vblank` moves
   off the timer onto the DPC item; `GetScanLine` and the
   `ScanDiv` tripwire keep working unchanged.
4. Rollback is `disarm()` (honest stall: enables recorded,
   nothing emitted) — never re-arming the software timer on the
   full-WDDM path.

The display-only path is untouched throughout:
`kmdod_control_interrupt` keeps serving type 5 via the timer,
`vsync::stop` still runs from `StopDevice`, and the timer's
`RUNNING`/`BLOCK`/`CTX` statics stay display-only (no shared
state with the HW path, no cross-talk to audit). **[D]**

## 8. GSP-RM-event fallback (dormant, tested)

**[D]** `resolve_ownership` never selects `GspRmEvents` for any
shipped chip (Hopper/Rubin stay `Unknown`), and
`DisplayIrqRouter` sheds RM events with sticky counters on GA104 —
so the fallback is model-proofed but unwirable today. Promotion
checklist (all required, in order): close OQ-1 with open evidence
of the GSP message-queue event format + doorbell vector;
implement the queue drain after the existing `msgq_used` DPC
call; register `NV0073`/`NVC370 EVENT_SET_NOTIFICATION` with
`ACTION_REPEAT` for `RG_SEM_NOTIFICATION` via GSP RM ctrl;
`classify_rm_vblank_event` each payload and route through the
same chain. Note the RM event replaces ONLY the retrace timing
source: the latch proof (`hardware_vblank_proven` notifier rule)
still applies unchanged, since firmware delivery says nothing
about which update latched. **[D]**

## 9. Gate-1 vector-table probe (G5-4d; learns the OQ-2 vector safely)

**[D]** Placement: `ampere_display_probe` (`gsp_session/ampere.rs`),
PASSIVE_LEVEL, immediately after the internal client/subdevice
handles exist (`ic, isub`), before any EN programming. It follows
the existing read-only call shape exactly:

```text
buf = POOL 2128 B, zero-filled directly  // request has no inputs (`encode_probe_request` models the wire bytes for tests); NEVER materialize a 2128 B array on the stack
status = ampere_rm_ctrl_r570(bar0, ic, isub, 0x2080_0a5c, buf)
outcome = intr_table_probe::resolve_probe(status, buf)
klog::record(b"KdIntTbl", status, table_len_or_0, 0, 0)
match outcome {
    Resolved { vector, leaf_reg, leaf_bit, .. } => {
        stash (vector, leaf_reg, leaf_bit) in ctx for §2/§4
        klog::record(b"KdIntVec", vector, leaf_reg, leaf_bit, 0)
    }
    Refused { status }        => klog::record(b"KdIntVec", status, u64::MAX, 0, 0) // clean, done
    NoDisplayGrant { .. }     => klog::record(b"KdIntVec", 0x1BAD, table_len, 0, 0) // clean, done
    UnexpectedStatus { .. }   => klog::record(b"KdIntVec", status, 0x1BAD, 0, 0)    // investigate, no retry
    BadReply                  => klog::record(b"KdIntVec", 0x2BAD, 0, 0, 0)         // investigate, no retry
}
```

Rules: (1) The 2128-byte buffer is pool-allocated (or a reused
probe buffer), never a stack array — one frame may not hold 2 KiB
under the 1024 B guidance. `resolve_probe` walks the reply bytes in
place (no `KernelTableParams` decode copy), so the pool buffer is
the only 2 KiB object. (2) Exactly one attempt per
StartDevice; refusals and unexpected statuses are terminal for
the boot (no retry loop — a refused INTERNAL control stays
refused, and hammering GSP-RM from gate 1 is indistinguishable
from a hang). (3) Every outcome leaves the driver fully working
without display interrupts (honest stall per §4/§5); `Resolved`
additionally arms §2's leaf-pending check and §4's EN path.
(4) Gate-1 audit: `0x20800a5c` is absent from
`MUTATING_IDS`, so `tools/audit_gate1_rm_controls.py` passes with
the probe placed as above; the control is recorded with its
READ-ONLY verdict + `ctrl2080internal.h:1480` citation in
`docs/GATE1_RM_CONTROL_AUDIT.md` (hand table, not generated). The
audit's instance-memory guard check recognizes both the literal
`gate >= 2` spelling and the current `action_for_gate` dispatch
(gates 2/3/4) plus mutation permit (G5-4d; the dispatch form
landed in `1c87420` without an audit update, so the audit was
red on main for that reason alone).
(5) The e2e rehearsal (`first_modeset_model`) now drives the
flip latch through `hardware_vblank_proven` with the window
notifier record (G5-7c Y4: the old `hardware_vblank_latched`
call echoed the programmed address as its own proof). **[D]**

## 10. G6-11 implementation and WDK contract rev (`kernel-wddm/src/vblank_chain.rs`)

**[D]** Implemented offline (host-compiled and host-tested only; no VM,
no hardware run). Pure decision logic lives in core:
`isr_handoff_model` (`isr_admit` verdict, `ProofSeqlock`, `HandoffRing`)
and `vblank_notify_model` (`ProofSnapshot`, `proof_snapshot()`,
`vsync_enabled()`, `expected_address()`). The kernel file only wires
MMIO, the WDK callbacks, klog, and the locks.

### 10.1 Contract resolution (glm T-g rows N1-N13, [D])

| Row | Requirement | This rev |
| --- | --- | --- |
| N1 / C-1 | CRTC_VSYNC notify from DIRQL (ISR) | Issued from the ISR body via `DxgkCbNotifyInterrupt` for admitted, VSYNC-on retraces. The DPC synchronize callback is used only for the deferred case (C-3), the DMA precedent. |
| N2 / C-2 | `DxgkCbQueueDpc` before the ISR returns TRUE | Always called before returning TRUE, once per claimed interrupt. |
| C-3 | DMA completions notified before CRTC_VSYNC in the same round | While `dma_pending > 0` (KMD seat `note_dma_pending`), the ISR does not notify; it queues the retrace as `DeferredNotify`, and the DPC emits it after the DMA notifies. |
| N4 / C-4 | PhysicalAddress non-NULL, even pre-first-flip | Admission refuses `expected_address == 0` (`AddressUnset`); nothing is ever notified with 0. The arm-time inherited scanout address is NOT implemented (no verified register offset): OQ-C4. |
| N6 | NotifyDpc after the DPC work | Unchanged: the KMD calls NotifyDpc after unlock. |
| N7 / C-5 | Dismiss before TRUE; FALSE when not ours | Every decoded head is dismissed (EVT write-1-to-clear) before any notify and before TRUE. Not-ours returns FALSE with no ack and no queue. |
| N11 | Fence publish after the notify | Unchanged: KMD publishes after NotifyDpc. |
| N13 | No reentrant notify across IRQLs | ISR-only producer; the DPC notify path is the only other site, and it runs at DISPATCH outside the lock. |

### 10.2 Lock-free proof (why the ISR may decide)

The full gate (`hardware_vblank_proven_ts`) mutates presenter state and
must run under `state_lock`, which the ISR may never take (0x119 race).
So:

1. The locked mutators (`arm_head`, `set_head_running`,
   `control_vblank`, `note_source_address`, `note_notifier_snapshot`,
   `drain_to_notify`, `stop_vblank`, `tdr_reset`) call `publish()`,
   which writes a `ProofSnapshot` through a seqlock (single writer under
   the lock).
2. The ISR reads it lock-free (bounded retries, then fail closed) and
   runs `isr_admit`, which mirrors the chain's gate in the same order:
   armed head, running head, notifier `Finished`, address (the
   snapshot's, see point 7), strictly increasing timestamp with ts 0
   invalid, storm (`pending >= STORM_LIMIT` with VSYNC on). The timestamp
   is ns from a fixed QPC base (`qpc_counts_to_ns`, pure core, total and
   saturating: a backwards or base-equal count is 0 and sheds), clamped by
   `HandoffRing::clamp_ts`.
7. **Address binding (single proof source, A2).** `isr_admit` takes no
   address argument. The address it admits is the snapshot's
   `expected_address`, which `publish()` sets from the flip-chain HEAD
   token while a flip is queued (`next_latch_address`), and from the latest
   tracked address only when nothing is queued. `publish()` and the
   per-entry refresh in `drain_one` both install that same value as the
   owned chain's gate (`set_head_latch_address`). A stale or other-token
   address therefore cannot be proven: the DPC replay refuses it with
   `AddressMismatch` and counts it as divergence. Test:
   `head_latch_override_is_the_single_proof_address` ([V]).
3. Admission is NOT completion. An admitted entry goes into the SPSC
   ring; the DPC replays every entry through the owned chain (sole
   authority, M1/M2) under the lock, and only an accepted replay feeds
   the flip chain (the single `HardwareVblank` construction).
4. Equivalence is fuzzed: 400 random histories of the live chain check,
   on every retrace, that admit <=> accepted, the notify flag <=> the
   VSYNC gate, storm <=> empty Ok plan, and every other shed <=> error
   (`src/nvidia/tests/fuzz_isr_handoff.rs`, [V]; moved out of the module
   test file so the coverage matrix sees a `fuzz_*` suite).
5. The storm guard's count is the ring's `pending` (OS notifies not
   yet drained by the DPC). The DPC resets the chain's own per-drain
   counter before each replay, so the chain never storm-sheds an entry
   the ISR admitted.
6. A replay rejection of an entry that was already notified or deferred
   is a DIVERGENCE: counted (`DpcRuns` klog, 4th field), the flip
   retirement is withheld (fail closed), and no second notify is sent.

### 10.3 Hook table (`dxgk.rs` seats, re-grep on main before adoption)

| Seat | Call (one line) | IRQL | Lock rule |
| --- | --- | --- | --- |
| AddDevice field init (~1755) | `c.vblank_chain = crate::vblank_chain::VblankChainState::new(0, 4, timing);` | PASSIVE | construction (queries QPC frequency) |
| 4. ISR `dxgk_ddi_interrupt_routine` (~6708) | `return crate::vblank_chain::isr_claim_and_notify(&ctx.vblank_chain, &mut ctx.bar0_map, &ctx.dxgk_interface);` | DIRQL | LOCK-FREE: atomics and MMIO only; NEVER `state_lock`. Issues the notify and QueueDpc itself; TRUE only after the dismiss. |
| 5a. DPC `dxgk_ddi_dpc_routine` (~6722), inside `lock_at_dpc` | `let drain = crate::vblank_chain::drain_to_notify(&mut ctx.vblank_chain);` | DISPATCH | caller holds `state_lock` |
| 5-pre. DMA notify path (`notify_dma_completed*`, ~4762 / ~5018) | `crate::vblank_chain::note_dma_pending(&ctx.vblank_chain, n);` set before its notifies, `note_dma_pending(&ctx.vblank_chain, 0);` after | any | atomic store |
| 5b. DPC after unlock, AFTER the DMA notifies | `crate::vblank_chain::emit_drain_notifies(ctx, &ctx.vblank_chain, &drain);` then existing `NotifyDpc` and fence publish | DISPATCH | NOT holding `state_lock` |
| 3. `control_interrupt2` (~3213) / `control_interrupt3` (~3250) | `crate::vblank_chain::control_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, kind, enable, permit);` | PASSIVE..DISPATCH | caller holds `state_lock`; no permit = EN untouched |
| 1. `set_vid_pn_source_address` (~2847), in `note_address` block | `crate::vblank_chain::note_source_address(&mut ctx.vblank_chain, arg.vid_pn_source_id, arg.primary_segment, arg.primary_address);` | PASSIVE | caller holds `state_lock` |
| 6. `present` (~4531) | `crate::vblank_chain::note_flip(&mut ctx.vblank_chain, buffer, address, segment, pitch, format, immediate);` (3 when Immediate, M7) | PASSIVE | caller holds `state_lock` |
| 2. `get_scan_line` (~3164) | `let (sl, vb) = crate::vblank_chain::scanline_at_now(&ctx.vblank_chain);` | PASSIVE..DISPATCH | caller holds `state_lock`; pure read, no klog |
| QueryCurrentFence (~7040) | `flip_token_fence(&ctx.vblank_chain)` (token space) / `completed_present_id(&ctx.vblank_chain)` (present-id space) | any | pure read; never merged into DMA `last_completed_fence` |
| Modeset (gate-5, future) | `arm_head`, `set_head_running`, `register_buffer`, `note_buffer_resident`, `note_notifier_snapshot`, `flush_for_mode_change`, `confirm_mode_change` | PASSIVE..DISPATCH | caller holds `state_lock`; each proof-input change publishes the snapshot |
| StopDevice (~2191) | `crate::vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, permit);` | PASSIVE | caller holds `state_lock`; ISR quiesced by the StopDevice contract |
| Reset (~6747) / RestartFromTimeout (~6768) | `crate::vblank_chain::tdr_reset(&mut ctx.vblank_chain);` / `crate::vblank_chain::restart_after_tdr(&mut ctx.vblank_chain);` | DISPATCH | caller holds `state_lock` |

Drains and TDR/stop discards cancel tokens only; they never report a
flip as `Flipped`.

### 10.4 Counters (klog, emit phase, throttled)

`HwVblank` (accepted, last ts ns, shed, gate denied), `DpcRuns` (runs,
ring dropped, retired, divergence), `FlipTokI` / `FlipTokR` (issued,
retired, fences). No new klog tags or sites were added in this rev (a new
site would grow the shrink-only klog budget). The ISR-notify count is kept
in-state (`isr_notified`) for the next klog revision.

Added in the G5-4 fold, in-state and sticky:

- `flip_refused` (`vblank_chain::flip_refused(state)`, H2-5 N4): every
  accepted retrace the flip chain did not take (a refused event or a head
  mismatch). Counted, never swallowed. Not yet emitted to klog; the
  evidence path reads it through the accessor.
- `FlipCounters::duplicate_events` (A3): same-timestamp events shed as
  duplicates. `FlipCounters::invalid_events` also counts `InvalidTimestamp`
  (ts 0, A9).

### 10.5 Open questions (unverified, never guessed)

- **OQ-W1** (unchanged): CRTC notify buffer offsets (type@0x00,
  VidPnTargetId@0x08, PhysicalAddress@0x10) must be pinned against
  `dispmprt.h` / the WDK before any VM enable.
- **OQ-C4**: the arm-time inherited scanout address (before the first
  flip) is not latched. Until it is, no notify is issued before
  SetVidPnSourceAddress, by design (fail closed, C-4).
- **OQ-R1**: the admission snapshot can go stale between the ISR decision
  and the DPC replay if a PASSIVE mutation changes the expected address
  or the armed head in that window. The replay then rejects, which is
  counted as a divergence and withholds the flip retirement; the OS
  notify already reflects the hardware latch at admission. Expected rare;
  needs hardware counts to confirm.
- **OQ-R2** (new, G5-4 fold): two retraces admitted in one ISR round
  against the same head, with a flip completing between them in the DPC,
  make the second replay refuse (the head moved). That is counted as
  divergence and never proven at a stale address. Whether real delayed
  DPCs produce this often enough to matter needs hardware counts.
- **OQ-A4** (open, other lane): `AtomicVblankLatch` (scanout_presenter)
  is still an unauthenticated latch (ADV-4). See §10.8.
- **OQ-P1**: `ProgramFlip` outcomes are produced and counted under the
  lock (`VblankDrain::program_flips`), but the EVO surface write is not
  wired (no verified head-surface register path offline). Gate-5 seat.
- **OQ-D1**: `DxgkCbNotifyInterrupt` and `DxgkCbQueueDpc` called from
  the DIRQL interrupt routine is the contract rev in glm T-g [D]; not
  exercised on a VM or on silicon.
- **OQ-W2** (unchanged): routing of `message_number` if dxgkrnl grants
  multiple messages.

### 10.6 Evidence

**[V]** Core, `cargo test --workspace` (1220 passed, 0 failed, 9 ignored;
no stack overflow): `isr_handoff_model/tests.rs` (admission branches
including duplicate and zero timestamps, VSYNC-off replay, seqlock
publish/unarmed read, ring FIFO/storm/wrap, timestamp clamp, handoff
kind flags); `src/nvidia/tests/fuzz_isr_handoff.rs` (live-chain
equivalence fuzz, 400 histories); `src/nvidia/tests/flip_fold_seqlock.rs`
(two-thread torn-publish coherence test, host only); the
`vblank_notify_model` and `flip_chain_model` fold tests (§10.7).
`src/nvidia/tests/flip_adversarial.rs` (G5-7 file, unchanged except as
noted in §10.7): ADV-3 and ADV-5 active and passing; ADV-1, ADV-2 and ADV-4
ignored with reasons. Kernel: `vblank_chain.rs` host-checked (full and
display-only features; known unwinding only). Strict and baseline audits
(IRQL, stack frames, klog budget, blocking calls, synthetic events, gate
isolation, PCI bus touch, debug break, unsafe SAFETY, display test
coverage, test-coverage matrix baseline with `new = 0`, generated-doc
freshness) pass. The ISR notify site still classifies `hardware_sourced`
with types `[3]`.
**[A]** Kernel re-arm (A6), N3 constant and N4 counter are not host-tested:
`kernel-wddm` is only type-checked on the host. Their behavior is [A] until
a VM run.

### 10.7 Adversarial fold (G5-7 A2/A3/A6/A9; H2-5 N3/N4)

| Finding | Fix (this rev) | Tests |
| --- | --- | --- |
| A2 (HIGH) proof on latest DDI address | Single proof source (§10.2 point 7): flip-chain head while queued, else tracked. | `head_latch_override_is_the_single_proof_address`; `retrace_for_the_latest_address_must_not_complete_the_queued_head` (ADV-2 corrected, see below); ADV-5 source audit (passing) |
| A3 (HIGH) equal timestamps double-latch | Timestamps strictly increasing at all three layers: ISR sheds equal (`NonMonotonic`); owned chain refuses equal (`NonMonotonicTimestamp`, counted as divergence on replay); flip chain sheds equal as an empty batch and counts `duplicate_events`. A distinct vblank at real cadence never shares a timestamp. | ADV-3 (passing); `equal_ts_is_a_counted_duplicate_not_a_second_latch`; `isr_refuses_duplicate_and_zero_timestamps...`; `proven_ts_backwards_rejects_frozen` (its equal-ts assertion is now a refusal) |
| A6 (MED/HIGH) TDR restart does not re-arm | `tdr_reset` records the armed head (`tdr_head`) and disarms as before. `restart_after_tdr` re-arms BOTH chains: the proof chain first (head re-armed, CRTC_VSYNC enabled, head not running until the OS observes it awake, notifier invalid until a fresh snapshot), then the flip chain reopens. Returns 3 when no head was armed before the reset; a stop clears `tdr_head`. | [A] host check only (kernel code) |
| A9 (LOW) QPC first sample 0, wrap on backwards | ts 0 is the unset sentinel and invalid at all three layers (`InvalidTimestamp`). `qpc_counts_to_ns` is checked (backwards or base-equal -> 0), saturating, total. | `qpc_counts_to_ns_is_exact_total_and_saturating`; `proven_ts_zero_is_invalid_evidence`; `zero_ts_is_invalid_evidence_without_state_change`; the ISR zero-ts case in `isr_refuses_duplicate_and_zero_timestamps...` |
| H2-5 N3 (MED) `vsync_boundary` always true | `CRTC_VSYNC_IS_BOUNDARY` is the documented constant and the single construction site. Only the CRTC_VSYNC retrace reaches the ring (C-1), so no other event can be a boundary. A non-boundary event never latches (model). | `non_boundary_event_never_latches_a_queued_head`; `kernel_vsync_boundary_is_the_documented_constant` (source audit) |
| H2-5 N4 (MED) silent refusals | Every flip-chain refusal and head mismatch in `drain_one` increments `flip_refused` (§10.4). | [A] host check only |

Seqlock coherence (orchestrator point 4): the torn-read check is a threaded
test (`flip_fold_seqlock.rs`), because a single-threaded test cannot observe
a torn publish. It is host-only evidence ([V]), not a claim about silicon
ordering.

ADV-2 correction: the original `multi_flip_queue_must_prove_the_head_address`
expects a retrace that proves VA1 to complete the queued head VA0. That
contradicts the proven-address gate (`flip_chain_model.rs`, the head address
check), which correctly refuses it. It stays `#[ignore]` with that reason.
The corrected expectation is the new test above. Orchestrator ruling on
replacing G5-7's test body is pending; it was not rewritten.

### 10.8 Single mechanism (H2-5 N2 ruling)

There is ONE ISR-to-DPC mechanism: the kernel `vblank_chain` SPSC ring plus
the owned `VblankNotifyChain`. The core `AtomicVblankLatch` (scanout_presenter
facade, G5-5 lane) is only a pure model of this contract and must match it
exactly: one event per vblank; strictly increasing timestamps with ts 0
invalid; a single producer (ISR admission) and a single authority (DPC
replay); a latch consumed only through the authoritative replay; every
refusal counted.

Split: the ISR decides notify (lock-free, DIRQL: dismiss, then
`DxgkCbNotifyInterrupt`, then `DxgkCbQueueDpc`, all before TRUE). The DPC
decides completion (replay on the owned chain, then the flip chain, under
`state_lock`; then the deferred notifies after unlock).

Alignment of `AtomicVblankLatch` with this contract is G5-5's change. It is
NOT verified on this branch, and ADV-4 (unauthenticated latch) stays open
until it lands.

## Open questions (wiring-level; hardware OQs live in `docs/VBLANK_HW_PATH.md`)

- OQ-W1 (CRTC notify-arm layout): UNVERIFIED. Pin
  VidPnTargetId/PhysicalAddress offsets from `dispmprt.h`/WDK
  before wiring; see the `0x119` lesson (§6.1).
- OQ-W2 (`message_number` routing), narrowed (G5-4c): nouveau
  proves single-message MSI + ISR leaf scan (`pci_enable_msi`
  singular + `msi_rearm`, `nvkm/core/intr.c` leaf-stat scan), so
  the honest WDDM shape is ONE MSI-X message: log
  `message_number`, scan TOP→leaf→PDISP unconditionally.
  Residual UNVERIFIED: routing if dxgkrnl grants multiple
  messages (no open source maps GPU vectors to MSI-X messages).

## Verification (`[V]`)

**[V]** This spec wires already-proven models: head-timing
decode/ack/ring (`irq_demux_model` tests + `fuzz_irq_...`
including OQ-2 table/leaf oracles), ownership/router
fail-closed, notify chain gates + proven latch
(`vblank_notify_model` tests + extended `fuzz_vblank_notify`
with notifier-word ops and frozen-on-error assertions), and the
G5-4d gate-1 probe (`rm_intr_table` gcc-grounded wire tests +
`fuzz_wire` entries; `intr_table_probe` status table, refusal
never-decodes, resolved/no-grant/bad-reply, in-place vs
converted differential), and the G6-11 extension
(`hardware_vblank_proven_ts` stamp/monotonic/fence/anchor unit
tests + `fuzz_vblank_proven_ts_monotonic_and_anchored`; kernel
`vblank_chain.rs` host-checked + IRQL/klog-budget/blocking/stack/
unsafe/synthetic audits `new=0` with the site at
`hardware_sourced types=[3]`). The KMD lead's post-wiring proof is
mechanical: `python3 tools/audit_synthetic_events.py --strict`
must report the new site `hardware_sourced` with types `[3]`
and zero new violations; any other verdict fails the wiring,
not the audit.