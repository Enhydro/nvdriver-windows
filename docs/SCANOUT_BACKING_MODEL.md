# Scanout Backing Model: Pinned VRAM + GMMU for the ISO Context DMA

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`scanout_backing/`](../src/nvidia/src/gpu/display/scanout_backing/mod.rs) (with [`scanout_backing/tests.rs`](../src/nvidia/src/gpu/display/scanout_backing/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free composition of [`VidMmModel`](../src/nvidia/src/gpu/vidmm_model.rs) (allocation, pinning, eviction) with [`ScanoutSession`](../src/nvidia/src/gpu/display/present_model.rs) (DDI-order residency gate, G5-5). The EVO ISO context DMA reads the scanout surface from VRAM, so the backing store must be a *resident, pinned, non-evictable* VRAM allocation, 4 KiB VA-aligned, GMMU-mapped with the video aperture, and sized/pitched per the ISO contract. **[A]**

## What G5-5 Requires (`[A]`)

**[A]** The requirements below are restated from the G5-5 models, which are the authority; this module only proves the VRAM/GMMU side satisfies them:

- `program_iso_params` (`present_model.rs:535-561`): ISO offset 1024-byte aligned below 2^40; pitch 64-byte aligned with units `1..=0x1fff` covering the row (`width * 4` for 32-bit pixels); nonzero context-DMA handle. **[A]**
- `ScanoutSession` (`present_model.rs:563-686`): `set_address` / flip / visible-TRUE fail closed with `NotResident` unless the backing allocation is resident (`note_resident`), retryable once VidMm pages it back in; visible-FALSE is an idempotent sink; `on_vblank_gated` defers the latch while evicted. **[A]**
- `plan_scanout` (`scanout_plan.rs:76-132`): needs a nonzero display-accessible `gpu_va` plus a validated pitch; allocation bounds and address mapping belong to the caller — this module is that caller-side mapping. **[A]**

## Model Components

- **Layout validation (`[A]`):** `validate_scanout_layout` enforces the ISO pitch/size contract before allocating anything: 64-byte pitch alignment, units `1..=0x1fff`, `pitch >= width * 4`, `size >= pitch * height`, 4 KiB size granularity. Rejections are fail-closed (`InvalidPitch`/`InvalidSize`) and allocate nothing. **[A]**
- **Pinned VRAM backing (`[A]`):** `back_scanout_surface` allocates `pinned: true, evictable: false` VRAM with 4 KiB alignment and no system fallback (the ISO engine reads VRAM, so a sysmem fallback would be a silent functional failure), checks the VA (nonzero, 4 KiB-aligned) and the ISO offset (`gpu_va - iso_base`, 1024-byte aligned, below 2^40), maps it through the caller-supplied `mapper` seam with the video aperture, and only then marks the session source resident. A mapper failure frees the allocation again, so no pinned-but-unmapped VRAM can leak. **[A]**
- **Ordered teardown (`[A]`):** `release_scanout_surface` unmaps first (via `unmapper`), then frees the VRAM allocation, then clears session residency — so no flip can name the VA after the unmap. **[A]**
- **Residency proof (`[A]`):** `is_scanout_resident` returns true only when the session flag is set *and* the VidMm record is in-use, pinned, non-evictable, and resident. Both models must agree; either side alone is insufficient. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`scanout_backing/tests.rs`](../src/nvidia/src/gpu/display/scanout_backing/tests.rs) verify the happy path (1920x1080 XRGB: pinned non-evictable VRAM record, real v2-GMMU video-aperture mapping walk-verified, session `set_address`/`set_visibility` open), every layout/VA/offset rejection allocates nothing, eviction pressure (10 MiB of evictable fillers + ~8 MiB scanout in 16 MiB VRAM forces real evictions; `pick_eviction_victim` never returns the scanout id), mapper-failure cleanup (no leaked record, session stays non-resident), release ordering (unmap recorded with exact VA/size, record gone, gate closed), and the evict/re-resident retry path (`NotResident` on flip while evicted, gate reopens on `note_resident(true)` without rebuilding). **[V]**

## G5-1 / G5-5 ISO Join (`scanout_iso_join.rs`)

**[A]** [`scanout_iso_join/`](../src/nvidia/src/gpu/display/scanout_iso_join/mod.rs) (with [`scanout_iso_join/tests.rs`](../src/nvidia/src/gpu/display/scanout_iso_join/tests.rs)) joins this module's `ScanoutBacking` with the G5-5 `ScanoutAlloc` placement record (`vram_vaspace_model.rs`) and the G5-1 `IsoCtxDma` whole-VRAM descriptor (`evo_channel_model.rs`, `DMA_TARGET_VRAM`/`DMA_ACCESS_RDWR`). `bind_iso_scanout` verifies, in order: same physical bytes (`alloc.base == backing.pa`), backing fits the allocation, pitch agreement plus the 64-byte ISO rule, ISO target VRAM with read/write access, containment in `[iso.start, iso.limit]` with a 1024-byte aligned sub-2^40 offset (`iso_offset_from`), and residency in both the alloc record and the DDI session. It returns the exact ISO programming payloads (`offset_units = offset >> 8`, `pitch_units = pitch >> 6`). The VRAM-only rule is the D1-consistent choice: the ISO engine reads device VRAM, so the incoherent-sysmem trap from `GATE5_READINESS_REVIEW.md` D1 (`pbTargetAperture` 2 instead of `PHYS_PCI_COHERENT` 3 on a CPU-cached snooped pushbuffer) cannot arise on the scanout path. Ampere/C67E `SET_OFFSET` only; Blackwell CA7E is out of scope. **[A]**

## UNVERIFIED Items

- Live ISO context-DMA fetch from the mapped VRAM, EVO window programming timing, and vblank-latch behavior on real display hardware are UNVERIFIED (`[VM]`/`[H]`). **[A]**
- Blackwell scanout uses the CA7E aperture path (`encode_ca_window`) rather than the ISO ctxdma path; this module's aperture proof is demonstrated through the v2 video-aperture mapper, with the arch GMMU builder supplied by the caller. **[A]**
- Per-SKU VRAM carve-out sizes and firmware GSP-RM residency interactions are UNVERIFIED. **[A]**
