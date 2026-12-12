# Stage B flip wiring plan — missing seats between DDIs and the landed chain `[A]`

**Status: PLAN ONLY. Nothing here is implemented by this document;
every mutating step below needs its own exact user-approved stage
description before execution. Evidence tags: `[A]` static analysis
of the tree at main `9a87206` (plus landed adoption seats),
`[V]` offline tests cited, `[VM]` guest observations to date.**

## 0. Where things stand (verified on main `9a87206`)

Landed and wired: hardware vblank chain (`vblank_chain.rs`, sole
`VblankNotifyChain` owner), ISR claim+notify+`QueueDpc`, DPC drain,
flip-chain consumption, address latch (`note_source_address`),
scanline source swap (`scanline_at_now`), control arm seats
(`control_vblank` under `consult_gate6`), and Stop/TDR/power/
surprise drains. The chain is **fed by nothing**: there are zero
kernel callers for `note_flip`, `arm_head`, `set_head_running`,
`note_notifier_snapshot`, `register_buffer`,
`note_buffer_resident`, or `ScanoutPresenter` outside
`vblank_chain.rs` itself (grep-verified, 2026-12-11). A first DWM
flip is therefore **not completable** today: even a retained
retrace would find no armed head, no valid notifier snapshot, no
registered buffers, and no queued tokens. This is gate-5 executor
scope (finding F2), not a defect in the landed chain.

Consequence for any live run before seats S1–S4 below: the device
should start and probe durably (liverun1 proved the retention
path), but once DWM presents to the NVIDIA adapter its flip waits
still stall (token thread waits for kernel tokens that are never
issued) and the known AppHang recurrence ~2–3 min after enable is
still expected. That outcome would be evidence about the missing
seats, not a regression.

## 1. Missing seats

Line numbers are main `9a87206`, `kernel-wddm/src/dxgk.rs` unless
stated. "Mutating" = writes hardware-visible state beyond chain
bookkeeping and needs an exact approved stage description.

| Seat | Location | Calls | IRQL / lock | Mutating? | Prerequisites |
|---|---|---|---|---|---|
| S1a Arm at modeset | `dxgk_ddi_commit_vid_pn:3213` (after `kmdod::vidpn::commit_vidpn` SUCCESS) | `arm_head(state, 0)` + `set_head_running(state, 0, awake)` after a STATE readback via `head_state_is_awake` | PASSIVE (CommitVidPn) / `state_lock` | No (chain state + MMIO reads only) | OQ-W1 notifier offsets pinned first for S1b |
| S1b Notifier snapshot | same site, after S1a | `note_notifier_snapshot(state, …)` from EVO notifier register readback (F1 precedent offsets: target @+0x08, address @+0x10 — pin vs `dispmprt.h` before any VM run) | PASSIVE (MMIO reads) / `state_lock` | No (reads) | OQ-W1 pin; without snapshot every drain sheds (`!notifier_valid`) |
| S2 Buffer registration | gate-5 modeset executor (new seat; no DDI today) | `register_buffer(state, idx, ScanoutBacking)` + `note_buffer_resident(state, idx, true)` per scanout buffer | PASSIVE / `state_lock` | **Yes** — backing allocation/pin is VRAM state (approval per stage) | Kernel scanout allocator seat (gate-5 `ScanoutBacking` allocation/pin wiring; core model landed, kernel allocator unwired) |
| S3 Submit at Present | `dxgk_ddi_present:4713` (after existing pinned-offset decode, before `advance_dma_nop`) | `consult_gate6(FlipChain)` → `note_flip(state, buffer, address, segment, pitch, format, immediate)` | PASSIVE / `state_lock` for consult+submit | No (pure queue; programs nothing) | Allocation→buffer identity decode (allocation-list entry → registered index; today only first-6 diagnostic reads exist); format/pitch from allocation desc |
| S4 ProgramFlip consumption | DPC drain outcome routing (`dxgk_ddi_dpc_routine`, after `drain_to_notify`) | `iso_program_for(...)` EVO window flip stream push for each `ProgramFlip` outcome | DISPATCH / lock released (emit phase) | **Yes** — EVO method writes (approval per stage) | G5-2 window flip stream builder at kernel seat; EVO channel/ctxdma executor (gate-5) |
| S5 Fence publish | `dxgk_ddi_query_current_fence:7279` + DPC Complete handling | `flip_token_fence` / `completed_present_id` reads (never merged into DMA fence space); publish via existing fence-notify discipline | QueryCurrentFence: caller's IRQL (pure read) | No (read) / publish is dxgkrnl-visible state (with S4 approval) | S3/S4 live tokens |
| S6 Mode-change flush/confirm | `dxgk_ddi_commit_vid_pn:3213` topology-change edge | `flush_for_mode_change(state, timing)` on topology change; `confirm_mode_change(state)` at modeset completion | PASSIVE / `state_lock` | No (chain bookkeeping; emits superseded completions at next event per A7 — flush-time emission is the A7 fix option, still pure) | S1 arm state present |

Notes on existing landed seats that stay as-is: address latch
(`note_source_address`, tracks latest address only — proof source
is the flip-chain head address per A2, handled inside
`drain_one`), scanline swap, control arms, ISR claim, DPC drain/
emit, DMA-pending bracket, and all drains. `PresentToHwQueue`
stays `NOT_SUPPORTED` (honest, G6-8) until an executor exists;
no seat proposes changing it in this plan.

## 2. Honest-failure interim (until S1–S4 land)

No code-only no-hang interim exists without synthetic events
(forbidden) or breaking start:

- `FlipCaps` keeps `FlipOnVSyncMmIo` (0x2): clearing it failed
  adapter start in VM `#153` `[VM]` — un-advertising is not a
  safe interim.
- `PresentToHwQueue` already refuses cleanly (`NOT_SUPPORTED`),
  forcing the `DxgkDdiPresent` fallback whose CDD blits complete
  via the DMA-sync path; DWM composition flips targeting the
  NVIDIA source still wait on CRTC_VSYNC tokens that cannot be
  issued pre-S3/S4. The honest symptom is the observed AppHang,
  not a silent black frame — acceptable and diagnosable, and the
  operational interim remains the proven workflow (adapter
  disabled → BasicDisplay desktop).
- Flag refusals (`FlipImmediate`/`SharedPrimaryTransition`),
  MPO3 plane guard, and similar honest returns are already in
  place and must stay: they prevent accepted-and-never-completed
  work from being queued by corruption of the return contract.

## 3. Pure-seat wiring possible now (no hardware mutation)

S1a/S1b (arm + snapshot at CommitVidPn success, reads only),
S3 submit seat (queues tokens; denies cleanly with
`BufferNotRegistered` until S2 registers buffers — the denial
itself is testable offline), S6 flush/confirm bookkeeping, and
the S5 query reads can all land offline-gated with **zero EVO
writes**: the chain would arm, accept proven retraces, queue
tokens, and shed/deny submissions honestly — still no completed
flip, but every bookkeeping path exercised. S2 (registration
allocator) is the first mutating step; S4 (EVO program) is the
first hardware-visible flip. Neither needs to precede S1/S3.

## 4. Commit breakdown (each ≤50 touched lines, frames ≤1024 B)

| Commit | Contents | Gate |
|---|---|---|
| C1 | S1a+S1b+S6 seats (CommitVidPn arm/snapshot/flush) + `note_power`-style outline discipline retained | fmt/clippy/test/kernel-check/audits/asm-guard (≤768 pref.) |
| C2 | S3 Present submit seat (pinned decode + consult + `note_flip`; identity decode behind registration map) | same + cross-model submit/deny tests |
| C3a | S2 kernel scanout allocator seat (backing alloc/pin; no chain calls yet) | same + allocator model diff tests |
| C3b | S2 registration calls in modeset executor (register/resident) | same |
| C4 | S4 ProgramFlip consumption + S5 fence publish — **mutating; needs approved stage description before any VM enable with it** | same + drain/complete property tests |
| C5 | S4-adjacent cleanup (dead presenter seams, docs) | slim gate |

Windows rustfmt is authoritative for `kernel-wddm` formatting
(local rustfmt diverges on import order/line-wrap — format only
the hunks you touch, verify on the debugger before landing).

## 5. Ranked proposal + ETA (lane-days, loaded host)

1. **C1 arm/snapshot/flush seats** — KMD lane, ~0.5 day. Unblocks
   proof acceptance end-to-end (ISR/DPC exercise against a live
   armed chain with zero EVO writes).
2. **C2 Present submit seat** — KMD lane, ~0.5–1 day (identity
   decode is the risk; fallback: submit only when allocation
   identity matches a registration record, else honest deny).
3. **C3 allocator + registration** — KMD + G5-5 model owners,
   ~1–2 days. First mutating-adjacent step (VRAM pinning).
4. **C4 ProgramFlip + fence** — KMD lane, ~0.5–1 day + approval
   stage design (exact EVO writes enumerated before any run).
5. **C5 cleanup** — ~0.5 day, opportunistic.

Critical path C1→C2→C3→C4 ≈ **3–5 lane-days** to a first
completable flip (offline-verified). Anything claiming flip
completion before C4 is necessarily synthetic or guessed and
must not ship.

## 6. Rollback

Per-commit revert (each seat is additive and independently
revertible; C4 revert restores today's honest-stall behavior).
Runtime rollback at any point: adapter disable → BasicDisplay
(proven recovery, used in every abort so far). Image rollback:
reinstall the snapshot-staged previous package (see
FIRST_VM_RUN_PROPOSAL Decision summary step 6).

## 7. Offline coverage to add per commit

Cross-model sequence tests (submit→proven→complete ordering,
wrong-head refusal, equal-ts duplicate shed) in
`gate5_cross_model`-style suites; source-needle pins for new
seats (signature + permit dominance); `check_driverentry_frames`
run per commit (≤1024 hard, ≤768 target for new seats);
synthetic-events audit must stay at the allowlisted display-only
site plus hardware-sourced vblank (`types=[3]`). Permit dominance
for the new DDI seats is proven by the `gate5_review` pins
(`stageb_c1`/`stageb_c2`), NOT by the gate-isolation audit: that
audit's scope is the EVO bring-up path in `ampere.rs` (selector
dominance + candidate-selector isolation; verified PASS unchanged
on this stack, `gate4a_present=false`, 0 violations) and it
deliberately does not scan dxgk.rs chain seats, which program no
EVO state. Extending it to the DDI seats was considered and is
hereby retracted; the shrink-only baseline stays EVO-path-only.

## 8. C3 seat contract (S2 registration; with G5-5)

Per-buffer order, PASSIVE_LEVEL under `state_lock`, permit =
`consult_gate6(StaticScanout)` for steps 1–3 (6a) and chain
bookkeeping after:

1. **MUTATING allocator** — VRAM alloc+pin via the segment
   planner (approval-gated stage description).
2. **MUTATING GMMU map** — plan via core `back_scanout_surface`,
   kernel writes page-table entries.
3. **MUTATING ctxdma bind** — RM class `NV01_CONTEXT_DMA`
   (cl0002.h:42, `0x02`), alloc params 32 B, bind via
   `NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`, ctrl0002.h:147;
   params `{hChannel}`, 4 B). Unbind exists (`0x20103`) but
   open nvkms never sends it — teardown is bare ctxdma free.
4. **Chain register (non-mutating)** — core plans the backing via
   `plan_registration_backing(alloc, phys_base, backing_va)`
   (G5-5), then `register_buffer(state, idx, backing)` seat
   (existing kernel API, codes 0/1/2; core rejects behind 2:
   BadBuffer, BufferNotRegistered, BufferInUse, NullAddress,
   AddressMismatch, BadPitch, layout rejects).
5. **`note_buffer_resident(state, idx, true)` only after**
   map+ctxdma are live (existing API, codes 0/1/2; both now
   `publish()` so the ISR proof snapshot refreshes at steps 4/5).
6. **Session mirror** via `ScanoutPresenter` (G6-13 facade) where
   the executor already drives through it.

Allocator seat location: new gate-5 executor function in
`gsp_session/ampere.rs` (called from the future
`ampere_gate5_dispatch` executor path under the same
`G5MutationPermit`/`consult_gate6` dominance as the S1 arm seat
— never from a DDI directly). Registration format contract:
only `B8G8R8A8` backings register until allocation-desc format
decode lands; submit seat matches by exact `gpu_va` via
`registered_buffer_at` (resident slots only) and passes that
format to `note_flip`. Steps 1–3 stay approval-gated and
unexecuted until the user-approved stage description exists.

Snapshot interplay (S1b vs S2): the S1a arm seat (C1) arms and
records running state at every successful CommitVidPn, but the
S1b notifier snapshot is **not seated yet** — it waits on the
OQ-W1 offset pin (docs note in progress; do not implement S1b
until pinned). Registration (steps 4–5) publishes so the ISR
proof snapshot refreshes with the new buffer set. S1 arm/snapshot
may precede or follow registration; submits complete only with
both live. Before any valid snapshot the chain proof is
fail-closed (`!notifier_valid` sheds; no flip queued means
`proof_address` falls back to tracked only with an empty queue).
`note_source_address` stays bookkeeping-only (proof = flip-chain
head, A2). Mode flush (S6) supersedes deterministically (A7);
registration survives flush/confirm.

Teardown/rollback (reverse, every path; drains first — Stop/TDR/
flush seats settle tokens exactly once, stop terminal):
`note_buffer_resident(false)` → unregister (core refuses
BufferInUse in-flight/on-screen) → ctxdma free → GMMU unmap →
unpin/free. Failed-start: same reverse for completed steps
(gate-5 rollback 7/9 after channel teardown 5; session never
frees). Surprise removal: bookkeeping-only unregister; physical
frees deferred to RemoveDevice. Error codes stay 0/1/2 on chain
seats (no new codes without agreement). Klog: no new tags
initially — reuse existing flip/vblank records + counters
(HwVblank/FlipTokI/FlipTokR/DpcRuns already emitted by
`vblank_chain`); a `KdRegBuf`-style record only if the C3
executor seat needs registration evidence the counters cannot
show, via the klog generator + budget check at that time.

## 9. Refusal points (G5-7 WDK verdicts landed)

Which DDIs may refuse, where, per public docs [D] as audited in
`ACTIVATION_FAILURE_AUDIT.md` B1–B9. **The B1/B2 fail-closed
CommitVidPn form (commit `5b196c9`) is HELD out of all image
candidates** until G5-7 cites CommitVidPn failure semantics from
WDK: a refused first commit may stop the adapter (the liverun1
DisplayDetectControl-refusal failure class), so "honest refusal"
there is not assumed harmless. The Stage B branch tip carries the
**variant instead**: arm only when gate 6a allows, SUCCESS without
arming on deny. Choice between the two forms is the orchestrator's
after the G5-7 report; both are preserved in stack history.

| DDI / seat | Documented refusal surface [D] | Stage B behavior (variant, current tip) |
|---|---|---|
| `DxgkDdiCommitVidPn` arm seat | SUCCESS or `STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY` (0xC01E0300) | **Never refuses.** Deny/non-head-0 → SUCCESS, no arm. (B1/B2 refusal form held in `5b196c9`.) |
| `DxgkDdiSetVidPnSourceAddress` submit seat | SUCCESS or appropriate NTSTATUS | Submit-or-fail **inside the fully-ready predicate** (6b Allow + armed + running + completion-ready + C3-registered + C4 ProgramFlip-ready): miss/reject → `INVALID_PARAMETER`, busy (queue-full unreachable) → `INSUFFICIENT_RESOURCES` (retryable resource status: busy = token slot unavailable this frame). Predicate incomplete: latch-only SUCCESS (G5-7 F-b ruling: no documented "not ready" status exists for this DDI; explicitly a known hang, never a live-run configuration). |
| `DxgkDdiPresent` | documented flag refusals (landed) | Unchanged honest flag refusals before any bookkeeping (B9 ordering). |
| `DxgkDdiPresentToHwQueue` | `NOT_SUPPORTED` acceptable (landed G6-8) | Unchanged until executor exists. |
| ControlInterrupt / GetScanLine / QueryCurrentFence | no new refusal surface added | Unchanged by Stage B seats. |

Rationale recorded for the choice: refusal risk is
asymmetric — a per-flip address refusal (B5) fails one present
path where dxgkrnl can retry on the next frame, while a
first-commit refusal can prevent the adapter from lighting at
all. Until G5-7's WDK citations settle CommitVidPn failure
semantics, the safe default is refuse-at-flip, never at commit.
G5-7 has since ruled both questions (CommitVidPn refusal =
stop-class, keep B1/B2 out; SetVidPnSourceAddress readiness
refusal = undocumented, keep latch-only SUCCESS). Durable
invariant: C2's inertness does **not** depend on S1b staying
unseated — `program_flip_ready` (C4 guard, default false, sole
future writer the C4 seat) is a predicate conjunct, so S1b alone
can never enable queuing flips hardware cannot complete. C2
stays inert until C3 registration, S1b snapshot, and C4
ProgramFlip are all seated.

Follow-up proposal (with the C4 seat): a true host state test for
the readiness lifecycle is blocked today (kernel cdylib vs std
harness, E0152 duplicate lang item); the landed evidence is the
lifecycle source pin + mutation proof. That evidence is
`[A]` + pins, explicitly NOT a behavioral `[V]` — the reset's
execution is proven only when the core test seam exists, and no
live-run image is claimed before then. When the C4 seat gives
`note_program_flip_ready` its first caller, consider moving the
readiness flags into a small core-owned struct so the
set/clear/reset lifecycle gets a real core state test.

## 10. S1b snapshot seat + S2 registration executor — offline design scope

Design only. No code in this section mutates hardware; the
mutating C3 steps 1–3 remain approval-gated per stage (section 8)
and C4 is untouched. Implementation order awaits orchestrator
confirmation.

### S1b sampler seat (non-mutating; reads only)

- **What:** sample the core-channel UPDATE completion record and
  feed `note_notifier_snapshot(C67dCore, words, valid)` per the
  OQ-W1 pin (`docs/OQ_W1_NOTIFIER_SNAPSHOT.md`): VA =
  `core_sync.start + core_record * 16` via the BAR1 aperture,
  4 volatile 32-bit reads, `valid` only when the ctxdma is bound,
  `SET_CONTEXT_DMA_NOTIFIER`/`SET_NOTIFIER_CONTROL` are programmed,
  and the words decode sanely (status enum + nvkms-sync timestamp
  rule); otherwise `valid=false` (fail-closed, today's default).
- **Where:** (a) inside the C1 arm block in
  `dxgk_ddi_commit_vid_pn` after `set_head_running`, same SUCCESS +
  6a dominance; (b) refreshed by the C3 executor after steps 2–3
  complete (bind/program live). IRQL PASSIVE under `state_lock`.
- **Open wiring question:** the sampler needs the executor's
  stored slot coordinates (handle-map `core_sync`/`core_record`)
  and a path from `ampere.rs` executor context to
  `WddmAdapterContext.vblank_chain`. Options: executor fn takes
  `&mut WddmAdapterContext` explicitly, or the session stores a
  ctx pointer set at StartDevice. Decide at C3 adoption; either
  way the seat stays read-only and permit-dominated.
- **Tests to add with the seat:** source pin (sampler inside 6a
  branch, `valid` computed from decode, no write calls in slice);
  cross-model sequence test (snapshot Finished + armed + running
  admits proof; invalid snapshot sheds `NotifierIncomplete`).

### S2 registration executor (steps per section 8 contract)

- **Where:** new executor function in
  `gsp_session/ampere.rs`, called only from the future
  `ampere_gate5_dispatch` executor path — never from a DDI.
  Permit: `consult_gate6(StaticScanout)` Allow required before
  step 1; chain bookkeeping (steps 4–5) after.
- **Order (per buffer):** (1) alloc+pin via segment planner;
  (2) GMMU map (core plan, kernel PT writes); (3) ctxdma bind
  (`NV01_CONTEXT_DMA`, `0x20102`); (4) `register_buffer`;
  (5) `note_buffer_resident(true)`, then
  `note_registration_ready(true)` (merely enables the submit
  predicate's registration conjunct — allocation-exact lookup in
  C2 still gates every submit). Rollback/teardown exactly per
  section 8.3 (reverse; failed-start after channel teardown 5;
  surprise bookkeeping-only).
- **Open items for C3 adoption:** exact segment-planner call
  shape (`PhysicalMemory::alloc` per G5-5 section 8.1), PT-write
  seat naming, handle-map source for `core_record`, executor→ctx
  access path (shared with S1b above), and whether any
  registration evidence beyond existing counters is needed
  (`KdRegBuf` deferred; no new tags assumed).
- **Commit shape when approved (each ≤50 lines, own stage
  approval for mutating steps):** S1b sampler seat + pins;
  S2-executor skeleton (steps 4–5 calls behind existing APIs,
  steps 1–3 stubbed deny) + pin; then each mutating step as its
  own approved stage description. C4 (ProgramFlip consumption +
  `note_program_flip_ready(true)`) remains a separate later seat
  and its own approval — nothing here enables it.

### 10.1 Access-path resolution (executor → ctx/BAR1)

Resolved from the current tree (2026-12-11):

- **Ownership direction today:** `WddmAdapterContext` owns
  `*mut GspRuntimeSession` + `vblank_chain` state + `bar0_map` +
  `bar1_pa`/`bar1_size`. `GspRuntimeSession` has **no** ctx
  back-pointer (DMA allocations + RM handles only). Adding one
  was rejected: lifetime/teardown-order risk for zero benefit.
- **Chosen path (no new global state):** the future S2 executor
  is a free function in `ampere.rs` taking explicit parameters —
  `&mut MappedBar0` (existing `ampere_*` calling convention) plus
  `&mut VblankChainState`/`&mut WddmAdapterContext` threaded from
  the future dxgk-side dispatch seat, which holds the ctx and
  `state_lock`. The S1b sampler needs no executor path at all in
  its CommitVidPn form (ctx already in hand there); the executor
  refresh form reuses the same explicit-parameter path.
- **Lock order:** `state_lock` stays outermost (caller-held at
  every DDI seat today). The S2 executor is called **without**
  `state_lock` held (PASSIVE, per IRQL bullet) and introduces no
  new locks; only its brief chain-bookkeeping calls take
  `state_lock`, following existing seat discipline. No lock
  inversion surface is added.
- **IRQL:** the S1b sampler runs at **DISPATCH_LEVEL under
  `state_lock`** (its only call site is inside the C1 arm block,
  which holds the lock via `KeAcquireSpinLockRaiseToDpc`):
  `MmMapIoSpaceEx`/`MmUnmapIoSpace` are documented legal at
  ≤DISPATCH, and the bounded work (16 B map, four reads, one
  unmap, no waits) justifies the hold; sampler and IRQL docs say
  so explicitly (recheck F1). The future S2 executor stays
  **PASSIVE_LEVEL and is NOT called under the lock** — only its
  brief chain-bookkeeping calls take `state_lock`. The ISR/DIRQL
  path never samples; snapshots refresh only at commit and
  executor points.
- **BAR1 read path:** no persistent BAR1 mapping type exists;
  the precedent is on-demand `MmMapIoSpaceEx` page mapping
  (`pci.rs`, `hw_exec.rs`). The sampler therefore maps the 16 B
  record on demand at the executor-resolved physical address,
  reads 4 volatile dwords, unmaps — bounded, no writes through
  the mapping. The executor (C3 step 2, which creates the GMMU
  mapping) resolves and stores the record PA; the sampler does
  no aperture arithmetic of its own. (If C3 later keeps a
  persistent aperture mapping, the sampler can switch to it as a
  simplification — recorded, not assumed.)
- **Sole-writer discipline (recheck F6):** the three readiness/
  binding setters are `pub(crate)` with zero call sites today;
  the pin checks `dxgk.rs`/`ampere.rs`. When the S2 executor
  lands, extend the sole-writer pin to all kernel-wddm files or
  privatize the setters into the C3 module.
- **F4b status:** rebinding invalidation (invalidate valid/words
  on ANY `note_notifier_binding` change, not only unbind) landed
  in the S1b stack with pin + mutant proof, ahead of the S2
  skeleton. Remaining S2 obligation: the executor must call
  `sample_notifier_snapshot` after every bind before
  `note_registration_ready(true)` — ordering pin lands with the
  skeleton's first real steps. Evidence label for the F4b commit
  is `[A]` + pins (not behavioral `[V]`) until the core state-test
  seam exists. Two recorded residuals: (a) a same-PA rebind is
  invisible to the setter — the executor obligation above is the
  mitigation; (b) a bounded concurrent-ISR window: a DIRQL reader
  holding the previously published valid snapshot can admit ONE
  old retrace before the seqlock write lands (no false flip
  completion — DPC replay sheds/diverges against the invalid
  words; at worst a spurious CRTC_VSYNC notify). A binding
  generation/epoch checked in `isr_admit` (or quiesce/drain) is a
  **required follow-up before C3/C4 are enabled on any live
  image**, tracked in the S2 pin list; not implemented now.

### 10.2 S2 skeleton design (Step 2, awaiting C3 core + ping)

Design only; no code until the orchestrator pings after G5-5's
amended C3 core lands. Shape:

- **Seat:** `ampere_s2_register_scanout` executor function in
  `gsp_session/ampere.rs`, explicit-parameter form (s10.1):
  `(session, state: &mut VblankChainState, bar0: &mut MappedBar0,
  request) -> u64` with seat codes 0 ok / 1 no-chain / 2 deny-or-
  reject (mirrors the chain-seat discipline; RM statuses from
  real steps collapse to 2 at this boundary, detail kept in
  session-side logs/counters only).
- **Dominance:** first statement consults
  `consult_gate6(StaticScanout)`; deny returns 2 before anything
  else. PASSIVE_LEVEL, called WITHOUT `state_lock` held;
  chain-bookkeeping calls (steps 4–5, binding setter, sampler
  publish) acquire it briefly per call.
- **Skeleton behavior (first landing):** steps 1–3 are
  fail-closed deny stubs returning 2 (nothing reachable writes
  PTEs, ctxdma, or GPU state under any selector); steps 4–5
  exist as non-mutating shells — input validation via core
  planning APIs only, **no** `register_buffer`/
  `note_buffer_resident` calls yet. Pins assert the skeleton
  body contains no RM-control, PT-write, or BAR-write call
  needles and that the consult dominates the stub returns
  (exact-header slice pin, house style).
- **Real steps thereafter:** one commit + per-stage explicit
  approval each, in section 8 order (alloc/pin → GMMU map →
  ctxdma bind → register → resident → binding+sampler refresh →
  registration-ready), each with its own pin set and rollback
  path exercised in the same commit. Teardown mirrors section
  8.3 through existing stop/TDR seats (readiness already cleared
  there, including the sampler binding).

### S3 adoption landing notes (wt/kmd-s3adopt)

- Kernel off legacy path: `note_flip` now calls
  `submit_with_head` only; the wired pin asserts zero
  `.submit(` calls in kernel-wddm (both-direction mutants).
- **Open item (Orch A ruling):** core legacy `Accepted` staging
  stays on main for the presenter until presenter ack adoption
  (G5-5 follow-up); its removal is a separate later core commit
  with its own review. The adoption stack lands complete only
  (C4 + G5-2 push/ack + S2) after reviews + Windows gate.
- **Redundancy check on presenter-CP main (`4bc558c8`):** none
  of A1/A2 becomes redundant — presenter adoption is core-model
  side (facade ack), kernel seats still own submit/program/
  sampler/ack plumbing. The `_into` API/ipins from G5-5's tip
  are already in this tree's lineage (main + cherry-picks
  unified by the rebase; flip_chain tests 38 incl. presenter).
  Kernel uses `submit_with_head` only (zero `.submit(` calls,
  both-direction pinned); legacy staging remains solely for
  any remaining core/sim callers until G5-5's removal commit.

### S2 step-1 rulings (Orch A, pre-coding)

- **Segment kind:** derive CPU-visible aperture from runtime
  BAR1 size/layout via the `VRAM_VASPACE_MODEL` planner (reuse,
  cite WDK segment flags + open-source BAR1 behaviour); step-1
  correct + unit-tested for BOTH small-BAR and ReBAR configs.
  Where visibility is UNVERIFIED, fail-closed default: surface
  placed via the CE-DMA path, no CPU-visible reliance `[A]`;
  no BAR1 WC present-blit assumed until `PRESENT_BLIT_MODEL`
  gate says so.
- **Usable FB base:** planner base = RM-reported FB size minus
  explicitly reserved ranges (VGA, WPR/GFW, INST_VRAM, display
  instance carve), each with an open-source citation; use the
  G5-5 reserve API if it exists (asked 2026-12-12). If a reserve
  cannot be derived from reported values/open sources, step-1
  **refuses** (typed error + klog line), never a guessed
  constant. Whole-FB is never fed to the planner.
- **Locks (step-1 only, confirmed):** lock-held consult +
  bounded pure planner mutation under the same lock at
  PASSIVE_LEVEL with entry assert; bound explicit and pinned
  by test (max iterations/ranges); no waits/blocking allocs
  under the lock; `blocking_baseline.json` must not grow.
  Steps 2–3 keep the brief-lock executor treatment (§10.1) —
  recorded divergence, temporary by design.
- **Undo ladder:** downstream failure after step-1 success
  frees the tile via the step-1 undo path (never `try_evict`
  on pinned); failure-at-every-step property test in gate-5
  rollback style; unwind count rides the existing `CommitVP`
  record `b` field (same site, zero growth).
