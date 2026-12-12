# Scanout surface model (gate-5 first modeset)

**[A]** Static analysis and clean-room specification only; no VM execution
(`[VM]`), no hardware execution (`[H]`). This document describes the G5-5
extensions to [`present_model.rs`](../src/nvidia/src/gpu/display/present_model.rs)
(`ScanoutSession`, `ScanoutError`, `IsoProgram`, `program_iso_params`,
`nv_params_format`, `Presenter::on_vblank_gated`) and to
[`vram_vaspace_model.rs`](../src/nvidia/src/gpu/vram_vaspace_model.rs)
(`ScanoutGeometry`, `ScanoutAlloc`, pitch/frame sizing, placement rule),
plus their property tests in the two `tests.rs` companions. All new code is
pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free, and emits zero
MMIO or WDK calls; the KMD keeps every RM handle, lock, and channel
submit. **[A]**

## Open reference provenance (`file:line`)

**[A]** Every method offset, field position, alignment, and flip-ordering
claim below comes from the read-only open trees plus repo contracts:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc67e.h:129-136`
  — `NVC67E_SET_STORAGE` (`0x228`, `BLOCK_HEIGHT` field). **[A]**
- `open-gpu-kernel-modules/.../class/clc67e.h:137-152` — `NVC67E_SET_PARAMS`
  (`0x22c`) format enum: `A8R8G8B8 = 0xCF`, `X8R8G8B8 = 0xE6`,
  `A8B8G8R8 = 0xD5`, `A2R10G10B10 = 0xDF`, `RF16_GF16_BF16_AF16 = 0xCA`. **[A]**
- `open-gpu-kernel-modules/.../class/clc67e.h:175-182` —
  `NVC67E_SET_PLANAR_STORAGE(b)` (`0x230`, `PITCH` field),
  `NVC67E_SET_CONTEXT_DMA_ISO(b)` (`0x240`, handle),
  `NVC67E_SET_OFFSET(b)` (`0x260`, origin). **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/src/nvkms-evo3.c:3734-3750` —
  `EvoSetISOSurfaceAddressC3` programs context-DMA handle then
  `nvCtxDmaOffsetFromBytes(offset)`; handle 0 with a null descriptor means
  "disable this window" (`EvoFlipC3Common`, `nvkms-evo3.c:3752-3812`). **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/src/nvkms-evo3.c:3930-3940` —
  pitch path asserts `(pitch & 63) == 0` and programs `pitch >> 6` for
  pitch-linear surfaces (block pitch passes through unshifted). **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/include/nvkms-types.h:106` —
  `NV_SURFACE_OFFSET_ALIGNMENT_SHIFT` is 10 (1024-byte surface offsets). **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/include/nvkms-utils.h:182-187`
  — `nvCtxDmaOffsetFromBytes` asserts that alignment, returns `offset >> 8`. **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/include/nvkms-types.h:185-193`
  — `NVSurfaceDescriptor` (`memoryHandle`, `ctxDmaHandle`, `memAperture`,
  `memOffset`, display-access mapping flag). **[A]**
- `open-gpu-kernel-modules/src/nvidia-modeset/src/nvkms-evo4.c:1755-1787` —
  `EvoSetISOSurfaceAddressC9`: 64-bit surface address plus target, kind,
  and enable (Blackwell path). **[A]**
- `nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:877-883,989-1005` —
  independent window encoder: `(pitch >> 6) & 0x1fff` planar storage and
  `CTX_DMA + (addr >> 8)` on C3-C7, corroborating the header/nvkms shape. **[A]**
- Repo contracts: [`evo_window.rs`](../src/nvidia/src/gpu/display/evo_window.rs)
  C6+ pitch packet, [`scanout_plan.rs`](../src/nvidia/src/gpu/display/scanout_plan.rs)
  (block-linear rejected off Blackwell), [`SETVIS_LOOP_ANALYSIS.md`](SETVIS_LOOP_ANALYSIS.md)
  [D] DDI-order facts, [`DISPLAY_SCANOUT_CONTRACT.md`](DISPLAY_SCANOUT_CONTRACT.md)
  [D] flip/VSYNC contract. **[A]**

## Primary surface geometry (pitch, tiling, format)

**[A]** The gate-5 first modeset surface is 1920x1080, 32 bits per pixel,
pitch-linear: `scanout_pitch_for_width(1920, 4)` yields 7680 bytes
(120 x 64 B), and `scanout_frame_bytes` yields 8,294,400 bytes. Pitch must
be 64-byte aligned with units in 1..=0x1fff covering the row; anything else
fails closed (`BadPitch` / `InvalidAlignment`). The 64-byte granularity and
`>> 6` encoding are the [A] nvkms pitch path cited above. **[A]**

**[A]** The format-independent part of that contract is
`ScanoutGeometry::validate()` (u32 dimensions and bytes-per-pixel): nonzero
width/height/bpp/pitch, 64-byte pitch alignment, and pitch covering
`width * bytes_per_pixel`. `ScanoutAlloc::bind`, the S2 registration planner
(`plan_registration_backing`), and the 4-Bpp
`scanout_backing::validate_scanout_layout` wrapper all share it. The wrapper
keeps the display-programming limits (pitch units in 1..=0x1fff and a
nonzero 4 KiB-aligned allocation size) and is pinned to the pre-refactor
contract by a bounded-grid differential test. **[A]**

**[A]** Tiling: Ampere scanout in this model is pitch-only. `clc67e.h`
exposes a `BLOCK_HEIGHT` field, but whether a GA104 window can fetch
block-linear memory (and which memory-layout gate selects it) is UNVERIFIED,
so `scanout_layout_supported(Ampere, BlockLinear)` is false and `bind`
returns `UnsupportedLayout`. Blackwell accepts both layouts, matching the
repo `scanout_plan` encoder. **[A]**

**[A]** Format: `nv_params_format` maps the repo `PresentFormat` names to
the [A] `NVC67E_SET_PARAMS` values (A8R8G8B8 to 0xCF, X8R8G8B8 to 0xE6,
R8G8B8A8 to 0xD5, A2R10G10B10 to 0xDF, Fp16 to 0xCA). The header values are
facts; that each WDDM primary then shows correct colors on screen is
UNVERIFIED until a VM run, as is the memory-order reasoning that
DXGI B8G8R8A8 primaries take the A8R8G8B8 (0xCF) encoding. **[A]**

**[A]** Cross-seat contract (G5-7/Hardening format resolution, 2026-12-12): flip streams program the `SET_PARAMS` format code **derived from that registration's `PresentFormat`** via `nv_params_format` (B8G8R8A8 -> 0xCF display-fetch A8R8G8B8; X8R8G8B8 -> 0xE6); the window format state persists across flips, so a flip stream must never program a divergent code, and the C4 seat validates the emitted stream against the registration mapping (`flip_format_matches`) rather than hardcoding it. Until the pure builder grows its format parameter (G5-2 follow-up), B8 flips fail that validation closed. **[A]**

## Placement: VRAM via the segment planner, BAR1/aperture notes

**[A]** `ScanoutAlloc::bind` enforces the placement rule through
`validate_scanout_placement`: the allocation must live in VRAM (visible or
invisible segment), be pinned and non-evictable for the whole scanout
interval, and start 1024-byte aligned for the ISO offset method. The
visible/invisible choice does not matter to the display engine, which is a
framebuffer client either way; the BAR1 aperture is a CPU window, not a
display fetch requirement. Whether dxgkrnl/GDI additionally requires a
CPU-visible primary (forcing `VramVisible` for the first surface) is
UNVERIFIED and listed below. GART/sysmem scanout is rejected
(`UnsupportedSegment`): its WDDM aperture/coherency path is UNVERIFIED. **[A]**

**[A]** The bound record starts non-resident; `set_resident` flips the
VidMm residency bit, and `is_programmable` (bound plus resident) is the
seam the DDI session consults before it programs any address. Geometry is
checked once at bind time (nonzero dims, 64-byte pitch covering
`width * bytes_per_pixel`, frame fitting the allocation); the ISO
context-DMA handle and its base stay RM/KMD-owned, with `iso_offset_from`
checking only that `base - ctxdma_base` still honors the [A] offset
contract (1024-byte aligned, below 2^40 for the 32-bit `offset >> 8`
method word). **[A]**

## ISO context-DMA / window-channel surface address

**[A]** On GA104 (C67E, pre-Blackwell path) the window surface address is
two methods: `SET_CONTEXT_DMA_ISO(0)` (`0x240`) carries the RM
context-DMA handle bound to the surface memory, and `SET_OFFSET(0)`
(`0x260`) carries the byte offset as `offset >> 8` [A]
(`EvoSetISOSurfaceAddressC3`). A null descriptor programs handle 0, which
disables the window instead of programming it [A] (`EvoFlipC3Common`).
`program_iso_params` encodes exactly this contract and rejects a zero
handle, misaligned or out-of-range offsets, and bad pitches fail-closed;
its golden vector (ctxdma `0xbeef0001`, offset `0x2_1234_5400` to units
`0x0212_3454`, pitch 7680 to 120 units, format 0xE6) matches the
`offset>>8` / `pitch>>6` oracle shape. **[A]**

**[A]** On Blackwell (CA7E) the address is instead a resolved 64-bit
surface address across `SET_SURFACE_ADDRESS_HI/LO_ISO` with target
(aperture), kind (pitch vs block-linear), and enable bits [A]
(`nvkms-evo4.c:1755-1787`, repo `EVO_CONSTANTS_AUDIT.md`). The exact RM
classes, handle allocation, and map-for-display-access controls that
produce the context-DMA / resolved address on WDDM GSP-RM are UNVERIFIED
and listed below; the model deliberately stops at the method payloads. **[A]**

**[A]** Alignment note: the repo `evo_window` pre-Blackwell encoder
accepts 256-byte-aligned offsets, while open nvkms asserts 1024-byte
alignment before the same `>> 8` conversion. This model enforces the
stricter [A] rule; reconciling (tightening) the encoder is a follow-up,
not part of this ticket. **[A]**

## Cache and coherency requirements

**[A]** What the open code establishes is ordering, not barriers: the flip
programs the surface address plus a completion notifier/semaphore on the
window channel [A] (`EvoFlipC3Common` notifier block,
`NVC67E_SET_SEMAPHORE_*` in `clc67e.h`), and the latch happens at the
channel UPDATE / vblank interlock, so completion can only follow the
hardware latch. The model mirrors exactly that: `RetireFlip` is emitted
only together with `ProgramScanout` in one vblank plan, and the vblank
latch runs only while the backing allocation is resident, so a completion
always names a resident surface the hardware was told to scan. **[A]**

**[A]** Everything else about coherency is UNVERIFIED: which (if any)
framebuffer write barrier or sysmembar the KMD must issue before the first
latch of a freshly rendered/copied surface, what cache attributes the ISO
context-DMA must carry, and whether the WDDM paging path already orders
the data. These are open questions below; the model claims no barrier and
the KMD must not invent one from this doc. **[A]**

## Flip protocol and the DDI-order state machine

**[A]** `ScanoutSession` wraps one `Presenter` with per-source commit and
residency flags and implements the WDDM DDI order as five rules. [D]
Contract facts (Microsoft Learn via `SETVIS_LOOP_ANALYSIS.md`): dxgkrnl
calls `CommitVidPn` before `SetVidPnSourceAddress`; the commit validates
topology, never a flip address; `SetVidPnSourceVisibility` carries only
`VidPnSourceId` + `Visible`; VSYNC must keep generating while invisible. **[A]**

- **Commit is fail-open bookkeeping.** `commit` records the topology and is
  never gated on an address: gating would deadlock a clean boot, because
  the first address can only arrive after a commit [D]. Idempotent;
  `D3DDDI_ID_ALL` folds to source 0 (documented for commit). **[A]**
- **Residency gates programming, not the commit.** `set_address`,
  `queue_flip`, and visible-TRUE return retryable `NotResident` until
  VidMm reports the backing allocation resident, and latch/queue nothing
  in that case. Commit state never gates them either. **[A]**
- **Visible-FALSE is an idempotent sink.** It always succeeds and blanks;
  repeats are state-identical no-ops, so the guest's 29,920-call
  visible-FALSE retry shape terminates instead of wedging on our status.
  TRUE still needs a resident allocation plus a latched nonzero address
  (the original blink rule). **[A]**
- **Latch only at vblank, completion only after latch.**
  `Presenter::on_vblank_gated` advances the monotonic counter and still
  emits enabled VSYNC notifies while evicted (the head keeps scanning the
  last latched surface [D]), but latches, programs scanout, and retires
  completions only while resident; the pending queue survives the
  eviction and latches at the next resident vblank. **[A]**
- **Teardown restores.** `teardown` resets the source to the exact fresh
  `SourceState` (address cleared, invisible, queues drained, flags
  cleared) and is idempotent; only the monotonic vblank counter survives,
  per the blink rules. **[A]**
- **TDR reset keeps scanout, drops in-flight.** `tdr_reset` discards the
  pending queue and completions (counted in `dropped_storm`) but preserves
  the latched address, visibility, commit, and residency, so the head keeps
  scanning the last latched frame until the rollback blank/teardown runs;
  the session never frees (frees follow channel teardown in
  [`GATE5_ROLLBACK.md`](GATE5_ROLLBACK.md)). **[A]**

**[A]** `D3DDDI_ID_ALL` resolves to source 0 for every session entry
(single-source wiring, same as `commit_ready`). Whether dxgkrnl ever sends
it to the visibility/address DDIs is UNVERIFIED (the guest-bucket test in
`SETVIS_LOOP_ANALYSIS.md` decides); the uniform fold is a model policy so
no unexpected id can wedge the session, and multi-source stays rejected by
the VidPn topology gate. `check_invariants` (visible implies a latched
address, queues bounded) is the terminal-consistency predicate the
permutation test asserts after every event. **[A]**

## S2 registration/residency contract (joint with Stage B plan section 8)

**[A]** The joint kernel-side text lives in the Stage B flip-wiring plan
section 8 (branch `wt/kmd-stageb-plan`; reconciled at `dfe3ac3`, proof/
registration-ready updates at `dedebda`/`d9bd451`/`820daa6`); this
section records the core-side obligations it relies on and is kept
aligned with it. Per-buffer order, PASSIVE_LEVEL under the kernel
`state_lock`: (1) MUTATING VRAM alloc+pin via the segment planner;
(2) MUTATING GMMU map; (3) MUTATING ISO context-DMA bind; (4)
non-mutating core planning plus chain register; (5)
`note_buffer_resident(true)` only after the map and ctxdma are live;
(6) session mirror. Steps 1-3 stay approval-gated and unexecuted; this
ticket is offline only. **[A]**

**[A]** Context-DMA facts from the open headers: class `NV01_CONTEXT_DMA`
is `0x02` (`cl0002.h:42`), alloc params 32 B, bind via
`NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`, `ctrl0002.h:147`) with
`{hChannel}` 4 B; `NV0002_CTRL_CMD_UNBIND_CONTEXTDMA` (`0x20103`) exists
but open nvkms never sends it, so teardown is a bare ctxdma free. Whether
the WDDM/GSP-RM path uses exactly this object shape, which control
allocates it, and what map-for-display-access equivalent accompanies it
remain open (question 1). **[A]**

**[A]** Core side: `plan_registration_backing(alloc, phys_base,
backing_va, format)` derives the chain `ScanoutBacking` (`alloc_id`,
`gpu_va`, `pa`, `size_bytes`, `pitch_bytes`, `format`) from a bound
`ScanoutAlloc`. It pins `format` to `B8G8R8A8` (anything else is
`UnsupportedFormat` until allocation-desc decode lands), rejects a zero
or non-1024-byte-aligned `backing_va` (`NullAddress`/`InvalidAlignment`),
and validates that `phys_base` is 1024-byte-aligned and holds the whole
frame inside the allocation (`OutOfRange`/`Overflow`). Registration is
unique: duplicate `gpu_va`, duplicate `alloc_id`, or overlapping physical
ranges are `AliasedBuffer`, so core first-match resolution and the
kernel's first-match `registered_buffer_at` cannot disagree. A slot
that still holds a backing (or is on screen/in flight) is `BufferInUse`:
a replacement must `unregister_buffer` first, so the certificate/proof
path runs and residency is never inherited by the new backing.
`register_buffer` re-validates pitch/frame and refuses a submit whose
format diverges from the registration (`FormatMismatch`). Residency
enters only through `note_buffer_resident` (registration clears it), and
the facade mirrors the OR over registered slots into the single-source
`ScanoutSession` gate on register and teardown. **[A]**

**[A]** Proof/VA ABA: `unregister_buffer` returns a
`ProofInvalidation { source_id, gpu_va, alloc_id, pa, size_bytes,
generation }` certificate for the retired registration. It clears the
session's latched address when that address named the buffer (forcing
the source invisible) and quarantines the identity: same-VA, same-alloc,
or overlapping-PA registration and same-VA submit answer `ProofPending`
until the kernel clears/publishes its proof chain and calls
`note_proof_cleared(invalidation, ts_ns)` (ts 0 is invalid; stale or
already-consumed certificates answer `StaleProofInvalidation`). The
source id makes the certificate single-consumer per presenter, and the
PA range covers cross-VA physical reuse (the kernel proof key is the
notifier record PA). The clear advances a fence: proven events stamped
at or before it answer `StaleProof` and complete nothing, so unregister
+ same-VA reuse cannot let a stale retrace complete the NEW token. Fence
and event timestamps must come from ONE monotonic clock: `max()` keeps
the fence from regressing, but a future/skewed clear timestamp would
shed legitimate events. `proof_pending` is a `MAX_BUFFERS` array and
fails closed: a lost clear blocks further unregister/registration at
overlapping identities, so the kernel teardown is the sole consumer and
must replay/ack every certificate. The kernel-only `registration_ready`
flag on `VblankChainState` (`note_registration_ready`; sole writer the
C3 executor after steps 4-5, cleared in reverse teardown) is consumed by
the KMD submit predicate; it is kernel-owned and needs no core API.
**[A]**

**[A]** Snapshot interplay (S1b vs S2): the S1a arm seat arms only at a
successful `CommitVidPn` when the 6a gate allows, the affected source is
0/`D3DDDI_ID_ALL`, and `head_state_is_awake` reads awake — not at every
successful commit. The S1b notifier snapshot is NOT seated yet — it waits
on the OQ-W1 offset pin, and this model does not assume it. Registration
and residency refresh the kernel ISR proof snapshot; before a valid
snapshot the proof is fail-closed, and submits complete only with arm,
snapshot, and `registration_ready` live. `note_source_address` stays
bookkeeping-only (the proof address is the flip-chain head, A2). A mode
flush supersedes staged flips deterministically (A7); registration
survives flush/confirm. **[A]**

**[A]** Teardown, every path (drains first, exactly once, stop terminal):
`note_buffer_resident(false)` → `unregister_buffer` (refuses
`BufferInUse` in flight/on screen; returns the `ProofInvalidation`,
clears the session address, quarantines the VA) → kernel clears/publishes
the proof chain (`note_source_address(0)` plus clearing the tracked/
published snapshot) → `note_proof_cleared(invalidation, now_ns)` →
`note_registration_ready(false)` → ctxdma free → GMMU unmap →
unpin/free. Failed start replays the same reverse for completed steps
after channel teardown step 5 (gate-5 rollback); surprise removal is
bookkeeping-only and defers physical frees to RemoveDevice. Chain error
codes stay 0/1/2 (new core rejects map behind 2, with no new NTSTATUS
codes); no new klog tags initially — existing flip/vblank records and
counters suffice. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests only (no VM, no hardware). `present_model/tests.rs`
adds: all 5040 DDI-ordering permutations of the seven events (commit,
residency, address, visible-TRUE, single-plane flip, multi-plane MPO
flip, TDR reset) reach a terminal consistent state (invariants after
every event and a two-vblank settle, program/retire paired and
resident-only, MPO never queued, TDR preserving the latched scanout
while draining in-flight flips, teardown restoring fresh state); a
dedicated TDR-mid-flip test (in-flight flips counted as dropped, no
completion honestly reportable, new flips accepted after); a 1000-call
visible-FALSE storm (source 0 alternating with `D3DDDI_ID_ALL`) where every
call succeeds and post-first state is bit-identical; latch deferral across
an eviction with queue preservation and VSYNC continuity; commit fail-open
(including `D3DDDI_ID_ALL`); teardown restore plus immediate reuse; the
ISO golden vector with every contract rejection; the five-entry C67E
format table; and a VRAM-to-session seam test (invisible-VRAM pinned
allocation, bind, residency-gated queue, latch of the exact allocation
base). `vram_vaspace_model/tests.rs` adds: 1080p pitch/frame sizing with
zero/overflow fail-closed, the arch/layout support matrix, placement rules
(VRAM pinned both segments, GART/flag/alignment rejections), bind-time
geometry validation, the ISO offset contract, and free-to-single-tile
teardown coalescing, plus the shared `ScanoutGeometry::validate` contract
(bind and planner re-validation) and the bounded-grid differential that
keeps `validate_scanout_layout` byte-identical to its pre-refactor 4-Bpp
behavior, and the G5-5d `ScanoutPower` join (D0→D3→D0 for all sleep
kinds, TDR reset/restart, stop/remove matrix, fail-mid-modeset at all 14
forward steps, fail-closed budgets). The S2 core path adds:
`registration_lifecycle_plan_register_resident_teardown` (plan a B8
backing from a bound 1080p allocation, null-VA reject, register
non-resident, submit `NotResident`, resident, submit/latch, unregister
refused in flight and on screen, success after the next latch, retired
VA `ProofPending`), `plan_rejects_non_b8_and_bad_phys_base` (format pin,
misaligned VA/PA, below/above-allocation rejects),
`register_rejects_alias_and_non_b8_format` (duplicate VA/alloc/phys
range, non-B8), `submit_rejects_format_mismatch`,
`unregister_clears_session_and_quarantines_until_proof_clear` (session
address cleared and source hidden, same-VA registration/submit refused,
wrong/zero-ts/double certificate refused, stale pre-clear vblank
`StaleProof` with the fence unchanged, post-clear vblank completes
once), `facade_register_over_occupied_slot_refused` /
`register_over_occupied_slot_refused` (R1 occupied-slot refusal at both
layers, no certificate, replacement starts non-resident),
`pending_proof_rejects_overlapping_pa_across_va` (R2 PA-range
quarantine), `proof_certificate_is_source_scoped` (R3),
`proof_pending_full_fails_closed` (R5), plus
`unregister_refuses_in_flight_and_on_screen` (chain-level refusal then
slot reuse), `unregister_last_buffer_drops_session_residency`, and the
chain-level `register_rejects_aliased_backings` /
`submit_rejects_format_mismatch`. `[V]`

## UNVERIFIED items and open questions (never guess)

1. ISO context-DMA for a WDDM primary on GSP-RM. The RM naming is known
   from the open headers (class `NV01_CONTEXT_DMA` `0x02`, bind control
   `0x20102`, 32 B alloc params; see the S2 section), but whether the
   WDDM/GSP-RM path uses exactly this object, which control allocates it,
   and what map-for-display-access equivalent accompanies it remain
   UNVERIFIED.
2. How `DXGKARG_SETVIDPNSOURCEADDRESS` (`PrimarySegment`,
   `PrimaryAddress`, `hAllocation`) translates to the ISO context-DMA base
   plus offset (segment-relative FB offset? GPU VA? aperture-selected?).
   UNVERIFIED.
3. Whether dxgkrnl ever sends `D3DDDI_ID_ALL` to `SetVidPnSourceVisibility`
   or `SetVidPnSourceAddress`, and its exact blank-retry policy/cadence.
   UNVERIFIED (guest `SetVisC` FAll bucket decides).
4. Whether GA104 windows can fetch block-linear surfaces at all (which
   `SET_STORAGE` programming selects it on C67E). UNVERIFIED; the model
   fails closed to pitch.
5. On-screen color correctness of the five format mappings (in particular
   B8G8R8A8 primaries via 0xCF, R8G8B8A8 via 0xD5, Fp16 via 0xCA).
   UNVERIFIED until a VM run.
6. Required coherency barriers before the first latch of a freshly
   written surface, and the ISO context-DMA cache attributes (if any).
   UNVERIFIED.
7. Flip semaphore / completion-notifier payload, completion ownership, and
   the legal WDDM IRQL for submit/wait on the window channel. UNVERIFIED.
8. Legal pitch range and any alignment above 64 bytes for GA104 windows,
   and surface address alignment above 1024 bytes if any. UNVERIFIED.
9. Whether the WDDM primary must come from the BAR1-visible segment for
   CPU/GDI access even though display fetch does not need it. UNVERIFIED.
10. Reconciling the 1024-byte nvkms offset rule with the repo `evo_window`
    encoder's 256-byte check (proposed follow-up: tighten the encoder).
    UNVERIFIED which one matches GA104 hardware.
11. Live `[VM]`/`[H]` execution of any of the above: none performed;
    offline `[A]`/`[V]` only. UNVERIFIED.
12. Kernel-side mapping of the S2 proof-clear certificate and
    `registration_ready` (the exact `note_source_address(0)`/snapshot
    clear/publish ordering and the C3 executor's write points) is
    UNVERIFIED until the C3b seat lands; the core model and tests define
    only the required semantics. UNVERIFIED.

## See also

- [`SCANOUT_KERNEL_WIRING_SPEC.md`](SCANOUT_KERNEL_WIRING_SPEC.md) — DDI
  wiring, FALSE-loop terminating statuses, and G5-1/G5-2 field
  reconciliation. **[A]**
- [`PRESENT_MODEL.md`](PRESENT_MODEL.md) — blink rules and flip/VSYNC
  mechanics this session builds on. **[A]**
- [`VRAM_VASPACE_MODEL.md`](VRAM_VASPACE_MODEL.md) — segment planner and
  VA allocator the scanout placement rule extends. **[A]**
- [`VIDMM_MODEL.md`](VIDMM_MODEL.md) — paging/eviction model that drives
  the session residency bit. **[A]**
- [`FIRST_MODESET_MODEL.md`](FIRST_MODESET_MODEL.md) — gate-5 rehearsal
  composing the present latch. **[A]**
