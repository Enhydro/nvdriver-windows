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

## 11. Program-ahead lifecycle (co-authored with GLM C4 lane)

**Problem (G5-7):** the chain emits `ProgramFlip` and
`Complete{Flipped}` for the same token in the same proven-vblank
batch (`flip_chain_model.rs:823` + `:831`), yet the notifier
proof that admitted the retrace proves an UPDATE that must
already have been programmed. As designed, the first flip is
never programmed before its "completion", later flips program a
frame late, and a refused program still retires `Flipped`
(fence published with no EVO write). The C4 seat's drain-side
consumption (GLM design §2) inherits the inversion. Resolution:

### 11.1 Program-ahead rule

- **P-HEAD:** a token is programmed exactly once, when it
  **becomes head**: at submit time if the queue was empty (S3
  seat), or when the previous head completes (S4 drain seat
  programs the next head immediately, before the next retrace
  proof). The completing token is never the one programmed in
  its own completion batch.
- **Seat consumption:** one routine,
  `flip_program::on_program_flip` (GLM C4 module), called from
  both sites with the token's (buffer, address, segment, pitch,
  format). Internally: consult (Allow only) → re-arm hook (§11.4)
  → encode → push (executor). No polling; completion evidence
  remains the next hardware retrace + notifier proof.
- **Chain-side proposal to Pi-K2 (CP):** CP-1 `submit` also
  returns whether the token became head; CP-2 drain-batch
  `ProgramFlip` semantics become "program the NEXT head"
  (emitted only when a next head exists at completion);
  CP-3 (optional, Pi-K2's choice): chain tracks per-token
  programmed state and defers `Complete{Flipped}` until a
  kernel program-ack. Recommendation: CP-1+CP-2 minimal;
  CP-3 only if Pi-K2 prefers chain-side gating.
  **Pi-K2 verdict (cd15484 + seam): CP-1/CP-2/CP-3 all ACCEPTED**
  — `submit` returns `FlipSubmitOutcome{token, became_head}`;
  drain `ProgramFlip` = next head only; per-token
  `ProgramState{NotProgrammed,PendingAck,Accepted,Refused}`
  with `note_program_accepted`/`note_program_refused` (refusal
  retires `Complete{ProgramRefused}`, never Flipped);
  fail-closed unknown-pending default implemented. Kernel
  adoption follows the seam tip same-stack (became_head plumbing
  at S3, drain refused-kind handling, sampler-after-push).
  Pi-K2 final verdict aligns to G5-5's additive shapes
  (`submit_with_head` wrapper, synchronous refusal batch,
  Cancelled kind; fail-closed unknown-pending in `cd15484`);
  same-token Accepted→Refused is out of scope (refusal is a
  program-time instead-of-acceptance outcome; post-Accepted
  failures are proof-shed/TDR, never Flipped) — G5-7 CONFIRMED
  this intent (later-flip refusal; Accepted-at-drain =>
  FailedHonest, never Flipped; no Accepted→Refused edge), and
  ACCEPTed CP-1/CP-2/CP-3 as specified + `cd15484` recheck PASS.

### 11.2 Readiness bootstrap (breaks the circularity)

`program_flip_ready` today is settable only by the C4 seat after
a program, while the C2 submit predicate requires it before
submit. Resolution: the ready conjunct applies **only to
non-head submits**; the head path bypasses it for the first
program and sets it (G5-7 condition 4 — the landed exact-conjunct
`stageb_c2` pin and the no-call-site readiness pin are updated
in the S3 commit that restructures the predicate, not before):

- **Submit algorithm (CP-1 queue-first, single `state_lock`
  hold):** consult Allow → registration lookup hit →
  `submit_with_head` queues the token (error ⇒ mapped return,
  **nothing programmed** — the push-ok/queue-fail ordering
  hazard cannot exist under queue-first) → `became_head`?
  program-ahead (`on_program_flip`: re-arm → encode → push;
  success ⇒ `note_program_accepted` + set
  `program_flip_ready=true` (sole writer, inside Allow branch,
  **after push — never after encode alone**; encode-only
  readiness is the false-ready bug and is dropped as an
  alternative); refusal ⇒ `note_program_refused` synchronous
  batch consumption (§11.3), mapped error returned) → sampler
  refresh (§11.4). Non-head (`became_head=false`): token
  already queued by `submit_with_head`; requires ready=true
  (invariant: a queued head exists only if its program was
  accepted, which sets ready — defensive violation ⇒ staged
  cancel of the just-queued token + `INSUFFICIENT_RESOURCES`).
  Enumeration source of truth remains the core
  `FlipChainError` set in `flip_chain_model.rs` (submit errors
  map per B5; the S3 pin asserts the mapping covers every
  variant so plan and enum cannot drift).
- **Non-head submits** require ready=true already (set by the
  current head's program); after stop/TDR clears readiness, the
  next head submit re-runs the bootstrap path above.
- **Failure rows (queue-first):** submit error ⇒ nothing
  queued, nothing programmed, mapped error returned (queue-full
  reachable here for non-head submits → `INSUFFICIENT_RESOURCES`
  per B5 mapping). Became-head push refusal ⇒
  `note_program_refused` synchronous batch (Cancelled, never
  Flipped), mapped error returned; ready unchanged. Push ok ⇒
  ack cannot fail for the just-queued head in PendingAck under
  the same hold (duplicate/non-head ack is impossible by
  construction; defensive WrongState ⇒ treat as refusal path).
  **S3 pin obligation:** exact-header slice pin asserting
  program call gated on `became_head` outcome + error-mapping
  needles per variant; mutants: program-on-non-head, drop
  submit-error mapping, drop became_head gate ⇒ each RED.
- **Provisional until CP-2:** the drain-batch `ProgramFlip`
  consumption shape (single drain call site in GLM's skeleton)
  is provisional until Pi-K2's CP-2 semantics land (condition
  7); §11.2/§11.3 text describes the target contract, and no
  S3/S4 code is written before CP-2.

### 11.3 Refusal path (no `Flipped` without a successful program)

Primary mechanism is CP-3 ack gating (Pi-K2 approval + chain
test/pin that `Complete{Flipped}` cannot fire without
ProgramAccepted, exactly-once, gate6b/fuzz green — G5-7
condition 3); the kernel mechanisms below remain as
belt-and-braces under the ack.

- **At submit-ahead (CP-1 queue-first):** program refusal ⇒
  `note_program_refused` removes the just-queued token
  synchronously (Complete{Cancelled} batch consumed at the seat)
  ⇒ no `Flipped` retirement can exist. Error mapping per B5
  (`INVALID_PARAMETER` validation / `INSUFFICIENT_RESOURCES`
  push-unavailable).
- **At drain-next:** the next head is already queued when its
  program is refused ⇒ kernel calls chain
  `note_program_refused(token, ts_ns)` (G5-5 CP implementation;
  legal ONLY from Unprogrammed/PendingAck — from Accepted it
  returns WrongState with no state change and no terminal
  outcome, per G5-7 CONFIRM; Accepted-at-drain retires
  FailedHonest, never Flipped) and consumes the returned batch
  synchronously (Complete{Cancelled} + terminal settles +
  next-head ProgramFlip) through existing emit/fence paths;
  the token retires `Cancelled`, never `Flipped`. Kernel
  staged-cancel (`cancel_flip`) remains only for caller-cancel
  paths, not program refusal. CP-3 ack gating is the primary
  guarantee; this refusal path is the enforcement.
- **Program succeeds, UPDATE never lands:** token stays queued,
  proofs shed (`NotifierIncomplete`/`StaleNotifier`) until
  TDR/stop drains settle it as cancellation — fail-closed,
  already the landed behavior for unproven tokens.

### 11.4 Notifier re-arm ownership

**G5-7 rulings:** [`G5_7_DESIGN_RULINGS.md`](G5_7_DESIGN_RULINGS.md)
resolves the refresh/IRQL/PRESENT_COUNT/generation questions and lists
the required text changes in this plan. **[A]**

Single owner (Orch A ruling): the **kernel publish/ack path** —
the point where `ProgramFlip` is accepted for the head — calls
`note_notifier_rearmed()` exactly once, NOT the C4 encoder and
NOT S2. Sequence: **re-arm → publisher Core/Window appends →
adjacent PUTs → bounded GET sampling → decode both FINISHED →
ack** (G5-2 publish/ack model). Guarded by the `ProofReadiness`
single source + epoch-aware ring check; never in ISR/DPC at
>= DISPATCH unless the seat's IRQL doc says so (publish/ack
seat doc: <= DISPATCH under `state_lock`). Source pin: exactly
one re-arm call site in kernel-wddm (flips 0 -> 1 at the wiring
commit, which lands after the push seat is on the stack).
**Sampler-after-push (IRQL restructure):** the on-demand BAR1
map must never run under `state_lock` at DISPATCH in the new
lifecycle (the landed sampler's ≤DISPATCH justification covered
only the CommitVidPn refresh, not post-push sampling in drain).
Primary design — **pre-mapped record:** the C3 executor maps
the 4 KiB record page once at bind time (PASSIVE, step 3) and
publishes the mapped kernel VA in the binding; sampler reads
then are plain volatile reads, DISPATCH-safe inline at both
submit-ahead and drain-next (no map/unmap under the lock, ever;
unmap only at PASSIVE rebind/stop points). **Mapping lifetime
(G5-7 condition 1):** the 4 KiB map covers the 16 B record;
unmap happens only after readiness is cleared under the lock
and drain is quiesced (all sampler sites are lock-held, so no
reader can reach the VA after unmap); the binding carries a
generation incremented on every bind/unbind, checked at the
sample site (closes the same-PA rebind residual).
**Ordering (condition 3):** re-arm → UPDATE kick (push) →
sampler → ack, all in the same seat sequence; sampler reads
and notifier_valid/words semantics pinned at landing with the
four audits covering the mapped-read path. Binding epoch
(Pi-K2 seam): `note_notifier_bound()` bumps epoch on bind and
same-PA rebind, `note_notifier_unbound()` clears to 0 — the
kernel sample site checks `binding_is_current` before
publishing a valid snapshot (epoch mismatch ⇒ valid=false),
and DPC replay rejects entries captured under an older epoch. The deferred-sample
fallback remains the rejected alternative. Invariant:
`program_flip_ready` cannot be true before the mapped binding
exists (C3 completes map+bind before C4 readiness), so
drain-next always has the inline path — no deferral window, no
static-desktop wedge. Fallback if pre-mapping is rejected in
review: submit-ahead unlock→sample(PASSIVE)→reacquire publish;
drain-next marks stale-invalid + defers to a **guaranteed**
PASSIVE sample (queued work item, not next-submit-dependent),
recovery bound = one work-item latency, proofs shed
fail-closed in the window. IRQL table row: sampler reads =
any IRQL on mapped VA (volatile, bounded 4); on-demand
map/unmap = PASSIVE only, outside `state_lock` (CommitVidPn
refresh path, pre-C3). Pins at S3/C4 landing:
`MmMapIoSpaceEx` absent from every lock-held slice; mapped-VA
read path contains no map call; all four audits cover the
sampler path with bounded hold. Re-arm + epoch reset land in
the same Pi-K2 core commit (condition 6).
Skeleton impact: none today (deny-stubbed; no UPDATE exists to
precede). This section supersedes the drain-consume assumption
in GLM C4 design §2; S3/S4 code waits for this section's review.

### 11.5 Executor IRQL split (proposed resolution, pending G5-7 ruling)

The flip push needs no waiting by design (EVO method stream: two
PUT writes published without polling between them; completion is
proven later by the notifier at vblank), so the executors split
by wait profile, not by lane:

| Executor | IRQL | Context | Operations |
|---|---|---|---|
| Flip push (per-flip) | ≤ DISPATCH_LEVEL, non-waiting, under `state_lock` | `on_program_flip` from submit-ahead (S3) + drain-next (DPC) | push-buffer dword writes, Core PUT write, Window PUT write, at most bounded GET reads (documented bound, no stall loops beyond it), no pageable code/data, no allocation, no waits |
| Slow executor (channel alloc, modeset core push, timeout polling) | PASSIVE_LEVEL only, NOT under `state_lock` | S2 ampere executor steps 1–3, modeset paths | RM RPCs, allocations, polling waits (G5-2 design) |
| Sampler refresh (post-push) | mapped-VA volatile reads any IRQL (no map under lock); on-demand map/unmap PASSIVE only outside `state_lock`; publish ≤DISPATCH brief | submit-ahead + drain-next inline on mapped VA (§11.4 primary); CommitVidPn on-demand pre-C3 | 4 volatile reads, decode validity, publish (§11.4) |

Consequences: push refusal is **synchronous** — the flip-push
executor returns ProgramAccepted/ProgramRefused to the chain
before `Complete{Flipped}` may fire (Pi-K2 CP-3 ack gating
adopted as the primary mechanism; kernel cancel-on-refusal
(§11.3) remains as belt-and-braces for drain-next). This avoids
async deferral entirely and keeps §11.2 bootstrap ordering
intact (ready set on synchronous push success). If any reviewer
holds that the PUT/GET path must wait (e.g. GET must be polled
before the second PUT), cite the open source in review;
otherwise G5-2/GLM align interfaces to this split.

**Non-waiting audit coverage (condition 1, at C4 landing):** the
executor must document its numeric GET-read bound (full ⇒ refuse,
never spin); the push path must contain no allocation, no
pageable access, no RM/GSP call, and no
`KeStallExecutionProcessor` — pinned by needle absence in the
seat slice; the blocking-calls, IRQL-docs, stack-frame, and
synthetic-events audits must all cover the new path (new sites
classified, baselines shrink-only). `state_lock` hold time stays
bounded by the same bounded-work argument as the sampler.

### 11.6 S3/S4 adoption notes (call-site plan only, no code yet)

When CP-2 (G5-5) + seam (Pi-K2) tips land, adoption is a
same-day fold of small kernel commits:

- **S3 submit seat:** `note_flip` switches to
  `submit_with_head`; on `became_head` the seat calls
  `on_program_flip` (re-arm → encode → push), samples the mapped
  record, then `note_program_accepted`; push refusal →
  `note_program_refused` + synchronous batch consumption.
  Non-head path unchanged (ready-gated). The landed
  `stageb_c2` exact-conjunct pin is restructured in this commit
  (head/non-head split, condition 4) — never edited ahead.
  G5-5's pre-adoption pins (`no_kernel_cp_adoption_yet`,
  `no_kernel_submit_with_head_caller_yet`) invert in this same
  commit to assert the new kernel callers exist (and the legacy
  `submit()` bypass reliance is removed).
- **S4 drain-next:** drain `ProgramFlip` outcome (next-head
  semantics per CP-2) → `on_program_flip` → sampler → ack;
  refusal batch consumed at the seat. `Complete{Cancelled}`
  fence handling reuses landed rules; Accepted-at-drain
  `FailedHonest` needs no kernel change (existing drain kind
  routing — verify at adoption).
- **Epoch:** sampler checks `binding_is_current` before
  publishing validity (§11.4); bind/unbind sequencing owned by
  the C3 executor + `clear_readiness` (already clears binding
  state with readiness). No S3/S4 code before CP-2 lands.
- **Seam adoption conditions (G5-7 PASS on `6d6aeb6`):** kernel
  switches to the epoch-aware ring (`try_push/pop_with_binding`)
  and `ProofReadiness` as the single readiness source (existing
  kernel readiness bits become thin callers, not a parallel
  source); S1b bind/unbind calls pass through
  `note_notifier_bound/unbound`; sampler checks epoch currency
  at the sample site; ack after push. Legacy-stage note: while
  CP core is unadopted, legacy `submit()` stages Accepted
  (G5-5/Pi-K2 differential fix) so landed main behavior is
  bit-identical; the S3 adoption commit flips `note_flip` to
  `submit_with_head` and removes reliance on legacy staging,
  pinned by a no-`submit_with_head`-caller source assert until
  that commit.
- **Real steps thereafter:** one commit + per-stage explicit
  approval each, in section 8 order (alloc/pin → GMMU map →
  ctxdma bind → register → resident → binding+sampler refresh →
  registration-ready), each with its own pin set and rollback
  path exercised in the same commit. Teardown mirrors section
  8.3 through existing stop/TDR seats (readiness already cleared
  there, including the sampler binding), and must execute the
  proof-clear sequence before any same-VA reuse:
  `note_source_address(0)` + snapshot clear →
  `note_proof_cleared(invalidation, now_ns)` →
  `note_registration_ready(false)`, with the submit predicate
  rejecting tokens at/before the clear fence (section 8).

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
- **P2 scratch-alias precondition (G5-7 delta ticket, Orch A/B
  ruling — MUST hold at any C4 enabling commit):**
  `feed_flip_chain` iterates the vblank batch in
  `flip_batch_scratch` across `program_and_ack_head`; the refusal
  path (`consume_refusal_batch`/`note_program_refused_into`)
  writes its own `flip_refusal_scratch` field and must never
  borrow the feed scratch (shared-scratch mutant RED). Unreachable
  while the seat never returns `SEAT_OK`; becomes live exactly at
  C4 wiring. Any enabling commit must keep
  `stageb_scratch_no_alias_pinned` green and frames <= 1024 B.
  P3 hardening (closed before C4): the pin normalizes source
  (comments/strings stripped, whitespace removed) and checks
  whole-token negatives for direct references inside
  `consume_refusal_batch`'s body plus whole-file owner-site
  counts (feed `.0` borrows exactly feed/drain/flush sites,
  refusal `.0` exactly the consume site), so alias spellings
  (`addr_of_mut!((*state).field)`, casts, needle-smuggling
  comments, out-of-body helper returns) go RED; fields are
  type-distinct newtypes (`FlipBatchScratch`/
  `FlipRefusalScratch`). Scope is exactly those checks — no
  broader guarantee is claimed. The pin is `[V]` source-text
  evidence (E0152 blocks kernel lib tests on host); a
  behavioral/runtime kernel test replaces it when E0152
  unblocks. FINAL DISPOSITION (Orch A): text pin = best-effort
  static guard; residual evasion by accessor-split helpers is
  a KNOWN LIMIT; authoritative closure = runtime/behavioral
  pin when E0152 is unblocked or a compile-time-distinct
  scratch type. Enabling-commit checklist: the reviewer
  re-checks the scratch owner sites by hand at C4 wiring
  (decl/init/feed/drain/flush/consume).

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
- **Step-1 implementation (reserve API on main `c5c8e246`):**
  planner created once in the session from reported values
  only (`static_info.fb_length`, runtime `bar1_size` from the
  validated PCI resources — segment derivation correct for
  small-BAR and ReBAR via the planner); cited reserves =
  InstVram `[0x0200_0000, +0x1_0000)` (OGKM
  `g_disp_inst_mem_nvoc.h` origin per core `ReserveKind` doc;
  same consts as `ampere_display_instance_memory_setup`) +
  Vga at FB end per-arch (Ampere: `PRAMIN_SIZE` envelope over
  both `compute_layout` branches; Blackwell:
  `GH100_VGA_WORKSPACE_SIZE`). WPR/GFW/display-carve ranges
  are ACR-reported and not yet parsed by the session: they
  stay caller-supplied (documented seam), never guessed.
  Bind arch comes from the session-detected `ArchFamily`
  (Ampere->Ampere, Blackwell1/2->Blackwell, else refuse);
  placement is VramInvisible-first with no CPU write assumed
  (CE-DMA present path). Failure at any step refuses with no
  slot stored; bind failure frees the tile; downstream
  failure runs the undo ladder (`PhysicalMemory::free`).
- **P1 enabling gate (G5-7/Hardening/Orch A fold-in):** step-1
  refuses (typed code 2 + CommitVP `c`-field counter, existing
  klog site) unless the caller attests its reserve list
  complete for {WPR, GFW, display carve}; caller ranges are
  sourced from GSP boot results by display bring-up — never
  guessed. Caller reserves are session-held (applied once at
  planner creation, matched exactly per request); per-slot
  undo frees only the slot tile (unwind counted only when the
  free succeeds). Enabling checklist: caller
  sources WPR/GFW/carve ranges from GSP boot results; a
  behavioral failure-at-every-step property test replaces
  the static pins before enabling (E0152 today). Reserve
  application/release moves to pure core functions
  (`apply_reserve_set`/`release_reserve_set`, G5-5) with host
  behavioral property tests (overlap/duplicate/out-of-range/
  zero-size and failure-at-every-step rollback leaving the
  planner byte-identical); kernel glue is pinned on normalized
  source (cited+caller sets applied at creation; core rollback
  on failure). Multi-slot semantics, precisely: caller ranges
  are session-global, applied once at planner creation from
  the first complete request; every later request must match
  the live set exactly (count + specs) or refuse counted.
  Ranges outside FB, overlapping each other or INST_VRAM/VGA,
  duplicates and zero sizes all refuse via core rollback at
  creation — nothing trusted blindly beyond the attestation
  contract itself. Residuals
  tracked for enabling (Reviewer-3 R2/R4): sampler-skip
  observability (unmapped now publishes invalid, distinguishing
  unmapped from unfinished; a dedicated skip counter joins the
  enabling klog design — CommitVP a/b/c/d allocated); the
  flip_refused counter mixes ack-failures with feed refusals
  (distinct ack-fail counter at enabling klog design).
  Enabling-commit checklist (no code yet, Reviewer-3):
  F-A4 TDR residency invalidation for registered slots;
  F-A8 non-head guard uses full ready_to_program predicate +
  cancel_flip result handling; F-A9 program_flip_ready(true)
  setter-after-push in the C4 Allow branch (sole-writer pin
  flips 0->1 callers); F-A12 submit-seat source/segment/format
  identity match (reject source!=0); push/ack seam: verdicts
  beyond OK/NotPublished (PutUncertain/HoldForQuiescence)
  retain PendingAck — program_and_ack_head gains a Hold
  branch before consuming G5-2 receipt classifications;
  P2-arena (G5-7 integrated): UnmapGmmu undo must be
  plan-scoped (clear only the failed slot's leaf PTEs via core
  clear_gmmu_map — landed; multi-slot undo test landed
  core-side (slot B undo leaves A's leaves + shared
  intermediates byte-identical — leaf-only clear is correct,
  no refcounting needed). Remaining enabling constraint:
  step2 builds a fresh builder per call (root page re-zeroed),
  so sequential multi-slot registration needs a
  persistent-builder or per-slot-arena design before dispatch
  is wired);
  M1 (Reviewer-3 integrated pass): S2 session teardown seat —
  slots/steps/planner/arena/window handle currently persist
  across mode-change/TDR/D3-D0 (only release_dma clears);
  executor re-drive refuses occupied fail-closed today, but a
  mode-change/TDR slot teardown-or-reuse seat is required
  before executor dispatch is wired. L1 (recorded, fail-closed
  by layering): stale notifier carryover across flush completes
  nothing (retire_pending false post-flush; address match and
  CP-3 Accepted still required) — C4 enabling must keep the
  re-arm ownership explicit (s11.4). L2 is R4 above
  (flip_refused mixing; distinct ack-fail counter deferred).

### S2 steps 2-3 design note (KMD-2, wt/kmd2-s2-steps23) `[A]`
### interface-check draft — no kernel code until lead OK

**Boundary (per lead contract).** Steps 2-3 are the slow executor
steps: PASSIVE_LEVEL only, NOT under `state_lock` (brief-lock
treatment, s10.1/s11.5; the s8 "under state_lock" wording is the
recorded temporary divergence at s767). Publish to the seat is
NOT steps 2-3: step 4 consumes the slot alloc, and the flip push
(<=DISPATCH under `state_lock`) is the publish seat. Steps 2-3
only map/bind and store per-slot state; failure returns typed
code 2 and the executor's existing undo call unwinds. Step 1,
reserve-set glue (G5-5/KMD lead), and push/ack seats (G5-2) are
not touched.

**Core (pure, host-tested; new module, no kernel edits).**
`scanout_register_model` in nv-win-core, composing landed core
only: `plan_registration_backing` (step-4 contract reused as the
step-2 pre-validation), `validate_scanout_layout`, GA10x v2
`PageTableBuilder` (Ampere) / v3 `V3PageTableBuilder`
(Blackwell), `evo_ctxdma_model` encoders. Session-detected
arch dispatch (Ampere->v2, Blackwell1/2->v3, else refuse);
never hardcoded. Functions: (a) `plan_gmmu_map(arch, alloc,
phys_base, backing_va)` — all checks (VA 4 KiB align, 1024-B
offset <2^40, phys inside alloc, page count, arena size bound)
BEFORE any arena word is written; (b) `apply_gmmu_map(arena,
arena_pa, aperture, plan)` + `verify_gmmu_map` (decode
first/last PTE == expected PA) + `plan_gmmu_unmap` (zero the
range; arena must read back zero); (c) `plan_ctxdma_bind(
h_memory, channel, limit)` — surface flags via
`ctxdma_flags_surface`, both handles nonzero, limit ==
inclusive surface end; alloc-params and bind-params encoded
via the landed encoders; (d) `S2StepState` + `unwind_order` —
a failure-at-step-k unwind list in exact reverse (free ctxdma
bare -> unmap -> step-1 undo), property-tested. Kernel supplies
only secrets it owns: arena DMA buffer + base PA, RM memory
handle, window channel handle.

**Kernel glue (new file only; existing-file edits gated).**
Step bodies as a new inherent-impl file
`gsp_session/ampere_s2_steps.rs` calling the core plans plus
existing session seams (`ampere_rm_alloc_r570`,
`ampere_rm_ctrl_r570`); the two deny stubs in `ampere.rs`
become one-line delegates (ampere.rs edit — lead OK needed).
Slot state grows in `gsp_session.rs` S2SlotState (`mapped:
Option<{va,pa,size,arch}>`, `ctxdma: Option<u32>` — lead OK).
Undo: prefer keeping the 4 executor undo sites and growing
`ampere_s2_step1_undo` internally to unwind ctxdma->unmap->
free in that order (rename only with pin update). Teardown:
stop/release path clears bindings before planner drop
(mirrors s8.3 reverse; surprise removal bookkeeping-only).

**Pin redesign (coordinated, test-first).** The whole-skeleton
denylist cannot survive real steps. Proposal: replace the
stub assertion + whole-slice denylist with per-function
normalized pins — executor/step1/step4/step5 keep every current
needle (incl. exactly 4 undo sites); step2 body must contain
core plan call BEFORE arena write, arch from
`ampere_s2_scanout_arch()` (no hardcoded builder), no BAR
`.write32(`/`ptr::write` (arena writes are plain slice stores
into the DMA buffer, radix3 precedent); step3 body must
contain `NV01_CONTEXT_DMA` alloc + `0x20102` bind via the
landed encoders, no `register_buffer`/`note_buffer_resident`/
`note_notifier_binding` anywhere in the slice (unchanged).
KNOWN LIMIT: normalized-source pins are `[A]` text evidence,
not behavior (E0152); core behavior is `[V]` host tests.

**Interface checks for KMD lead (blocking before glue).** Q1:
step signatures `(&mut self,&request)` carry no
`&mut MappedBar0`, but RM alloc/ctrl helpers require it —
propose executor+steps gain `bar0` (pin needles change in the
same coordinated commit) or a session-stored alternative.
Q2: GMMU root ownership — who installs the arena root into
the GPU VA space on GSP-RM (no open RM map control identified;
inventing one is refused)? Until answered, step 2 builds +
verifies the arena and refuses at root install (fail-closed,
code 2, unwind). Q3: `h_memory` source — step 1 allocates via
the KMD planner, not an RM memory object; which RM handle
backs the NV01_CONTEXT_DMA alloc (mirrored RM alloc of the
tile, or is offset/limit against FB PA with a session memory
handle)? Q4: window channel handle source in session for the
bind target. Q5: confirm undo-grow (keep 4 sites) vs new
unwind sites. Q6 (scope cut, confirm): s11.4 pre-mapped 4 KiB
notifier record page at step 3 is S1b/C4-seat work, excluded
here; steps 2-3 store PA/VA/size/handle only.

**Tests.** Core host tests: both-arch happy map (decode
verify), every refuse-before-write case (arena byte-identical
after refusal), ctxdma zero-handle refuses, failure-at-every-
step unwind property (reverse order, no leak: arena zeroed,
handles cleared). Three named mutants run RED then restored:
swap unwind order; drop VA-align check; accept zero channel.
Evidence: core `[V]`, pins `[A]`; no `[VM]`/`[H]` claimed.

**Rulings (KMD lead + Orch A, 2026-12-12) — design note
accepted on this basis.** (1) No raw `MappedBar0` in step
signatures: KMD-2 defines a narrow capability (trait in core,
host-mockable; integrator builds the kernel impl wrapping
BAR0 + session RM helpers). Executor signature change and its
pin needles are the lead's integration diff, coordinated
before anything applies to `ampere.rs`. (2) Root install keeps
the fail-closed deny: step 2 builds + verifies the arena, then
the capability's install refuses (typed code retained) until
an identified RM/G5-3 map control exists — no invented control
IDs; an OGKM/nouveau ownership write-up accompanies the core
module. (3) `h_memory` is DERIVED from the step-1 slot tile
range `[alloc.base, +size)` via the session RM layer, never
from caller-echo `request.phys_base`; if the RM alloc is
unavailable at this stage, step 3 refuses fail-closed (stub
behavior retained) and the resulting handle is stored in slot
state at integration. §11.4 pre-mapped notifier record page
stays excluded (S1b/C4 seat). No kernel-wddm edits before the
lead's explicit OK on the integration diff.

**Rulings round 2 (KMD lead, 2026-12-12).** Q4 window channel
source = session display state, passed via the capability at
integration — never from the request, never a literal; no live
window channel refuses step 3 fail-closed. Exact-field check
`[A]`: the live alloc is `ampere_evo_window_alloc`
(`ampere.rs:1827`, class `0xC67E`, instance from
`windowPresentMask`) returning `Some(inst)`; its only caller
(`ampere.rs:2439`) keeps `win` as a local — **no session field
persists the window instance/handle today**. Integration must
retain it in session state (lead's diff); until then the
capability's `window_channel()` returns 0 and step 3 refuses.
Handle form at the RM layer is `(0xC67E << 16) | inst` per the
alloc site. Q5 CONFIRMED: exactly 4 executor undo sites stay;
`ampere_s2_step1_undo` grows internally (ctxdma free -> unmap
-> slot free), rename only with the lead's pin update. Q6
CONFIRMED excluded: the s11.4 pre-mapped notifier record page
is S1b/C4-seat work; steps 2-3 store PA/VA/size/handle only
and never touch notifier binding fields. Kernel glue still
waits the lead's integration-diff OK (capability trait shape +
executor signature + slot growth + pin redesign).

### Item 2(a) multi-slot session: persistent builder `[A][V]`

Roadmap s11.7 Item 2(a) pick: **persistent builder** over one
shared arena, as `GmmuRegistrationSession` in
`scanout_register_model` (core-only; `step2_gmmu_map` single-shot
path unchanged for current glue). One builder is constructed
once (root zeroed once); slots map sequentially into per-slot
plan records; verify/clear go through the builder's own
lookup/unmap over each plan's VA range. Semantics unchanged
from the landed multi-slot test: leaf-only clear, shared
intermediates (root + upper tables) never zeroed on undo, no
refcounting (arena is session-lifetime; cleared tables are not
reclaimed), exact leaf-entry double-map refuses at map time,
unwind stays exact-reverse in `S2SlotSteps`.

Per-slot arena rejected: it multiplies roots (the future
single-root install surface is identified — Item 2(b):
NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY 0x801813, nouveau
r535 + OGKM cites; S2 issuance needs its own approval),
wastes arena memory per slot, and contradicts the
single-VA-space model the shared-intermediate semantics were
settled against. Persistent-cursor (resume) builders were
also rejected for this ticket: they need new resume/accessor
APIs in `gmmu_ga10x`/`gmmu_v3_model` (outside this module's
scope), while the stored-builder session needs none — the
builders' walk/lookup/unmap surface suffices.

Glue enabling constraint (lead's diff, not this commit): the
session builder owns the arena borrow for its lifetime, so
the kernel DMA arena cannot live inside the same session
struct that holds the builder. Adoption needs the arena
owned outside the registration session (adapter/session-DMA
split) or a per-registration session re-created over the
persisted arena with plans replayed — decide at glue time;
core semantics above are storage-independent.

Mutant evidence `[V]`: fresh-builder simulation (prior slots
torn down per map call) RED; clear-all-slots (intermediates
destroyed) RED; slot-index aliasing to slot 0 RED — each
restored byte-identical, module tests 24/24 green
(re-run at this tip; the count covers the module's full
`#[test]` set in `scanout_register_model/tests.rs`).

### Items 2(c)/2(d): reserve attestation `[A][V]` + M1 teardown seat `[A][V]`

Item 2(d) (core adapter in `scanout_register_model`):
`ReportedReserves` carries the boot-reported ranges the caller
attestation is verified against — WPR from the session WPR
meta as the carveout `[gsp_fw_rsvd_start, fb_size)`
(`ReportedReserves::from_wpr_meta` in
`scanout_register_model`: OGKM reserves from
`gspFwRsvdStart` = `nonWprHeapOffset`, below
`gspFwWprStart`, through FB end — the E5 F1 fix; the WPR2
carveout citation is `ReserveKind::Wpr` in
`vram_vaspace_model`). GFW and display-carve sources are
**unidentified** in the in-tree open sources (no fixed FB
range; `ReserveKind::Gfw`/`DisplayCarve` citations), so they
remain `None` until boot-result parsing sources them, and any
caller entry inventing them refuses as unverified.
`attest_reserve_set` fails closed on: unattested completeness,
entries over `MAX_RESERVE_SET_ENTRIES`/`MAX_SEGMENT_RESERVATIONS`,
zero-size, out-of-FB (checked end), overlaps or exact
duplicates on either side, missing/mismatched required kinds.
Output is a validated predicate over the caller's
`[ReserveSpec]` list, which the glue then hands to the landed
`apply_reserve_set`; no planner semantics change.

Item 2(c) (new core module `scanout_teardown_model`): pure
seat teardown order over slots/steps/planner/arena-session/
window-handle. Mode-change flush inverts residency only
(F-A4 class: registrations survive flush, proof does not);
TDR/power-down run the full exact reverse — invalidate
residency, unbind ctxdma, leaf-only unmap, free slots, drop
planner, end arena session, clear window handle — composing
inside the gate-5 rollback tiers (channel teardown precedes
seat frees; see `docs/GATE5_ROLLBACK.md`). `apply` refuses any
action but the exact next required one, so every failure
prefix is safe and resumable. The arena-borrow constraint is
stated in the module doc for the glue: `DropArenaSession`
ends the builder borrow; the DMA arena itself is freed by
glue ownership afterward. Mutants `[V]`: trust-caller-only
attestation RED; overlapping range accepted RED; teardown
skipping a slot RED — each restored byte-identical.

**Known limitations / follow-ups (E5 adversarial, latent).**
F1/F2/F4 (WPR carveout base, incoherent-state drain, vacuous
attestation) are fixed core-side above. Open by design, NOT
implemented here: F3 two-phase begin/complete teardown (the
current walker commits on apply with no execute/confirm split;
failure between hardware free and apply is unmodeled) is an
open design requirement before any live use of the teardown
walker; F5 GMMU codec semantic validation (`gmmu_root_install`
accepts misaligned/huge/reserved-bit inputs, transport
rejects but callers are unguarded); F6 pre-shifted flag
constants vs unshifted header encodings; F7 defensive
empty-payload `issue_*` fallback. None are reachable today
(deny-only, no live dispatch); do not wire live teardown
execution on the walker until F3 lands. Wiring precondition
(R4, until F3 lands): glue must execute-then-apply — apply a
walker action only after its hardware execution succeeded, so
a failed execution re-emits; converged model state alone never
proves hardware state. Executor contract (R12): execution is
PASSIVE_LEVEL-only, serialized next -> execute -> apply, never
under `state_lock`/any spinlock (module doc). Review follow-ups
landed core-side: R2 `ReportedReserves` fields are private
behind the validated `new`/`from_wpr_meta` constructors (a
fabricated reported set voids attestation); R3 Vga/InstVram are
attested required kinds (`Other` stays generic-only, never
covered by an `Ok`); R5 the slot gains `proof_live`, cleared by
`InvalidateResidency` with residency; R6 a `map_verified`-only
slot drains via `UnmapSlot` before `DropPlanner`, and the
teardown fuzz generator now reaches every flag combination.

---

## 12. Composite census delta + probe prerequisites `[A]`

Delta over the item-7 census (plan s11.7, branch
`wt/kmd-enable-roadmap`) for the landed composite image
(`.sys b2fdbe1e…`, gate tip `dee399b2`). Static analysis
only; reachability at default config (opt-in false):

- **S2 glue** (`ampere_s2_steps.rs`, executor/undo in
  `ampere.rs`, slot/session fields in `gsp_session.rs`):
  `ampere_s2_register_scanout` has ZERO callers (definition
  only, `ampere.rs:3191`) — unreachable today regardless of
  gates. Even if called: step 1 writes only in-memory
  planner state; step 2 refuses at `s2_arena_dma == None`
  before any arena access (the field is never allocated in
  the landed code); capability install/alloc/bind/free all
  return `CapabilityRefused` (no MMIO issued); `clear_arena`
  is unreachable behind step-2 refusal. Window-channel
  retention is a plain session-field store at the existing
  Evo alloc site. Verdict: **unreachable (no caller) +
  gated-off (capability refuses)** — zero new MMIO/PCI
  writes reachable by default.
- **G5-5 write path** (`present_blit_model.rs`
  `estimate_write_paths`/`WriteSequence`): pure core model,
  **zero references from kernel-wddm** (grep-verified).
  Verdict: **unreachable from the kernel image**; no writes.
- **G5-4 notifier executor** (`notifier_bind_model.rs`):
  pure core model; kernel binding/mapped setters still have
  zero callers (grep-verified), sampler remains mapped-only
  reads. Verdict: **unreachable**; no new writes.

Correction (pre-existing on both images): **both earlier
census passes — the old-image item-7 census and the §12
composite delta above — missed `bind_vaspace_live`.** The
SET_PAGE_DIRECTORY issue is a live GSP RM control write
(msgq doorbell + shared-memory params via
`forward_rm_control_obj_live`), NOT an MMIO register write.
It has NO architecture gate — only `gsp.ready` inside the
callee; `dxgk_ddi_set_root_page_table` is registered
unconditionally (`dxgk.rs:1451`; definition `dxgk.rs:5517`)
and `hw_exec` is allocated unconditionally in AddDevice
(`dxgk.rs:1774`). The earlier "deny-only" statements in
this plan cover ONLY the flip seat (consult/opt-in/C4);
this SetRootPageTable path is LIVE on main and in the old
pinned image `0f48ce4e…`.
`hw_exec::bind_vaspace_live` (`hw_exec.rs:1257`, call site
`dxgk_ddi_set_root_page_table` `dxgk.rs:5567`) issues
`NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY` (0x801813) via
`forward_rm_control_obj_live` with a hand-packed 32-byte
frame (zero_slice then +0x00 physAddress, +0x08 numEntries=2,
+0x0c flags 0x19 SYSMEM_COH|ALL_CHANNELS|IGNORE_CHANNEL_BUSY,
+0x10 hVASpace; chId/subDeviceId/pasid zero — layout matches
the G5-3 codec offsets 0/8/12/16/20/24/28, zeros are the
codec defaults under ALL_CHANNELS). Reachable on GA104:
`try_start_ampere` sets `gsp.ready` (`ampere.rs:922`), and
SetRootPageTable (dxgkrnl-driven on UMD context creation)
reaches it when `segment_offset != 0`; gated only by
`gsp.ready` inside the callee — NOT by
`live_gsp_boot_supported` (Blackwell2-only boot gate does
not apply). Classification: reachable-when-called (a) on
both images; a smoke probe that never creates a UMD context
never invokes it. Follow-up: route this call site through
the G5-3 codec + RmLink epoch/journal path (single encoding
source) as an enabling-series item.

Net delta: the composite adds **no newly reachable MMIO or
PCI-config writes** at default config over the old pinned
image census. The old image (`0f48ce4e…`, results labeled
0b9d10ca-equivalent) therefore remains the minimum-write
probe candidate; the composite image inherits the old
census unchanged **until** a caller wires the S2 executor
or PresentDisplayOnly-class paths are exercised.

**Composite probe prerequisites** (in addition to the
item-7 text): (i) bind the composite's own hashes — .sys
`b2fdbe1eec13955647df4bf53e88ff4644b3da1be94a244d0d7d917fbe9a4660`,
.cat `61093aa541d4831cf29fe8e3e5ec035a14a431b1a974ce75ecd8e0e79dd6d819`,
.inf/.cer same as before (`904cb974…`, `d6b87837…`) —
verify on host and in guest, abort on mismatch; (ii) the
allowlist is unchanged from the item-7 census (this delta
adds no reachable writes, and FLR/PresentDisplayOnly remain
excluded by the same static proof + KD guards); (iii) the
composite's own signed package must be the one installed —
never mix old-image text with composite binaries. A
composite probe still needs its own single-run approval
text; this section does not approve anything.

### 11.7 Enabling roadmap (ranked, parallel lanes) `[A]`

Goal: turn the deny-only stack (landed composite `0b9d10ca`)
into a flippable image. Ranked by dependency order; lanes that
touch disjoint files may run in parallel. Every lane keeps the
discipline: test-first pins/tests, mutants RED, fresh Windows
gate per kernel-touching landing, evidence honestly tagged
(`[V]` offline/Windows-build, `[VM]` disposable guest only,
never `[H]` for VFIO). Clean-room citations only: in-tree
recorded open-source origins (OGKM headers cited in core docs,
nouveau, public WDK/Windows Learn contracts).

**Item 1 — C4 real enabling (critical path, sequential core).**
Owner: GLM (seat) + G5-2 (executor) + KMD lead (integrator).
Content: (a) `consult_gate6` Allow path — `opt_in_present`
(`present_gate.rs:88,146`, both hardwired `false` today) becomes
additively opt-in per gate-5a/5b/6 selectors (never a bare
flip of the constant); (b) real push via G5-2 executor
(`merge/h4-g52push` @ `1ad7b8a4` held): receipt classification
already landed — kernel consumption adds the Hold branch in
`program_and_ack_head` (NotPublished -> refusal consume;
Published + bounded GET + both FINISHED -> sample + ack;
PutUncertain/HoldForQuiescence -> retain PendingAck, no
ack/refusal); (c) setter-after-push `note_program_flip_ready(true)`
in the Allow branch only after push success (F-A9; sole-writer
pin flips 0->1 true-callers, total token count +1 by design);
(d) guards F-A4 (TDR residency invalidation), F-A8 (non-head
full `ready_to_program` + cancel result handling), F-A12
(source/segment/format identity at submit seat); (e) `_code`/
format validation before push (C4 conditions; builder still
discards today).
Citations: WDK `DxgkDdiPresent`/`DxgkDdiFlipVidPnSource`
contracts (in-tree WDK_COMPAT), `ctrl2080internal`/EVO method
encoders already recorded in `evo_method_stream` docs.
Offline proof `[V]`: seat dominance/exclusivity pins (landed
pre-port form), G5-2 receipt contract (landed), CP-3 ack-gating
core tests, new Hold-branch normalized pins + swap mutants.
VM-only `[VM]`: actual hardware flip completion, scanout
visible on attached display, DWM token throughput.
Prereqs: none outstanding (all pieces landed deny-only).
Parallel: executor consumption (G5-2 lane) can proceed against
deny seat in parallel with (a) opt-in design; (c)/(d) follow (b).

**Item 2 — S2 steps 2-3 enabling (critical path, sequential core).**
Owner: KMD-2 (core) + KMD lead (glue/pins) + G5-3 (RM surface).
Content: (a) persistent-builder or per-slot arena design
(fresh builder per call re-zeros root — sequential slots
cannot coexist today; multi-slot test landed core-side is
single-builder); (b) GMMU root install RM control —
**identified** `NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY`
0x801813 (nouveau r535 `nvrm/vmm.h:96,99-107` params +
`vmm.c:136-148` callsite; OGKM
`deviceCtrlCmdDmaSetPageDirectory_IMPL` + RPC params,
cited in G5-3's report): capability stays fail-closed
until the S2 enabling approval, then issuance goes through
the RmLink transport (Item 4) under that cited control
only — inventing variants is prohibited; (c) M1 teardown seat (slots/steps/planner/
arena/window handle across mode-change/TDR/D3->D0; F-A4 class)
before executor dispatch; (d) caller sourcing of WPR/GFW/
display-carve ranges from GSP boot results (session WPR meta
already built at boot — plumb reported ranges into the caller
reserve list; attestation then verifies vs reported values,
not trust alone); (e) shared-intermediate semantics settled
by landed multi-slot test (leaf-only clear; refcounting not
needed; exact leaf-entry double-map refused at map time).
Offline proof `[V]`: core register model 13/13 incl.
multi-slot + fresh-builder constraint tests, glue pins,
failure-at-every-step property tests.
VM-only `[VM]`: GMMU walk on real hardware, ctxdma fetch of
flip params, scanout of the bound surface.
Parallel: (a) core design can start NOW (disjoint files);
(d) session WPR-meta plumbing is parallel (gsp_session
boot path, disjoint from executor); (b) blocked on G5-3
research; (c) follows (a).

**Item 3 — Hardware vblank vector/latch + notifier binding executor.**
Owner: G5-4 (IRQ/vblank) + KMD lead (seats).
Content: wire `note_notifier_binding`/`note_notifier_mapped`
callers (zero today) from the S2/C3 executor at PASSIVE bind:
map 4 KiB record page, publish PA+VA atomically per F-A3
clear-on-rebind, sampler already mapped-only + invalid-on-clear.
Vblank latch/vector source for `HardwareVblank` events must be
the real IRQ path (ISR->DPC ring landed core-side; kernel
demux seats exist) — no synthetic timers.
Citations: OGKM CLC67D notifier record layout (pinned in
`OQ_W1_NOTIFIER_SNAPSHOT.md`), WDK interrupt contract.
Offline `[V]`: sampler/binding pins (landed), epoch-shed tests.
VM-only `[VM]`: real VIRQs arriving, record FINISHED cadence.
Parallel: binding-executor design NOW (disjoint from C4 seat
files except vblank_chain setter region — sequence vs Item 1
by file); latch wiring follows Item 2's arena/GMMU landing.

**Item 4 — RmLink kernel transport / gate-5a RM executor.**
Owner: G5-3 + KMD lead (review).
Content: real `RmLink` impl behind the agreed deny-stub trait
delta (alloc_object default fail-closed until approved stage;
EpochSource re-read per step; journal errors fail closed),
display-control RM calls (SOR assign, DP power, supervisors
per GATE5_RM_SEQUENCE) over GSP RPC transport.
Citations: OGKM RM control IDs already recorded in-tree
(`ctrl2080` headers per RM_DISPLAY_CTRL docs).
Offline `[V]`: transport contract tests with fake GSP,
deny-stub pin flips staged per gate (5a read-only first).
VM-only `[VM]`: real GSP-RM responses, AUX/DP transactions.
Parallel: transport skeleton NOW (new files); RM display
sequence follows Item 3 binding executor.

**Item 5 — Scanout surface actually written (present path).**
Owner: G5-5 (presenter) + G5-2 (CE) / KMD lead (BAR1 seat).
Content: choose and prove the sysmem->VRAM surface write path
per `PRESENT_BLIT_MODEL.md`: BAR1 write-combine vs Copy-Engine
DMA — both UNVERIFIED `[A]` today (bandwidth numbers are
estimates). EVO method-stream push already encodable (GLM
port); the missing piece is a real data path + fence-gated
flip into the S2-bound surface.
Offline `[V]`: blit model tests, presenter lifecycle fuzz
(landed), fence ordering pins.
VM-only `[VM]`: measured BAR1 WC throughput, CE scheduling,
tiled-vs-pitch fetch correctness on silicon.
Parallel: CE-side design NOW (core only); BAR1 seat decision
needs Item 7 probe data (first VM read-only measurements).

**Item 6 — Gate-6 evidence packet.**
Owner: Orch-Helper-2 (spec) + KMD lead (artifacts).
Content: assemble per `GATE6_EVIDENCE_PACKET.md` stages
6a-6d: klog counters (SetVis/Qcs/Kd*), flip-chain traces,
vblank cadence, TDR/stop drain proofs — each item tagged
`[VM]` only from real guest runs, never inferred from `[V]`.
Offline `[V]`: packet validator (`audit_gate6_packet.py`,
landed), counter presence pins.
VM-only `[VM]`: every packet artifact itself.
Parallel: validator/counter audit NOW (docs/tools only).

**Item 7 — First Start/stop smoke probe (prep now, run gated).**
Owner: KMD lead (protocol) + A/B (approval).
Minimal image: old pinned image only (`.sys 0f48ce4e…` from
gate tip `63dd5b3c`; kernel+core diff empty across
63dd5b3c -> 0b9d10ca -> main, results labeled
0b9d10ca-equivalent). **The consumable stage text lives on
branch `wt/kmd-enable-roadmap` (unapproved, NO-GO) and is
deliberately not reproduced here** — that branch holds the
exact single-run text, wrapper, and prerequisites; nothing
in this landing approves or enables any run.

Old-image census `[A]` (default config, condensed):
AddDevice writes nothing. StartDevice: FLR via pci.sys only
inside the Blackwell2-only live-boot gate (statically
unreachable on GA104 — both sites in `live_gsp_boot_supported`
block, `dxgk.rs:2025,2099`); Blackwell2 `try_start_live` and
GA104 `try_start_ampere` boot clusters write BAR0/falcon/
queue registers + DMA firmware by default on their archs;
BAR1 mode words and BAR1 probe word are gsp.ready-gated;
no direct PCI-config writes anywhere. CommitVidPn and
SetVidPnSourceVisibility write no MMIO. PresentDisplayOnly
(unconditional DDI slot) writes BAR0 `0x1700` + BAR1
aperture pixels whenever dxgkrnl presents — excluded from
the probe by a KDNET entry-breakpoint guard (zero callbacks
required, abort-before-write on hit). Stop/D3 PDISP enable
clear only when a hardware head is armed; Remove is
explicitly no-MMIO; ResetDevice is empty (TDR recovery is
the dxgkrnl Stop/Start cycle). Composite delta: §12 (zero
new reachable writes). Prerequisites before any approval:
baseline term accepted (hash-pinned current-state image,
snapshot not applied), literal UUID/clone binding,
wrapper `tools/vfio/probe-vm.sh` on the roadmap branch
(GA104 identity check, atomic state claim, free-space
floor, git run-record binding), KDNET PDB/breakpoint
procedure, and explicit single-run user approval.

**Sequencing summary.** Parallel now: Item 2(a) core design,
Item 4 transport skeleton, Item 5 CE design, Item 6 packet
audit, Item 7 prep, Item 3 binding-executor design.
Sequential spine: Item 4 (RM transport) -> Item 2(b)/(d)
(RM root + reported reserves) -> Item 3 binding executor ->
Item 1 (opt-in + push + setter) -> Item 5 surface write ->
gate-6 packet `[VM]` runs -> Item 7 probe may jump ahead of
the spine (read-only, any time after approval).

## B-review fixup (branch `wt/flip-b3-flipstack-fix`) [A][V]

- **S3 identity binding:** an explicit pure `AllocationIdentityMap`
  binds the opaque DXGK allocation handle (DXGK domain) to the planner
  `(slot, alloc_id)` at S2 registration (`register_buffer_with_identity`)
  from the slot's bound `ValidatedAllocHandle` (`slot.dxgk_handle`);
  the backing keeps the presenter planner `alloc_id`. Decode consults
  only this map and returns the distinct `AllocationNotMapped` deny
  when no binding exists; a raw DXGK handle is never compared with a
  planner `alloc_id`. Unregister removes the binding; failed binds roll
  the registration back.
- **S2 handle validation (FLIP-B3):** `ValidatedAllocHandle` can only
  be constructed through `validate_caller_handle` with a
  `DxgkHandleDataResolver`; the kernel adapter invokes the typed
  `DxgkInterface +0x68` `DXGKCB_GETHANDLEDATA` callback using the
  exact `DXGKARGCB_GETHANDLEDATA` layout (`DXGK_HANDLE_ALLOCATION`
  type, optional `DeviceSpecific` flag) and maps a NULL callback
  return (unresolved object) to `STATUS_INVALID_HANDLE` per the public
  Microsoft Learn contract
  (`https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata`,
  `https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata`).
  The validation helper has zero DDI callers; S2 dispatch remains
  unwired and steps 2-3/gate stay fail-closed.
- **Present form selection:** the gate-closed `DxgkDdiPresent` S3
  consult selects source/destination from the documented present form,
  never allocation-list element 0 (always NULL). The public MS Learn
  pages cited in code and `DISPLAY_SCANOUT_CONTRACT.md` are
  `DXGKARG_PRESENT`, `DXGK_ALLOCATIONLIST`, `DXGKDDI_PRESENT`, and
  `DXGK_PRESENTFLAGS`; no-form, ambiguous, unsupported (stereo/MPO/
  reserved) flags, malformed handles, and ColorFill source decode all
  fail closed. The consult remains observation-only and the gate stays
  closed (`opt_in_present: false`).
- **S5 QueryCurrentFence record:** `QcfFlip` now uses a per-adapter
  exact-tuple tracker in `VblankChainState` (never a function-static)
  covering every recorded changing field (flip-token fence, completed
  present id, DMA completed fence, node ordinal). Core tests cover
  payload-only changes and two-adapter independence; the DMA fence is
  still untouched and token/present-id spaces stay separate.
- **Still OPEN:** no live C3b DDI caller invokes the FLIP-B3 validation
  helper or binds a slot handle yet; S2 steps 2-3 and the `StaticScanout`
  consult remain deny-fail-closed, so registration is unreachable and
  the S3/S5 seats stay prep-only until a separately reviewed enabling
  stage wires the real DXGK allocation handle source and opens the
  gate.
