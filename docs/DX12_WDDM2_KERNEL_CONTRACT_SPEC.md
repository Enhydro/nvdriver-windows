# DX12 / WDDM 2.x Kernel Contract Spec [A]

> Offline spec only. Evidence tag for the whole document: `[A]` (static
> analysis of public Microsoft documents and this repository at `53cb4966`).
> No VM run, no GPU run, and no hardware result is claimed anywhere below.
> Repository citations are `file:line` on `main` at `53cb4966cf56` (re-grepped
> for this spec). Microsoft citations are public Learn pages, listed in §9.

## 0. Purpose and honesty rule

This spec answers one question: **what does Direct3D 12 need from the kernel-mode
driver (KMD) beyond what this driver does today, stated only from public
Microsoft WDK documentation?**

The binding rule for every rank in §7 is the same:

> **Caps must never overclaim.** A feature that is not implemented must be
> reported as unsupported (cap bit clear, DDI pointer null or returning
> `STATUS_NOT_SUPPORTED`, UMD entry point absent). A `SUCCESS` return that
> silently drops work is a defect, not a feature.

Two registration personalities exist in this repo and must not be conflated:

| Personality | Entry | Claimed version |
|---|---|---|
| Full WDDM (`DxgkInitialize`) | `kernel-wddm/src/dxgk.rs:1395-1479` (table fill) | WDDM 2.6 (`fill_driver_caps_baseline`, `src/nvidia/src/rmapi/mod.rs:1892-1893`; mirrored at `kernel-wddm/src/dxgk.rs:4276-4283`) |
| Display-only (`KMDDOD`, `DxgkInitializeDisplayOnlyDriver`) | `kernel-wddm/src/dxgk/kmdod.rs:98-151` | WDDM 1.0 (`DXGKDDI_WDDMV1`, `kmdod.rs:121,148-149`) |

Everything in §2–§5 concerns the **full WDDM personality**. The display-only
personality is D3D12-irrelevant by construction (no render DDIs at all) [A].

## 1. What D3D12 needs, in one paragraph per layer [A]

D3D12 removed the D3D11-era assumptions that the runtime patches command
buffers and tracks residency per submission. Public WDK docs state the
replacement contract directly:

1. **GPU virtual addressing (WDDM 2.0).** Each process gets a stable GPUVA
   space; the UMD writes GPUVAs into command buffers and manages residency
   explicitly, because physical addresses may move under it [A].
   Source: [GPU Virtual Memory in WDDM 2.0](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-virtual-memory-in-wddm-2-0).
2. **Explicit residency (WDDM 2.0).** Residency is controlled exclusively by a
   device residency requirement list (`MakeResident` / `Evict` / `TrimResidency`
   UMD callbacks), not by per-command-buffer allocation lists [A].
   Source: [Residency Overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/residency-overview).
3. **Virtual contexts and submission (WDDM 2.0).** There is **no**
   `DxgkDdiCreateContextVirtual` KMD DDI. A virtual-addressing context is an
   ordinary `DxgkDdiCreateContext` created with
   `DXGK_CREATECONTEXTFLAGS.VirtualAddressing` set; submission uses
   `DxgkDdiSubmitCommandVirtual` with a DMA buffer referenced by GPUVA
   (`DmaBufferVirtualAddress`) and no patch-location list. The `hContext` in
   `DXGKARG_SUBMITCOMMANDVIRTUAL` is the handle returned from
   `DxgkDdiCreateContext` [A].
   Sources: [DXGK_CREATECONTEXTFLAGS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_createcontextflags),
   [DXGKARG_SUBMITCOMMANDVIRTUAL](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_submitcommandvirtual),
   [GPU Virtual Memory in WDDM 2.0](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-virtual-memory-in-wddm-2-0).
4. **Paging-buffer protocol (WDDM 2.0).** VidMm drives page-table updates,
   TLB flushes, and segment↔system transfers through `DxgkDdiBuildPagingBuffer`;
   the KMD writes real GPU instructions into the paging DMA buffer (or, for
   CPU-virtual page tables, writes the entries directly) [A].
   Source: [DXGKDDI_BUILDPAGINGBUFFER](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_buildpagingbuffer).
5. **Hardware scheduling (HwQueue DDIs from WDDM 2.2; `PresentToHwQueue`
   WDDM 2.5).** The GPU
   schedules queues itself; submission is `DxgkDdiSubmitCommandToHwQueue` and
   progress is reported by monitored fences, not by CPU-side batching [A].
   Sources: [DXGKDDI_CREATEHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_createhwqueue),
   [DXGKDDI_SUBMITCOMMANDTOHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_submitcommandtohwqueue),
   [MCDM guidelines (HwQueue list)](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines).
6. **Monitored fences (WDDM 2.0+).** CPU and GPU engines signal/wait on 64-bit
   fence objects; the GPU-visible signal path is `DxgkDdiSignalMonitoredFence`
   adding an instruction to a DMA buffer [A].
   Sources: [Context Monitoring](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/context-monitoring),
   [DXGKARG_SIGNALMONITOREDFENCE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_signalmonitoredfence).
7. **Honest caps negotiation.** `DXGK_DRIVERCAPS` (incl. `DXGK_VIDMMCAPS`,
   `DXGK_VIDSCHCAPS`), `DXGK_GPUMMUCAPS`, segment descriptors, and node
   metadata are how dxgkrnl learns which of the above the KMD actually does;
   dxgkrnl checks DDI/caps consistency [A].
   Sources: [DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps),
   [DXGK_VIDMMCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps),
   [WDDM 2.1 Features](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features).

Layering caution (a common misreading, stated once here): **reserve/map/free
GPUVA, `MakeResident`/`Evict`, and synchronization-object creation are UMD →
runtime/VidMm services, not KMD DDIs.** The KMD obligations they induce are the
caps bits, the paging protocol, root-page-table binding, and fence submission
below [A]. Sources: [GpuMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpummu-model),
[Residency Overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/residency-overview),
[Context Monitoring](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/context-monitoring).

## 2. GPU virtual addressing: GpuMmu vs IoMmu

### 2.1 Required contract [A]

- Opt in by setting **`VirtualAddressingSupported` plus `GpuMmuSupported`
  or `IoMmuSupported`** in `DXGK_VIDMMCAPS`
  (`DXGK_DRIVERCAPS.MemoryManagementCaps`). This spec follows the struct
  page, which says the two MMU bits "cannot be set at the same time"; note
  the GPUVM overview page conflicts ("opt in to either or both", "a single
  GPU node can support both modes simultaneously") — recorded as a source
  conflict, not resolved here [A]. Supported from WDDM 2.0.
  Source: [DXGK_VIDMMCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps).
- **GpuMmu model:** the GPU has its own MMU and per-process page tables; VidMm
  allocates/grows/frees page tables but the *hardware format is abstracted
  through DDIs*; the UMD assigns GPUVAs (VidMm services), the KMD programs
  entries via `UpdatePageTable` and flushes via `FlushTLB`.
  Sources: [GpuMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpummu-model),
  [DXGK_GPUMMUCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpummucaps).
- **IoMmu model:** CPU and GPU share one address space and CPU page tables;
  system memory only (integrated GPUs). This driver is a discrete GPU, so
  IoMmu is the wrong model and must stay clear.
  Source: [IoMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-model).
- **Caps surface the KMD must fill consistently:**
  `DXGKQAITYPE_GPUMMUCAPS` (`DXGK_GPUMMUCAPS`: flags, `PageTableUpdateMode`,
  `VirtualAddressBitCount`, `PageTableLevelCount`),
  `DXGKQAITYPE_PAGETABLELEVELDESC` (per-level index bits, segment ids, sizes),
  `DXGKQAITYPE_QUERYSEGMENT4` (`PagingBufferSegmentId`, `PagingBufferSize`),
  and `DxgkDdiSetRootPageTable` / `DxgkDdiGetRootPageTableSize` /
  `DxgkDdiMapCpuHostAperture` / `DxgkDdiUnmapCpuHostAperture` when the root is
  resizable or host-aperture mapped [A].
  Sources: [DXGK_GPUMMUCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpummucaps),
  [GpuMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpummu-model).

### 2.2 What the repo does today [A]

- Claims GpuMmu: `MemoryManagementCaps = 0x62` at
  `src/nvidia/src/rmapi/mod.rs:1886-1887` = bit1 `DedicatedPagingEngine` |
  bit5 `VirtualAddressingSupported` | bit6 `GpuMmuSupported`; `IoMmuSupported`
  (bit7) clear. **Mismatch to resolve:** public docs say
  `DedicatedPagingEngine` "is reserved and should be set to zero"
  ([DXGK_VIDMMCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps));
  the repo sets it. Ranked fix R1 in §7.
- `fill_gpu_mmu_caps` (`src/nvidia/src/rmapi/mod.rs:1773-1790`): flags `0x11`
  (`ReadOnlyMemorySupported` bit0 | `CacheCoherentMemorySupported` bit4),
  `PageTableUpdateMode = 0` (CPU-virtual), 47 VA bits, 4 levels, 64K leaf size 0.
  Wired at `kernel-wddm/src/dxgk.rs:4017-4032`.
- `fill_page_table_level_desc` (`src/nvidia/src/rmapi/mod.rs:1798-1815`):
  index bits 9/8/9/9 (level1 = 8), segment 0 (implicit system memory),
  4 KiB tables. Wired at `kernel-wddm/src/dxgk.rs:4034-4055`.
- Segment header/descriptors: `fill_query_segment4_header`
  (`src/nvidia/src/rmapi/mod.rs:1915-1933`, `NbSegment=2`,
  `PagingBufferSegmentId=0`, `PagingBufferSize=64 KiB`) and
  `fill_segment_descriptor4` (`src/nvidia/src/rmapi/mod.rs:1938-1985`); wired
  at `kernel-wddm/src/dxgk.rs:3953-4015`, with a `vram_vaspace_model`
  visible/invisible cross-check log at `kernel-wddm/src/dxgk.rs:3973-3987`.
- Root binding: `dxgk_ddi_set_root_page_table`
  (`kernel-wddm/src/dxgk.rs:5517-5577`) → `wddm_state::set_root_page_table`
  (`src/nvidia/src/wddm_state.rs:514-535`) plus live GSP bind/channel ensure;
  `GetRootPageTableSize` and `Map/UnmapCpuHostAperture` registered at
  `kernel-wddm/src/dxgk.rs:1451-1454`, handlers at `:5579-5629`
  (host-aperture map is pure state bookkeeping,
  `src/nvidia/src/wddm_state.rs:567-595`).
- `PhysicalAdapterCaps` reports `GpuMmuSupported` at
  `kernel-wddm/src/dxgk.rs:4057-4079`; node metadata reports
  `GpuMmuSupported=TRUE` per node (`src/nvidia/src/rmapi/mod.rs:1853-1856`).

### 2.3 Pure models: what they already decide [A]

- `src/nvidia/src/gpu/gmmu_ga10x.rs` — GA10x GMMU **v2**, 5-level
  (`PDE3..PDE0+PTE`), **49 VA bits** (`GA10X_VA_BITS`, `:27`), v2 PTE/PDE
  encoders, `PageTableBuilder`, TLB-invalidate descriptors. This is *not* the
  4-level 47-bit hierarchy the caps writers claim for GB202; the kernel
  paging path uses v3 encoders instead (see §4). The two must not be quoted
  interchangeably.
- `src/nvidia/src/gpu/vram_vaspace_model.rs` — pure segment planner
  (VRAM-visible BAR1 / invisible remainder / sysmem GART) and GPU VA range
  allocator with guard range; sizes are caller-supplied, no artificial caps
  (header `:8-10`). Decides geometry; it is not wired to any VA-reserve DDI
  (there is none — see §1 layering caution).
- `src/nvidia/src/gpu/vidmm_model.rs` — segment/allocation/eviction decisions
  feeding §4/§5.

### 2.4 Missing / partial [A]

- No per-process VA-space ownership in the KMD beyond `set_root_page_table`
  state: multiple concurrent processes/contexts sharing one root, or root
  teardown ordering vs in-flight DMA, is not modelled in `wddm_state`.
- `PageTableUpdateRequireAddressSpaceIdle` is clear while updates are applied
  synchronously in `BuildPagingBuffer` (§4); whether that is safe for a busy
  address space is **OPEN-Q2**.
- 47-bit (caps) vs 49-bit (`gmmu_ga10x`) VA width divergence is undocumented
  in one place; D3D12 `MaxGPUVirtualAddressBitsPerProcess/PerResource` must
  ultimately be derived from the *claimed* 47-bit caps, not the model const.

## 3. Contexts: classic, virtual, and hardware queues

### 3.1 Required contract [A]

- **Virtual context:** `DxgkDdiCreateContext` with
  `DXGK_CREATECONTEXTFLAGS.VirtualAddressing` set (bit 2; "Specifies whether
  the contexts that a driver's DxgkDdiCreateContext function creates use
  virtual addressing", Windows 10+) creates a VA context — there is no
  separate virtual-create KMD DDI or slot (`CreateContextVirtual` exists only
  user-mode-side: `D3DKMTCreateContextVirtual` /
  `pfnCreateContextVirtualCb`). `DxgkDdiSubmitCommandVirtual` submits a DMA
  buffer referenced by `DmaBufferVirtualAddress` with `SubmissionFenceId`,
  node/engine ordinals, and flip flags; its `hContext` is the handle returned
  from `DxgkDdiCreateContext`, and `DmaBufferUmdPrivateDataSize` is the size
  the KMD reported in that create call's `DXGK_CONTEXTINFO`
  (`DmaBufferPrivateDataSize`) [A].
  Sources: [DXGK_CREATECONTEXTFLAGS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_createcontextflags),
  [DXGKARG_SUBMITCOMMANDVIRTUAL](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_submitcommandvirtual),
  [GPU Virtual Memory in WDDM 2.0](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-virtual-memory-in-wddm-2-0).
- **Hardware queues (WDDM 2.2 DDI presence, 2.4 surface):**
  `DxgkDdiCreateHwQueue` / `DestroyHwQueue` / `SubmitCommandToHwQueue`
  (PASSIVE or DISPATCH), plus `DxgkDdiCreateHwContext`/`DestroyHwContext` for
  hardware-scheduling contexts; queue progress is a monitored fence.
  Sources: [DXGKDDI_CREATEHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_createhwqueue),
  [DXGKDDI_SUBMITCOMMANDTOHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_submitcommandtohwqueue),
  [MCDM guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines).
- **Classic context/submit** remains required for non-virtual engines and for
  the paging node; `DxgkDdiPatch` exists for the physical-mode path.
  Source: [DXGKDDI_BUILDPAGINGBUFFER](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_buildpagingbuffer).

### 3.2 What the repo does today [A]

- **Registered:** `CreateContext`/`DestroyContext`
  (`kernel-wddm/src/dxgk.rs:1434-1435`, handler `:5869`, destroy `:6000`),
  `SubmitCommand` (`:1405`, handler `:6277`), `SubmitCommandVirtual`
  (`:1450`, handler `:6359`), `CreateHwContext`/`DestroyHwContext`
  (`:1461-1462`, handlers `:7848`/`:7904`), `CreateHwQueue`/`DestroyHwQueue`/
  `SubmitCommandToHwQueue` (`:1463-1465`, handlers `:5631`/`:5682`/`:5700`),
  `Render` (`:1432`, handler `:4879`), `Patch` (`:1404`, handler `:7280`).
- **VirtualAddressing flag read, then discarded:** `dxgk_ddi_create_context`
  computes `is_va = (arg.flags & 0x4) != 0` (bit 2 =
  `DXGK_CREATECONTEXTFLAGS.VirtualAddressing`, `kernel-wddm/src/dxgk.rs:5951`)
  and then discards it (`let _ = is_va;`, `:5977`): every context, VA or not,
  gets the same legacy `DXGK_CONTEXTINFO` (segment-2 DMA buffer, allocation
  list, `caps = 1` NoPatchingRequired, `:5979-5988`) under a comment stating
  the legacy values are given to every context (`:5973-5976`). There is no
  `CreateContextVirtual` slot to add — the gap is honouring the flag (R3).
  Per-process VA ownership rides on `DxgkDdiCreateProcess`/`DestroyProcess`,
  registered at `kernel-wddm/src/dxgk.rs:1455-1456` (handler `:5030`).
- `SubmitCommandVirtual` (`kernel-wddm/src/dxgk.rs:6359ff`) decodes pre-encoded
  GPFIFO entries from UMD private data and is kept non-blocking by a PASSIVE
  poller thread (`hw_completion_poller`, `:5233-5236`); completion is by
  semaphore poll + `DxgkCbNotifyInterrupt`, not by GPU-written fence alone.
- `SubmitCommandToHwQueue` (`kernel-wddm/src/dxgk.rs:5700-5738`) forwards to
  `wddm_state::submit_gpfifo_work(..., is_hw_queue=true)`
  (`src/nvidia/src/wddm_state.rs:645-697`), which encodes one `GpEntry`, rings
  the doorbell, and enqueues a pending fence interrupt.
- `DxgkDdiPatch` (`kernel-wddm/src/dxgk.rs:7280-7282`) is a no-op `SUCCESS`.
  That is honest **only** under a `NoDmaPatching` claim with zero patch
  locations; combined with the classic `Render` path (§3.3) it needs the
  consistency argument in OPEN-Q4.
- `DxgkDdiRender` (`kernel-wddm/src/dxgk.rs:4879-4902`) writes 16 zero bytes
  and advances the DMA pointer — a behaviour-preserving stub for the
  physical-mode path, correctly not used by the virtual path.

### 3.3 Pure models [A]

- `src/nvidia/src/gpu/submit_model.rs` — GPFIFO ring, fence
  completion/interrupt, preemption, TDR reset, node metadata
  (`lookup_ampere_node`, `:1752`); header maps each piece to its DDI.
- `src/nvidia/src/gpu/hw_queue_model.rs` — WDDM 2.4–3.3 HwQueue/monitored-fence
  scheduler: create/submit/signal, priority bands, TDR plans; explicitly marks
  anything beyond the `dxgk.rs` layout assertions UNVERIFIED (header `:19-21`).
- `src/nvidia/src/wddm_state.rs` — the kernel-side state the handlers mutate:
  contexts (`:364`), hw queues (`:599-633`), `submit_gpfifo_work` (`:645`).

### 3.4 Missing / partial [A]

- `VirtualAddressing` flag honoured in `CreateContext` (R3): VA contexts
  need VA-appropriate `DXGK_CONTEXTINFO` (no allocation/patch lists,
  `DmaBufferPrivateDataSize` honoured at virtual submit), not the legacy
  values every context gets today.
- `DxgkDdiSwitchToHwContextList`: slot 115 (`+0x398`) is reserved
  (`kernel-wddm/src/dxgk.rs:1136-1137`) with no handler [A]. No public
  `DxgkDdiUpdateHwQueue` DDI name exists; the analogous public DDI is
  `DxgkDdiUpdateHwContextState` (R6).
- HwQueue creation does not validate the progress-fence GPUVA against the
  context VA space in the handler (`:5652` passes it through to state only);
  a bogus VA would be stored, not rejected.

## 4. BuildPagingBuffer operations

### 4.1 Required contract [A]

`DxgkDdiBuildPagingBuffer` must write the GPU instruction for the requested
operation into `pDmaBuffer`, advance `pDmaBuffer` past the last byte written,
and return `STATUS_SUCCESS`; it may return
`STATUS_GRAPHICS_INSUFFICIENT_DMA_BUFFER` (needs more space) or
`STATUS_GRAPHICS_ALLOCATION_BUSY`. VidMm then calls `DxgkDdiPatch` (no patch
lists in the virtual path) and `DxgkDdiSubmitCommand` on the paging buffer
[A]. Source: [DXGKDDI_BUILDPAGINGBUFFER](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_buildpagingbuffer).

Operation discriminants (public enum page): `TRANSFER=0`,
`VIRTUAL_TRANSFER=8`, `VIRTUAL_FILL=9`, `UPDATE_PAGE_TABLE=11`,
`FLUSH_TLB=12`, plus fill/discard/physical/map/unmap variants in the same
enum [A]. Source: [DXGK_BUILDPAGINGBUFFER_OPERATION](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_buildpagingbuffer_operation).
With `PageTableUpdateMode = CPU_VIRTUAL` (this driver's claim), page-table
updates are written by the CPU directly into the page-table pages rather than
as GPU DMA — the mode the repo implements [A].

**Progress rule (load-bearing for R2):** `STATUS_GRAPHICS_INSUFFICIENT_DMA_BUFFER`
means VidMm acquires a *new* paging buffer and calls again; the driver records
progress in `MultipassOffset` (initialised to zero, unmodified between
iterations — e.g. last page transferred), and each retry resumes from it.
`STATUS_GRAPHICS_ALLOCATION_BUSY` means VidMm waits for idle and calls again
with `AllocationIsIdle` set. Therefore an `INSUFFICIENT_DMA_BUFFER` return is
honest **only if progress was made** (bytes/pages already emitted into prior
buffers and recorded in `MultipassOffset`, or the whole op fits the new
buffer); a zero-progress repeat loops forever. Likewise `ALLOCATION_BUSY`
with `AllocationIsIdle` set has no documented terminal code — the documented
flow expects the driver to proceed once idle [A].
Source: [DXGKDDI_BUILDPAGINGBUFFER](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_buildpagingbuffer).
Source: [DXGK_GPUMMUCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpummucaps).

### 4.2 What the repo does today [A]

Handler: `dxgk_ddi_build_paging_buffer` (`kernel-wddm/src/dxgk.rs:6046-6275`),
registered at `:1407`. Per-operation behaviour:

| Op | Value | Kernel behaviour today |
|---|---|---|
| `UPDATE_PAGE_TABLE` | 11 | Real: writes v3 PTE/dual-PDE0/PDE entries per level (`:6075-6210`), PD2[3] clobber guard (`:6171-6175`), PD2 patch hook (`:6190-6195`) |
| `FLUSH_TLB` | 12 | Real-ish: synchronous GB202 flush call (`:6211-6228`, `flush_tlb_gb202`) |
| `VIRTUAL_TRANSFER` | 8 | Log only (`:6240-6255`); no DMA written |
| `VIRTUAL_FILL` | 9 | Dead store (`:6229-6239`); no fill written |
| all others (incl. `TRANSFER=0`, discard, physical, map/unmap aperture) | — | Log only (`:6256-6267`) |

Every path then calls `wddm_state::build_paging_op`
(`src/nvidia/src/wddm_state.rs:540-563`, which only specially handles
`UPDATE_PAGE_TABLE` with a process handle the kernel passes as `0`) and
returns `NtStatus::SUCCESS` (`kernel-wddm/src/dxgk.rs:6269-6274`).

**Honesty defects to fix (R2/R4), split by form:**

1. *DMA-form ops* (transfer/fill/discard/physical/map — everything except
   CPU-virtual `UPDATE_PAGE_TABLE`): `SUCCESS` is returned although nothing
   was written into `pDmaBuffer` and it was never advanced — a silent-drop
   success, exactly what §0 forbids. The documented advance rule ("update
   `pDmaBuffer` to point past the last byte written, then return
   `STATUS_SUCCESS`") applies to this form [A].
2. *CPU_VIRTUAL `UPDATE_PAGE_TABLE`*: entries are written CPU-side
   (`:6112-6210`) and zero DMA bytes is legitimate in this mode, so defect 1
   does **not** apply to the v3 path — the §7 "OK" row and this defect list
   are consistent once the forms are split. (A CPU-virtual op that needs
   more room than the buffer has is not expected: no DMA is emitted.)
3. A bare code swap to `STATUS_GRAPHICS_INSUFFICIENT_DMA_BUFFER` for ops the
   driver cannot emit at all would **loop forever** (VidMm retries with a new
   buffer; zero progress in `MultipassOffset`). R2 therefore lands only
   together with the progress rule in §4.1 or remains blocked-on-R4.
4. `PAGING_OPS` counting (`:6058`) masks `operation & 15`, so ops ≥16 alias.

### 4.3 Pure model [A]

`src/nvidia/src/gpu/vidmm_model.rs` already decides all twelve operation
kinds (`PagingOpKind`, `:597-610`; `PagingOpRequest`, `:613-696`) and
translates them to deterministic plans (`translate_paging_op`, `:1465`):
physical transfers via `NVC6B5` CE descriptors (`:33-47`), page-table writes
via `gmmu_ga10x`, TLB-invalidate descriptors, eviction steps. **The model is
complete; the kernel handler does not consume its plans for transfer/fill/
discard ops.** Wiring model→handler is a smaller step than writing new logic
(R4). Note the model header deliberately excludes unverified numeric
discriminants beyond 8/9/11/12 (`vidmm_model.rs:11,19-20`) — keep that
discipline in the handler.

## 5. Synchronization: monitored fences and sync objects

### 5.1 Required contract [A]

- A monitored fence object (64-bit value, WDDM 2.0 feature) is created by the
  runtime via the UMD `pfnCreateSynchronizationObject2Cb`; the KMD-facing
  halves are: GPU signal adds an instruction to a DMA buffer
  (`DxgkDdiSignalMonitoredFence`, whose args page lists a Windows 10 1809
  minimum — version the DDI, not the fence-object concept, accordingly),
  args carry `hHwQueue`, monitored-fence GPUVA/value/CPUVA), CPU signal and
  waits go through runtime callbacks, and fence progress must be observable
  at the CPUVA for polling [A].
  Sources: [Context Monitoring](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/context-monitoring),
  [DXGKARG_SIGNALMONITOREDFENCE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_signalmonitoredfence).
- `DxgkDdiQueryCurrentFence` reports the last completed fence per node/engine
  for recovery and scheduling decisions [A] (DDI in `DRIVER_INITIALIZATION_DATA`).

### 5.2 What the repo does today [A]

- `dxgk_ddi_signal_monitored_fence` (`kernel-wddm/src/dxgk.rs:5740-5773`,
  registered `:1477`): **writes the value directly to the CPUVA from the
  PASSIVE handler** (`:5756-5764`) and advances `wddm_state` timeline
  (`:5768-5770`; `signal_monitored_fence`, `src/nvidia/src/wddm_state.rs:699-712`).
  It does **not** add a GPU instruction to a DMA buffer — the documented KMD
  duty. The CPUVA write makes CPU polling work even when no GPU work ran,
  which masks missing GPU-side signalling (see OPEN-Q5).
- `dxgk_ddi_query_current_fence` (`kernel-wddm/src/dxgk.rs:7499ff`, registered
  `:1415`) exists.
- No `DxgkDdiCreateSynchronizationObject` / `SignalSynchronizationObject` /
  `WaitSynchronizationObject` KMD DDIs are registered (no slots/handlers);
  sync-object creation itself is a UMD-callback surface (§1), and the repo UMD
  has no monitored-fence creation path [A].
- `DxgkDdiPresentToHwQueue` (`kernel-wddm/src/dxgk.rs:5010-5028`, registered
  `:1478`) honestly returns `STATUS_NOT_SUPPORTED` with a comment explaining
  the previous fake-success defect (`:5002-5009`). This is the correct pattern
  to copy for §4.

### 5.3 Pure models [A]

- `src/nvidia/src/gpu/sync_timeline.rs` (106 lines) — `SyncTimeline` with
  waiter registration/advance over a semaphore-surface class model; small but
  it is the timeline `wddm_state` actually advances.
- `src/nvidia/src/gpu/hw_queue_model.rs` — `MonitoredFenceState` (`:128`),
  `signal_monitored_fence` modelling the DMA-payload form (`:711-714`):
  the model already distinguishes "instruction in DMA buffer" from the
  kernel's direct CPUVA write. Kernel adoption of the model form is R5.

## 6. Residency, eviction, and caps negotiation

### 6.1 Required contract [A]

- Residency is owned by the device residency requirement list:
  UMD `MakeResident` adds (refcounted), `Evict` removes, `TrimResidency` is
  called by VidMm when the UMD must shrink its list. The KMD feels residency
  only as `BuildPagingBuffer` transfer/discard operations and allocation
  lifetime [A].
  Source: [Residency Overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/residency-overview).
- `DXGK_DRIVERCAPS` must be internally consistent: `WDDMVersion` gates which
  DDIs dxgkrnl will call; `SchedulingCaps` bits gate preemption/cancel calls
  (`CancelCommandAware` ⇒ dxgkrnl may call `DxgkDdiCancelCommand`);
  `DXGK_PHYSICALADAPTERCAPS.PagingNodeIndex` must name a real paging node —
  note `DXGK_VIDMMCAPS.PagingNode` is WDDM 1.x-only ("In WDDM 2.x,
  PagingNode was moved to DXGK_PHYSICALADAPTERCAPS"), so auditing the
  VIDMMCAPS field at claimed WDDM 2.6 audits a dead field [A].
  Sources: [DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps),
  [DXGK_VIDSCHCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidschcaps),
  [DXGKDDI_CANCELCOMMAND](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_cancelcommand).
- Feature level / shader model are **UMD/DXGI-reported**, not KMD caps:
  D3D12 feature support is queried via `ID3D12Device::CheckFeatureSupport`
  (`D3D12_FEATURE_DATA_*`), and the UMD's supported DDI versions bound what
  the runtime will ask for [A].
  Sources: [D3D12_FEATURE](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_feature),
  [D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_gpu_virtual_address_support),
  [WDDM 2.1 Features](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features).

### 6.2 What the repo does today [A]

- `fill_driver_caps_baseline` (`src/nvidia/src/rmapi/mod.rs:1862-1909`):
  `SchedulingCaps = 0x1d` (`:1884-1885` = MultiEngineAware | PreemptionAware |
  NoDmaPatching | CancelCommandAware), `MemoryManagementCaps = 0x62`
  (`:1886-1887`, §2.2 mismatch), `PagingNode = 2` (`:1888-1889`, dead field
  at WDDM 2.x per §6.1 — the live surface `PagingNodeIndex = 2` is already
  set in `PhysicalAdapterCaps` at `kernel-wddm/src/dxgk.rs:4073-4074`, so
  R1's audit targets that handler, not the VIDMMCAPS field),
  `FlipCaps = 0x2 FlipOnVSyncMmIo` (`:1883`; the `:1877-1881` comment
  records a VM failure with `FlipCaps = 0` — a repo-record claim this `[A]`
  spec does not re-verify), `WDDMVersion = 0x2600` (`:1892-1893`),
  preemption granularity DMA-buffer-boundary (`:1894-1899`),
  `SupportNonVGA`/`SupportSurpriseRemoval` (`:1900-1907`).
  `PreemptionAware`/`CancelCommandAware` are claimed while
  `DxgkDdiPreemptCommand`/`CancelCommand` handlers exist as registered slots
  (`kernel-wddm/src/dxgk.rs:1406`, `:1445`) whose budgets are modelled in
  `submit_model`/`hw_queue_model` — the claim must be re-audited against real
  preemption behaviour before any D3D12 enablement (R2).
- Extended caps: `fill_wddm_ext_caps` (`src/nvidia/src/rmapi/mod.rs:1819-1826`,
  returns `0xb`) exists but has **no caller** in `dxgk.rs` (grep: definition
  only); its `0xb` value rests on a base comment claiming live `[O]`
  verification on stock hardware (`rmapi/mod.rs:1817-1818`) — an inherited
  repo-record tag this `[A]` spec does not re-verify (see OPEN-Q3); `KmdWddmCaps` wire type exists
  (`src/common/abi/src/wddm.rs:1382-1383,2010`) unwired. Hardware-scheduling
  extended caps are therefore neither claimed nor denied cleanly today.
- Query surface: `QueryAdapterInfoType` enum
  (`src/common/abi/src/wddm.rs:84-104`) covers DriverCaps, segments,
  GpuMmuCaps, PageTableLevelDesc, PhysicalAdapterCaps, perf data,
  WddmDeviceCaps; unknown types return `STATUS_NOT_SUPPORTED`
  (`kernel-wddm/src/dxgk.rs:4287`). `DisplayDriverCapsExt` returns 0
  (`:4082-4090`) — honest.
- Residency: no `MakeResident`/`Evict`/`TrimResidency` anywhere in the repo
  (grep: zero hits, incl. UMD). Eviction exists only as the pure
  `vidmm_model` LRU decision (`vidmm_model.rs:5`) and discard-content plans
  that the kernel §4 path currently logs-and-succeeds.
- UMD feature reporting: `umd/nvdriver-umd/src/lib.rs:85-90` advertises DDI
  supported versions `{D3D11_0, D3D10_1, D3D10_0}` only; `pfnGetCaps` test
  surface returns 0/0/7 for types 128/129/130 and `DXGI_ERROR_UNSUPPORTED`
  otherwise (`:92-115`). No `D3D_FEATURE_LEVEL_12_*` claim exists anywhere
  (grep: zero hits). **Correct today** — but it also means no D3D12 device can
  be created through this UMD yet.

### 6.3 Pure models [A]

- `vidmm_model` §4.3 (LRU eviction among unpinned allocations).
- `submit_model` (preemption/TDR plans behind the SchedulingCaps claims).
- `vram_vaspace_model` §2.3 (segment budgets behind `PagingNode`/segments).

## 7. Status table and ranked smallest honest steps

Status key: `OK` = implemented and caps-consistent on paper [A];
`PARTIAL` = exists but incomplete/inconsistent; `STUB` = registered but
discards work; `MISSING` = absent (must stay unclaimed).

| D3D12 feature | WDDM requirement | Status |
|---|---|---|
| GPUVA contexts | `VirtualAddressingSupported`+`GpuMmuSupported` caps | PARTIAL (§2.2 reserved-bit mismatch) |
| GPUVA translate | `DXGK_GPUMMUCAPS` + `PAGETABLELEVELDESC` | PARTIAL (47-bit caps vs 49-bit model) |
| VA page-table programming | `BuildPagingBuffer UPDATE_PAGE_TABLE` (CPU-virtual) | OK (v3 path) |
| TLB maintenance | `BuildPagingBuffer FLUSH_TLB` | PARTIAL (sync flush call only) |
| VA transfers/fills | `BuildPagingBuffer VIRTUAL_TRANSFER/FILL`, `TRANSFER` | STUB (logs, returns SUCCESS) |
| Root page table | `SetRootPageTable`/`GetRootPageTableSize` | PARTIAL (single-root state) |
| Virtual contexts | `CreateContext` + `DXGK_CREATECONTEXTFLAGS.VirtualAddressing` | PARTIAL (flag read+discarded, dxgk.rs:5951) |
| Virtual submit | `DxgkDdiSubmitCommandVirtual` | PARTIAL (poller completion) |
| Classic submit/patch | `SubmitCommand` + `Patch` | STUB (`Patch` no-op SUCCESS) |
| Hardware queues | `Create/Destroy/SubmitToHwQueue`, `CreateHwContext` | PARTIAL (no `UpdateHwContextState`) |
| HwQueue present | `DxgkDdiPresentToHwQueue` | MISSING (honest NOT_SUPPORTED) |
| Monitored fences (GPU signal) | `DxgkDdiSignalMonitoredFence` adds DMA instruction | PARTIAL (direct CPUVA write instead) |
| Fence query | `DxgkDdiQueryCurrentFence` | OK |
| Residency/eviction (UMD) | `MakeResident`/`Evict`/`TrimResidency` callbacks | MISSING (correctly unclaimed) |
| Eviction execution (KMD) | discard/transfer paging ops | STUB (§4) |
| Scheduling caps | `DXGK_VIDSCHCAPS` vs real preempt/cancel | PARTIAL (claims exceed proof) |
| Extended WDDM caps | HwSch etc. query types | MISSING (writer dead code) |
| D3D12 feature level | UMD `CheckFeatureSupport` surface | MISSING (honest: max D3D11_0 DDI) |

Ranked steps (smallest first; each keeps caps honest until it lands):

- **R1 — Caps de-overclaim audit (one commit, no behaviour change).**
  Clear reserved `DedicatedPagingEngine` bit1 in `0x62`
  (`src/nvidia/src/rmapi/mod.rs:1887` → `0x60`) or record a cited reason;
  re-audit `SchedulingCaps 0x1d` bits against handler reality and clear any
  bit whose DDI cannot honour it. Proof: existing caps unit test at
  `src/nvidia/src/rmapi/mod.rs:3367-3417` updated + `cargo test` caps tests.
- **R2 — Fail-closed paging ops, only with progress (small, blocked-on-R4
  for DMA-form ops).** In `dxgk_ddi_build_paging_buffer`, a DMA-form op that
  cannot emit must **not** return bare `SUCCESS`. But
  `STATUS_GRAPHICS_INSUFFICIENT_DMA_BUFFER` alone loops forever (VidMm
  retries with a new buffer): per §4.1 it may only be returned after making
  progress recorded in `MultipassOffset` (or when the whole op fits the new
  buffer), and `ALLOCATION_BUSY` only when the allocation is genuinely busy
  (never when `AllocationIsIdle` is set — no documented terminal code).
  So R2 lands as: (a) now — count ops without `& 15` aliasing and restrict
  `SUCCESS` to ops actually emitted (CPU-virtual `UPDATE_PAGE_TABLE`
  exempt, §4.2); (b) with R4 — real emission + `MultipassOffset` progress,
  after which `INSUFFICIENT_DMA_BUFFER` becomes reachable honestly. Proof:
  host test over a fake arg block asserting per-op status *and*
  `MultipassOffset` progression across simulated retries (mirror existing
  `wddm_state` tests, `src/nvidia/src/wddm_state.rs:891ff`).
- **R3 — Honour `VirtualAddressing` in `CreateContext` (small-medium).**
  No new DDI/slot exists to add. In `dxgk_ddi_create_context`
  (`kernel-wddm/src/dxgk.rs:5869ff`): stop discarding `is_va` (`:5951`,
  `:5977`); for VA contexts return a `DXGK_CONTEXTINFO` without legacy
  allocation/patch lists (`caps` bits per the public `DXGK_CONTEXTINFO`
  page) and with a `DmaBufferPrivateDataSize` that `SubmitCommandVirtual`
  honours; per-process ownership via the already-registered
  `CreateProcess`/`DestroyProcess` (`:1455-1456`). Until this lands, VA
  contexts silently get legacy physical-mode context info — the current
  PARTIAL. Proof: host test asserting `context_info` differs by flag bit;
  existing `DxgkArgCreateContext` layout asserts (`:424-428`).
- **R4 — Wire `vidmm_model` plans into the paging handler (medium).** Consume
  `translate_paging_op` output: emit CE transfer/fill descriptors into
  `pDmaBuffer`, advance it, honour insufficient-buffer. Proof:
  `vidmm_model`/`engine_push_model` existing tests +
  `SimGpuPlatform` execution (`src/nvidia/src/gpu/sim_gpu_model/tests.rs:130,652`).
- **R5 — SignalMonitoredFence DMA form (medium).** Append the fence-signal
  instruction to the DMA buffer (model form,
  `src/nvidia/src/gpu/hw_queue_model.rs:711-714`) and keep the CPUVA write as
  the GPU-visible store only. Proof: `hw_queue_model` tests
  (`tests.rs:30`) + fuzz sequence (`src/nvidia/tests/fuzz_models.rs:3270ff`).
- **R6 — HwQueue validation + `UpdateHwContextState` (medium).** Validate
  progress-fence GPUVA at create; wire `DxgkDdiUpdateHwContextState`
  (the public WDDM 2.3+ DDI; there is no `DxgkDdiUpdateHwQueue`) or keep
  its slot null. Proof: `hw_queue_model` hostile-sequence fuzz.
- **R7 — UMD residency surface (large, UMD-owned).** `MakeResident`/`Evict`/
  `TrimResidency` with refcounting per Residency Overview; only then may
  D3D12 residency be claimed. Proof: UMD state-tracker tests (`docs/UMD_STATE_TRACKER.md`).
- **R8 — D3D12 UMD device (largest).** Advertise a D3D12 DDI version and
  `D3D12_FEATURE_DATA_*` (incl. GPUVA bits derived from the 47-bit caps)
  only after R3–R7. Proof: DXGI `CheckFeatureSupport` mock tests; no FL claim
  before then.

## 8. Offline proofs (what can be shown without hardware) [A]

- Layout/caps: `size_of`/`offset_of!` asserts (`wddm.rs:1622ff`,
  `dxgk.rs:1201ff,1292ff,1345`) and caps-writer tests (`rmapi/mod.rs:3367ff`).
- Model behaviour: `vidmm_model` paging tests
  (`src/nvidia/src/gpu/vidmm_model/tests.rs:292-337`), `hw_queue_model`
  tests, `fuzz_models.rs` hostile hw-queue sequences (`:3270ff`), fuzz
  coverage closers over `wddm_state` (`fuzz_coverage_closers.rs:3144ff`).
- End-to-end oracle: `SimGpuPlatform` fake-GPU runs
  (`src/nvidia/src/gpu/sim_gpu_model/tests.rs:130,652`) and first-workload
  model (`src/nvidia/tests/first_workload.rs:30-60`) — these prove *model*
  consistency only, never silicon behaviour.
- Gate: `tools/validate_all.ps1` per repo rules before any load attempt.
  None of these substitute for a VM run, and this spec claims none.

## 9. OPEN questions (never guess; each blocks its rank until answered)

- **OPEN-Q1:** Is bit1 `DedicatedPagingEngine` in `0x62`
  (`rmapi/mod.rs:1886-1887`) load-bearing for current dxgkrnl behaviour
  (like the recorded `FlipCaps` case at `:1877-1881`), or a stale reserved
  bit that can simply be cleared (R1)?
- **OPEN-Q2:** With `PageTableUpdateRequireAddressSpaceIdle` clear, is
  synchronous CPU-virtual `UpdatePageTable` + immediate flush safe while
  engines execute in that address space, or must the bit be set (letting
  VidMm idle the space)? See [DXGK_GPUMMUCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpummucaps).
- **OPEN-Q3:** Which `DXGKQAITYPE_*` numbers carry the WDDM 2.7+/3.x extended
  caps (`fill_wddm_ext_caps` returns `0xb` with no caller,
  `rmapi/mod.rs:1817-1826`)? Do not wire until the public query-type page
  confirms numbering and layout.
- **OPEN-Q4:** Is no-op `DxgkDdiPatch` (`dxgk.rs:7280-7282`) consistent with
  `NoDmaPatching` on *all* paths dxgkrnl can still take (classic `Render`
  writes a real DMA pointer at `:4894-4899`), or must `NoDmaPatching` be
  cleared until the classic path is retired?
- **OPEN-Q5:** Does any current consumer depend on the handler-side CPUVA
  write in `SignalMonitoredFence` (`dxgk.rs:5756-5764`) succeeding before GPU
  execution? R5 must preserve observable polling semantics or consumers break.
- **OPEN-Q6:** What is the correct page-table hierarchy source of truth per
  arch — 47-bit/4-level caps writers (GB202) vs 49-bit/5-level
  `gmmu_ga10x` (GA10x) — and which encoders may the shared
  `BuildPagingBuffer` handler call per arch without silent mis-encoding?

## 10. Microsoft sources used (public only) [A]

- [GPU Virtual Memory in WDDM 2.0](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-virtual-memory-in-wddm-2-0)
- [GpuMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpummu-model)
- [IoMmu Model](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-model)
- [DXGK_VIDMMCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps)
- [DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)
- [DXGK_VIDSCHCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidschcaps)
- [DXGK_GPUMMUCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpummucaps)
- [DXGKDDI_BUILDPAGINGBUFFER](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_buildpagingbuffer)
- [DXGK_BUILDPAGINGBUFFER_OPERATION](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_buildpagingbuffer_operation)
- [DXGKARG_SUBMITCOMMANDVIRTUAL](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_submitcommandvirtual)
- [DXGK_CREATECONTEXTFLAGS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_createcontextflags)
- [DXGK_PHYSICALADAPTERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_physicaladaptercaps)
- [DXGKDDI_CREATECONTEXT](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_createcontext)
- [DXGKDDI_UPDATEHWCONTEXTSTATE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_updatehwcontextstate)
- [DXGKDDI_CREATEHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_createhwqueue)
- [DXGKDDI_SUBMITCOMMANDTOHWQUEUE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_submitcommandtohwqueue)
- [DXGKARG_SIGNALMONITOREDFENCE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_signalmonitoredfence)
- [Context Monitoring](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/context-monitoring)
- [Residency Overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/residency-overview)
- [WDDM Driver and Feature Caps](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-driver-and-feature-caps)
- [WDDM 2.1 Features](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-2-1-features)
- [MCDM Implementation Guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines)
- [D3D12_FEATURE](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_feature)
- [D3D12_FEATURE_DATA_GPU_VIRTUAL_ADDRESS_SUPPORT](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_feature_data_gpu_virtual_address_support)
- [D3D12 Residency](https://learn.microsoft.com/en-us/windows/win32/direct3d12/residency)



