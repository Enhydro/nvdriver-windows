# Gate-5 kernel wiring design

**Status: design only. No kernel path is enabled or changed here.** This
design is based on combined G5 follow-ups `merge/g5-followups` at
`8ebcd65`. It specifies how the full-WDDM KMD could compose the G5-3 RM
sequence, G5-2 EVO methods, G5-5 scanout session, G5-4 hardware-vblank
chain, and G5-6 rollback journal. It is not a readiness approval: the
cross-model review lists blockers that must be resolved before any wiring
or VM run. Sources and evidence remain clean-room `[A]`/`[D]`/`[V]`;
there is no `[VM]` or `[H]` claim.

Related specifications: [G5 readiness review](GATE5_READINESS_REVIEW.md),
[RM sequence](GATE5_RM_SEQUENCE.md), [EVO channel allocation](EVO_CHANNEL_MODEL.md),
[EVO method stream](EVO_METHOD_STREAM.md),
[scanout session and surface](SCANOUT_KERNEL_WIRING_SPEC.md),
[hardware-vblank path](VBLANK_KERNEL_WIRING_SPEC.md),
[rollback journal](GATE5_ROLLBACK.md), the focused
[Gate-5a RM-only dispatcher/permit design](GATE5A_DISPATCHER_DESIGN.md), and
[GET_ACTIVE 0x1f analysis](GET_ACTIVE_0X1F_ANALYSIS.md).

## Safety boundary and selector

The existing `nvwin_evo_gate.txt` remains its own legacy diagnostic
selector: digit `4` is the bare-UPDATE experiment, digit `5` is the
deny-only 4a placeholder, and digit `9` is a legacy experiment. None of
those values means true gate 5. A true gate-5 dispatcher must not be
reached from `ampere_evo_gates`, the legacy selector match, or either
legacy UPDATE helper.

Use a separate, exact-token file such as
`nvwin_g5_stage.txt`, parsed by a dedicated `ampere_gate5_dispatch`:

| Value | Meaning | Default / failure behavior |
|---|---|---|
| absent, `0`, malformed, extra bytes | disabled | return DENY; issue no G5 RM mutation, allocation, EVO method, or interrupt enable |
| `1` | RM-only link stage (5a) | execute only after the common G5 mutation permit; never allocate EVO channels or publish a method |
| `2` | full from-scratch modeset (5b) | execute the complete RM + EVO + scanout + hardware-vblank path after all readiness checks |
| any other value | unsupported | return DENY |

The new file is only a stage selector; it is not the safety permit. Before
the first G5 state mutation, both stages acquire one shared
`G5MutationPermit`. Its decision must combine the explicit opt-in, the
persisted busy/crash lock, a per-driver-load once-only latch, and a
separate persisted G5 stage-progress value. G5 progress is independent of
the legacy EVO `boot_kicks` counter: stage 1 (RM-only) follows progress 0,
and stage 2 (full modeset) follows a successfully completed stage 1. The
KMD must use `hw_gate::evaluate_gate5`, never pass the G5 selector digit to
`hw_gate::evaluate_gate`. Missing opt-in, malformed state, stale `B` lock,
unknown stage, or a failed readback denies the transaction. The existing
`evo_kick_begin` cannot be
reused unchanged: it gates only the EVO kick and requires a currently
active head to restore, while true gate 5 is a from-scratch transaction
on an inactive head. `hw_gate::evaluate_gate` also cannot be treated as
the permit by itself: its current first-kick-after-abrupt-boot policy and
the Ampere EVO file-lock policy differ, and Ampere does not currently use
that model. The next implementation must unify those policies behind one
KMD call path and prove that DENY happens before every mutating operation.

Gate 5 is a single transaction per driver load. Acquire the persisted
lock before allocating G5-owned display objects or issuing AUX/RM writes;
leave it busy on an unconfirmed failure. A user-cleared lock is required
after an abrupt transaction. Never infer that an earlier 5a run trained
the current link: re-read the current link and route on every invocation.

## Runtime ownership and call flow

Keep the runtime state in the full-WDDM adapter context, not on the
`StartDevice` stack:

```text
StartDevice
  ├─ ordinary adapter/GSP startup and read-only display discovery
  └─ create G5 runtime in DENY / Disarmed / Empty state

CommitVidPn (only after the PASSIVE_LEVEL contract is confirmed)
  ├─ record the selected source, target, EDID mode, and generation
  ├─ reject unsupported topology before any display mutation
  └─ queue one bounded PASSIVE_LEVEL G5 transaction if selector permits
       ├─ acquire G5MutationPermit + write-ahead journal intent
       ├─ run G5-3 RM objects, route, link train, stream config/readback
       ├─ allocate/program G5-1 channels and G5-5 scanout resources
       ├─ build/publish G5-2 complete interlocked Core+Window update
       ├─ arm G5-4 hardware vblank only after update/readback succeeds
       └─ mark ScanoutSession ready; later DDIs feed real resident flips

ISR (DIRQL) ── MMIO latch/ack + fixed ring only ──> DPC ── WDK callbacks
Stop/TDR/D3 ── G5-6 journaled, bounded rollback; no freeing while Held
```

`ampere.rs` owns GSP-RM transports, exact RM codecs, object handles,
channel resource creation, and the PASSIVE_LEVEL G5 executor. `dxgk.rs`
owns WDDM DDI dispatch, the DIRQL ISR/DPC, `ControlInterrupt{,2,3}`,
scanout session updates, and callbacks into dxgkrnl. The ISR must not call
RM/GSP, allocate, sleep, or acquire a PASSIVE lock. All cross-layer state
passed to the ISR is fixed-size, nonpaged, and established before the
head-timing interrupt is enabled.

`CommitVidPn` is the candidate trigger because it supplies the selected
VidPN, but its IRQL, lock, and callback-lifetime rules must be checked
against the public WDK before implementation. If the full RM sequence
cannot run safely in that callback, queue it to a dedicated bounded
PASSIVE_LEVEL worker and defer hardware light-up. Never run RM RPCs,
link training, allocation, or EVO publication from `SetVidPnSourceAddress`
when it is invoked on a DIRQL/MMIO-flip path. That DDI only records the
requested address and hands work to the already-owned session path.

The per-adapter G5 runtime contains the selected stage and generation,
`G5MutationPermit`, `Gate5Journal`, RM handles/route, channel handles and
pushbuffer ownership, scanout allocation/residency, `ScanoutSession`,
vblank chain state, and an explicit terminal state (`Denied`, `Prepared`,
`Running`, `Clean`, `LeakedSafe`, or `Held`). Teardown and TDR operate on
this state; no DDI reconstructs hardware ownership from a log or guessed
handle.

## Ordered transaction and required seams

The order below intentionally places the permit before all G5 mutation,
allocates the display objects before DP training, and keeps the source
training owner in RM. The G5 pure models and G5-6 forward plan must be
reconciled to this same order before a kernel implementation starts.

| Phase | Kernel owner | Work and required evidence | Abort condition |
|---|---|---|---|
| 0. Observe | `ampere.rs` read-only probe | Read supported/connected outputs, EDID, head count, `GET_ACTIVE`, DP config/status, DFP info, and display static info. Select displayId `0x800`, the EDID-native 1920×1080@60 mode, and a known head. | Missing/invalid EDID, ambiguous connector/protocol, malformed RM reply, unknown head, or any active/unknown head state. Do not overwrite an active GOP/firmware head as a fallback. |
| 1. Authorize | dedicated `ampere_gate5_dispatch` | Parse exact stage; acquire shared permit and persisted lock; reserve one run; append journal intent before the first state-changing action. | Missing opt-in, stale busy lock, prior unacknowledged failure, duplicate invocation, or no explicit stage. Zero mutating RM/EVO calls on DENY. |
| 2. Allocate RM roots | `ampere.rs` G5-1 sequencer | Allocate the client/device/subdevice/display-common and NVC670 display root using the GSP-RM wire form. GSP-RM NVC670 root allocation uses **zero parameter bytes**; the 12-byte count structure is not sent on this path. | Any nonzero RM status, handle collision, or partial allocation not represented in the journal. Do not retry an uncertain allocation with the same handle. |
| 3. Acquire route | `ampere.rs` G5-3 codec | Query the connected DP output, assign its SOR once, decode the returned SOR/head/protocol into `Route`; never hardcode SOR 0. Include `DP_CONFIG_STREAM` in the model/codec before kernel wiring. | Returned assignment does not cover displayId `0x800`, unsupported DP protocol, or route fields cannot be reconciled. Assignment has no known unassign control; journal it as retained RM ownership. |
| 4. Train and configure DP | `ampere.rs` G5-3 / DPLib sequence | Use the single GSP-RM source trainer (`NOTIFY_LT`, bounded `DP_CTRL` retry/fallback, status/error decode), required conditional sink power AUX operations, post-LT adjustment/FEC when supported, then `DP_CONFIG_STREAM` for SST. Verify `DP_GET_LINK_CONFIG` and sink status. Do not also run the manual AUX CR/EQ trainer. | Any retry bound exhausted, nonzero/unrecognized RM status, missing stream config, or readback mismatch. Roll back the completed RM prefix. |
| 5. Allocate EVO + scanout backing | `ampere.rs` G5-1 and G5-5 | Reserve display instance memory outside VidMm's allocatable range; create real RAMHT/context-DMA bindings (not fixture handles); allocate Core and one selected Window channel; register coherent pushbuffers with aperture 3 for snooped cached DMA; allocate/pin non-evictable VRAM scanout and notifier storage; use consistent route/window/handle identities. | No RAMHT/ctxdma builder, unreserved instance-memory range, unknown window instance, PB registration mismatch, unsupported format, or residency not proven. These are current NO-GO items, not soft warnings. |
| 6. Build and publish mode | `ampere.rs` G5-2 builder | Generate complete head/SOR/raster/viewport/core image and Window plane from the actual EDID, route, link, and resident scanout. Resolve 1024-byte scanout offset alignment, WDDM primary format, usage bounds, valid head/SOR/window ids, and notifier handles. Publish the Core+Window pair using the modeled interlock; never submit a bare UPDATE. | Any unresolved method word, defaulted/placeholder address, invalid bounds, or failed PUT/GET/notifier proof. A method submission is a state mutation and remains under the same permit. |
| 7. Arm real vblank and expose | `dxgk.rs` G5-4 + G5-5 | After successful update and verified active/awake head, enable the proven display stall vector/head timing bit, latch/ack in ISR, queue a fixed snapshot, then DPC maps head→source→target and calls `DxgkCbNotifyInterrupt(CRTC_VSYNC)` / `DxgkCbNotifyDpc`. Complete a flip only from hardware-correlated notifier/latch data. | Unknown MSI-X vector (OQ-2), no validated address/notifier latch source (OQ-3), no head AWAKE, wrong source/target mapping, or event storm. Keep the chain disarmed. |
| 8. Commit/flip lifecycle | `dxgk.rs` + `ScanoutSession` | `CommitVidPn` records generation; residency and address DDIs update the session; visibility is idempotent and only lights a resident, latched source; present is accepted only when its allocation/adapter arguments are proven. Maintain truthful per-node fence completion. | Do not report synthetic scanout, vblank, flip, or fence completion. On a transient unready state, follow the WDK contract and defer hardware work; never invent a success event. |

**Current readback limit [A].** The connector diagnostic now issues the
read-only `DP_GET_CAPS` only after `SPECIFIC_OR_GET_INFO` succeeds and
identifies a DP-A SOR. It records RM status, maximum link rate, DP versions,
UHBR support, and FEC support. This does not establish the source lane-count
limit, sink DPCD capabilities, or a selected EDID timing. Until those values
are read and validated, the KMD must refuse G5-3 plan construction rather
than supply fixture defaults or guessed `SequenceInputs`.

### Field invariants at the KMD seam

- The `Route` handed to `evo_method_stream` is derived from successful
  RM assignment/readback; its SOR, head, DP-A protocol and Window instance
  match the G5-1 handles and G5-5 `ScanoutSession`.
- G5-2's context-DMA/notifier handles equal the G5-1 objects actually
  bound in RAMHT. G5-5's surface address and pitch are the same values
  encoded in the C67E method words. No fixture `0xbeef...`, hard-coded
  `route.sor = 0`, or guessed user-page index crosses the seam.
- Choose one alignment rule (the stricter 1024-byte G5-5 rule is the
  design default; page-aligned allocations satisfy it), and one format
  the WDDM primary, scanout allocator, and C67E encoder all support. If
  B8G8R8A8 cannot be represented by the verified encoder, reject that
  mode/primary format or add and prove the encoding before wiring.
- The source surface must be pinned and non-evictable from before the
  first UPDATE until the head is proven quiescent and the channel is
  retired. `SetVidPnSourceAddress` cannot turn a nonresident address into
  a flip.

## G5-4 ISR/DPC and ControlInterrupt contract

The G5-4 host-direct PDISP path is design-only. For GA104, the model's
head-timing decode uses the open-source register evidence documented in
`VBLANK_KERNEL_WIRING_SPEC.md`: dispatch summary, per-head status, W1C
ack, enable state and AWAKE check. The kernel still has to identify the
actual GA104 display stall vector (OQ-2) and prove that the required
registers are reachable and correctly claimed in the host ISR. Until that
evidence is closed, do not connect `ControlInterrupt{,2,3}` to an
unverified vector.

The ISR does only bounded MMIO reads/writes and a fixed-size ring enqueue.
It reads the dispatch summary, reads status only for indicated heads,
classifies/acks only a display head-timing event, and returns "ours" only
when it decoded a real source. The DPC drains the ring, validates the
head/source/target mapping, obtains the verified hardware latch or
notifier completion payload (OQ-3), and issues WDK callbacks at the
documented IRQL. `ControlInterrupt` enables/disables the mapped head's
hardware interrupt only while the G5 head is owned; it does not start a
timer. Full-WDDM CRTC_VSYNC has no software-timer fallback. The
display-only `DISPLAYONLY_VSYNC` path remains separate and is not a G5
source.

## Rollback, journal and lifecycle

Before wiring, reconcile `gate5_rollback_model::ForwardStep` and
`gate5_rm_sequence_model::StepKind` so the journal describes the real
order: gate permit first; objects before DP training; one owner for DP
training; stream configuration before EVO; then channels, scanout
resources, notifiers, interlocked publish, head arm, and visibility.
Remove raw AUX CR/EQ training from both forward and undo plans. Add
rollback holdings for SOR assignment/DP stream configuration, accounting
for the fact that RM exposes no SOR-unassign control; keep an assignment
held if there is no proven safe release. The current G5-6 forward plan
puts `HwGateAllow` after earlier mutations and does not align with the
G5-3 source-training order, so it is not an executable KMD recipe yet.

Append the G5-6 binary journal intent before each step's first
hardware-touching instruction and its outcome immediately after. Keep
the fixed journal and vblank ring in nonpaged adapter memory. Text klog
is change-only and contains checkpoints, failures and seal; never log per
poll or per-vblank. All file flushes remain PASSIVE_LEVEL and occur only
at seal/StopDevice. The shared stop budget bounds waits. On an uncertain
PUT, missing notifier, timed-out quiesce, or failed teardown, set `Held`,
disarm/mask interrupts and retain every DMA/object the display engine
might still access. Freeing a surface or channel requires a proven
quiesce/retirement result; no reset is inferred.

Rollback ordering for a published update is: disarm vblank chain; mask
head interrupt; request blank; prove quiescence within budget; retire and
free Window/Core channels; release pushbuffer/notifier/ctxdma and pinned
surface only after channel retirement; then undo link/stream/power state
as supported; return the gate to DENY; seal and flush the journal. Stop,
Remove, TDR and D3 paths consume the same lifecycle plan. D3/resume
preserves allocations only when saved head/link state is validated;
otherwise it performs full rollback before any new attempt.

## Static auditors required before any kernel wiring

Extend these audits alongside this design; their generated reports are
not regenerated in this design-only change:

1. **`tools/audit_gate_isolation.py`:** keep the legacy gate-1/2/3/4/9
   checks, and add explicit coverage for the legacy gate-9 call chain
   (it currently reaches Core/Window UPDATE helpers without the normal
   interlock). Recognize the dedicated `nvwin_g5_stage.txt` selector and
   `ampere_gate5_dispatch`, prove missing/invalid selector is DENY,
   prove a G5 permit-return dominates the call into the G5 executor, and
   walk its same-module call graph. Reject a path from G5 dispatch into
   `ampere_evo_gates`, `ampere_core_channel_legacy`, or bare-update
   helpers. Audit all G5 RM-mutating controls, RM allocations, pushbuffer
   writes/PUT, head interrupt enables and EVO UPDATEs: none may be
   reachable before the permit. Gate 5 is a full path and may reach these
   operations only under the dedicated permit; stage 5a may reach RM
   training controls but must not reach channel alloc, MMIO methods,
   UPDATE, or interrupt enable. Keep legacy digit 5 deny-only.
2. **`tools/audit_synthetic_events.py`:** preserve the sole
   `DISPLAYONLY_VSYNC` type-5 allowlist. Add a strict CRTC_VSYNC/type-3
   rule: any timer/DPC/software-tick source is a violation even if some
   nearby referencer happens to contain an MMIO read. Require the type-3
   notification call chain to consume a typed hardware-vblank snapshot
   produced by the display ISR, with the head-timing MMIO decode/ack and
   validated source/target mapping; an unknown, timer-derived or
   uncorrelated notification fails. Do not bless a new path by adding a
   baseline entry. The DPC is delivery context only, never the source of
   a hardware event.

The source audit heuristics must fail closed on an unrecognized G5
selector or notification type. Fixture coverage for direct call, helper
call, alias selector, invalid/default selector, legacy bypass, timer
type-3, missing ISR provenance, and valid hardware snapshot is required
when these auditor changes are implemented. Generated audit reports and
baselines must be updated only by their generators, never hand-edited.

## No-go list and implementation order

This design is not permission to implement or execute gate 5. The
following are prerequisites:

1. Close the gate-9 legacy interlock bypass and unify the G5 permit with
   `hw_gate` semantics; keep the new selector default DENY.
2. Fix the G5-3/G5-6 plan mismatch: root allocation wire args, allocation
   before link training, no raw AUX CR/EQ training, `DP_CONFIG_STREAM`,
   SOR→route glue, and matching rollback holdings/order.
3. Complete/reserve display instance memory, real ctxdma/RAMHT creation,
   correct coherent pushbuffer aperture, and one consistent handle map.
4. Reconcile the method-stream usage bounds, surface alignment, and WDDM
   primary format. Do not substitute a CPU copy or synthetic display
   notification.
5. Close G5-4 OQ-2 (GA104 interrupt vector) and OQ-3 (hardware-correlated
   flip/latch source); wire the ISR/DPC only after the static audit proves
   CRTC_VSYNC is hardware-sourced.
6. Reconcile and re-review G5-6 failure-at-every-step rollback and
   journal order against the final combined plan. Pass offline validation
   before any deployment or user-approved VM run.

Current conclusion: **G5 kernel wiring remains NO-GO.** This document
describes the intended composition and static safety proofs; it changes
no kernel behavior, does not authorize a build/deploy, and does not
authorize any VM or GPU action.
