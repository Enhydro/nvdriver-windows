# RTX 3070 WDDM desktop scanout contract

This note defines the evidence-backed boundary for the next scanout implementation. It is not evidence that the current miniport displays desktop pixels on the RTX 3070. The current bring-up notes report that `DxgkDdiPresent` advances its DMA cursor with a NOP, `SetVidPnSourceAddressMpo3` does not receive a real source allocation address in the current stub, and the inherited firmware frame remains on screen (`HANDOFF.md`, runs #145–#149).

Evidence labels used here:

- **documented** — stated by Microsoft WDK documentation.
- **verified from repo** — present in code, compile-time layout assertions, or recorded repo evidence. This label does not imply Windows runtime verification.
- **unverified** — requires selected-WDK layout confirmation, further REA, or a disposable VM trace.

## 1. Paging updates are not a generic allocation-to-CPU mapping API

### WDK contract

`DXGK_OPERATION_UPDATE_PAGE_TABLE` is operation value 11 (**documented**). The WDK's `DXGK_BUILDPAGINGBUFFER_UPDATEPAGETABLE` supplies the allocation handle, page-table address, PTE array, start index/count, update mode, process handle, allocation byte offset, and first PTE virtual address. `hAllocation` is the KMD allocation handle returned from `DxgkDdiCreateAllocation`; `AllocationOffsetInBytes` identifies the first page relative to that allocation, and the pages in one update are sequential in allocation space but need not be physically contiguous (**documented**). The PTE array describes entries being installed; the update is requested so the KMD can build the GPU page-table update command. It does not grant a CPU virtual mapping of those pages.

### x64 layout used by this repository

The following offsets are **verified from repo** in `kernel-wddm/src/dxgk.rs` (`DxgkArgBuildPagingBuffer`, `DxgkBuildPagingUpdatePageTable`, `DxgkPte`) and its compile-time assertions. The payload offset is relative to `DXGKARG_BUILDPAGINGBUFFER`; update fields are relative to the start of its union member.

| Structure / offset | Field | Size / note |
|---|---|---|
| `DXGKARG_BUILDPAGINGBUFFER +0x1c` | `Operation` | `u32`; 11 is `UPDATE_PAGE_TABLE` |
| `DXGKARG_BUILDPAGINGBUFFER +0x28` | operation union payload | update member begins here |
| update `+0x00` | `PageTableLevel` | `u32` |
| update `+0x08` | `hAllocation` | pointer-sized KMD allocation handle |
| update `+0x10` | `PageTableAddress` | two 64-bit slots in the repo representation; meaning depends on `UpdateMode` |
| update `+0x20` | `pPageTableEntries` | pointer to `DXGK_PTE` entries |
| update `+0x28` | `StartIndex` | `u32` |
| update `+0x2c` | `NumPageTableEntries` | `u32` |
| update `+0x34` | `Flags` | `u32` |
| update `+0x38` | `DriverProtection` | `u64` |
| update `+0x40` | `AllocationOffsetInBytes` | `u64` |
| update `+0x48` | `hProcess` | pointer-sized KMD process handle |
| update `+0x50` | `UpdateMode` | `u32` |
| update `+0x58` | `pPageTableEntries64KB` | pointer |
| update `+0x60` | `FirstPteVirtualAddress` | `u64` |
| `DXGK_PTE +0x00` | `Flags` | `u64` |
| `DXGK_PTE +0x08` | `PageAddress` | `u64`; interpretation is governed by the PTE encoding / update mode |
| `DXGK_PTE` size | — | `0x10` bytes |
| update member size | — | `0x68` bytes |
| `DXGKARG_BUILDPAGINGBUFFER` size | — | `0x140` bytes |

The field list and update-mode meanings are **documented** by [DXGK_BUILDPAGINGBUFFER_UPDATEPAGETABLE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_updatepagetable). The numeric offsets above are **verified from repo**, not a claim that Microsoft Learn publishes those offsets. Confirm them against the exact Windows 11 WDK header in the Cycle 2 environment before changing ABI code.

### Safe primary-surface page handling

1. **verified from repo:** associate a paging update with an allocation only through its KMD `hAllocation` wrapper and allocation-relative offset. Current `BuildPagingBuffer` consumes update entries to construct GPU GMMU state; it does not retain a CPU mapping of a primary surface.
2. **documented:** `PageTableAddress` interpretation varies with `UpdateMode` (CPU virtual, GPU virtual, or GPU physical); the paging process initialization case uses CPU virtual page tables and requires immediate update. `pPageTableEntries` is input data for the update. Do not treat the page-table address as the primary surface address.
3. **unverified:** the exact `DXGK_PTE.PageAddress` encoding for the RTX 3070's WDDM configuration must be checked against the selected WDK and this driver's generation-specific PTE encoder. Do not label it a PFN or shift it into a physical address until that is established.
4. **documented invariant:** a CPU copy needs a CPU mapping whose lifetime and access rights are explicitly established by the applicable allocation/MDL contract. A GPU PFN or GPU virtual address alone is not a CPU pointer. Do not dereference a user VA, GPU VA, or physical address as a kernel VA.
5. **unverified implementation choice:** prefer a valid system-space mapping derived from the locked/pinned allocation or a correctly managed MDL, with explicit map/unmap and residency synchronization. Do not use `MmMapIoSpace` to map ordinary RAM PFNs; it is for device memory resources. Keep pageable mapping/copy work out of DIRQL paths.

Microsoft's operation table and update structure are [here](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_buildpagingbuffer_operation) and [here](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_updatepagetable). Those pages describe the update operation; they do not promise that the driver receives an immediately dereferenceable surface address.

## 2. Present-to-scanout data flow

### `DxgkDdiPresent`

- **documented:** `DxgkDdiPresent` copies source allocation content to the current primary (or an off-screen system-memory allocation) and runs at `PASSIVE_LEVEL`. Ordinary allocation-list source and destination handles are identified through `DXGK_PRESENT_SOURCE_INDEX` and `DXGK_PRESENT_DESTINATION_INDEX`; a null destination with a non-null source describes a flip. The driver must produce the actual copy/flip operation and advance the DMA cursor for bytes emitted. If processing spans DMA buffers, `MultipassOffset` tracks progress and `STATUS_GRAPHICS_INSUFFICIENT_DMA_BUFFER` requests another buffer. The patch-list rules must be followed for the selected WDK structure/version.
- **documented ([DXGKARG_PRESENT](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present), [DXGK_ALLOCATIONLIST](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationlist), [DXGKDDI_PRESENT](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present), [DXGK_PRESENTFLAGS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags)):** the source handle is `pAllocationList[DXGK_PRESENT_SOURCE_INDEX]` (element 1) and the destination handle is `pAllocationList[DXGK_PRESENT_DESTINATION_INDEX]` (element 2); element 0's `hDeviceSpecificAllocation` is always NULL. According to the selected form, `Blt` has non-NULL source and destination, `Flip` has non-NULL source and NULL destination, and `ColorFill` has no source with a non-NULL destination. The pure `present_model` classifier refuses no-form, ambiguous, and stereo/MPO/unsupported flag combinations; the gate-closed S3 consult reads only the selected documented indices (never element 0).
- **verified from repo / `[V]`:** the gate-closed S3 decode resolves a DXGK allocation handle only through the explicit `AllocationIdentityMap` (DXGK handle -> planner slot/alloc-id binding populated at registration); an unmapped handle denies `AllocationNotMapped`, distinct from `BufferNotRegistered`, and a raw DXGK handle is never compared with a planner id. The handle itself is validated through a resolver-backed `ValidatedAllocHandle` whose kernel adapter calls the public `DXGKCB_GETHANDLEDATA` contract (NULL return maps to `STATUS_INVALID_HANDLE`; the validation helper has zero DDI callers). The gate remains deny-by-default (`opt_in_present: false`); this is offline-tested bookkeeping only.
- **verified from repo / `[VM]`:** the current DDI reads `pDmaBuffer` at `+0x00` and `DmaSize` at `+0x08`; `HANDOFF.md` #149 records the same offsets from the live CDD call. The pinned-offset diagnostic block and the gate-closed S3 consult additionally read the `pAllocationList` pointer, counts, and `Flags` offsets documented in code; the full WDDM 2.6 structure remains unverified below.
- **unverified for selected WDK:** do not treat an old public header mirror or the historical board entry as proof of the complete WDDM 2.6 structure. In particular, the allocation-list union, patch-list fields, private-data tail, and total size must be confirmed from the target VM's version-selected WDK header before new code reads or writes them. The Microsoft page documents member semantics, while the exact 2.6 offset proof remains outstanding.
- **verified from repo:** the current handler calls `advance_dma_nop`, writes 16 zero bytes and advances `pDmaBuffer`; it does not copy the CDD source into a scanout allocation. That satisfies a cursor-progress observation from the prior VM trace, not pixel correctness.
- **unverified:** a CPU-backed copy in `Present` is acceptable only after proving the source and destination have valid locked system addresses for the whole copy, correct format/pitch/rect clipping, and correct synchronization against writers and scanout. It also needs to honor the DMA/present completion contract; a CPU memcpy must not be reported complete while its data is still changing or unavailable.

### `DxgkDdiSetVidPnSourceAddress` and MPO3

- **documented:** `DXGKARG_SETVIDPNSOURCEADDRESS` supplies `VidPnSourceId`, `PrimarySegment`, `PrimaryAddress`, and `hAllocation`. `PrimaryAddress` is an address within the identified segment; `hAllocation` is the KMD allocation handle. A source-address DDI that advertises `FlipOnVSyncMmIo` may be called at DIRQL for flips; it must then be nonpageable and only perform bounded interrupt-safe work. The WDK contract requires the flip to program scanout and report the effective address through the VSync notification path.
- **verified from repo (x64 `repr(C)` field sequence):** the base argument fields are source id `+0x00`, primary segment `+0x04`, primary address `+0x08`, allocation handle `+0x10`, and context count `+0x18`. This is the prefix represented by `DxgkArgSetVidPnSourceAddress`; it is not an assertion that every later WDK field is modeled by that repo subset.
- **verified from repo:** the full miniport wires both `SetVidPnSourceAddress` and `SetVidPnSourceAddressMpo3`; current implementation calls `DisplayEngine::flip_primary`. The VM notes say MPO3 and visibility each ran once, but no real primary-to-firmware-framebuffer copy has been observed.
- **unverified:** `DxgkArgSetVidPnSourceAddressMpo3` in this repo is explicitly only a four-dword header subset (`SourceId`, input flags, output flags, plane count). It is not the complete MPO3 argument layout. Do not read beyond that prefix or assume its call IRQL matches the base DDI. Verify its WDK declaration and actual VM call level before adding fields, copying, waiting, allocating, or taking pageable locks.

References: [Present DDI](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present), [present arguments](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present), [source-address DDI](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvidpnsourceaddress), [source-address arguments](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_setvidpnsourceaddress).

## 3. Flip and presentation capability reporting

`DXGK_DRIVERCAPS.FlipCaps` and `PresentationCaps` describe actual hardware/driver operations. They are not a generic switch to make CCD or DWM stable.

| Capability | Contract and scanout implication |
|---|---|
| `FlipCaps.FlipOnVSyncMmIo` (bit 1, mask `0x2`) | **documented:** requires `Present` to handle a null DMA buffer and `SetVidPnSourceAddress` to program the scanout flip at DIRQL; VSync notification requirements apply. Report only once that path is complete. |
| `FlipCaps.FlipOnVSyncWithNoWait` (bit 0, mask `0x1`) | **documented:** advertise only if the GPU can queue the flip and let the graphics pipeline proceed without waiting for VSync. |
| `FlipCaps.FlipInterval` (bit 2, mask `0x4`) | **documented:** supports multi-VSync flip intervals; advertising it also requires immediate and interval-1 behavior. |
| `FlipCaps.FlipImmediateMmIo` (bit 3, mask `0x8`) | **documented:** immediate MMIO flip support. |
| `FlipCaps.FlipIndependent` (bit 4, mask `0x10`) | **documented:** WDDM 1.3+ requires this capability to be set; the driver must still handle DWM presents when the OS does not use independent flip. |
| `FlipCaps.DdiPresentForIFlip` (bit 5) | **documented:** report only for the behavior defined by the selected WDK; current repo does not establish it as required for ordinary CCD configuration. |
| `PresentationCaps.SupportKernelModeCommandBuffer` (bit 2) | **documented:** enables kernel-mode GDI command-buffer acceleration. Microsoft says it should only be set when a cache-coherent GPU aperture exists and CPU access has no significant penalty; it entails `CreateAllocation`, standard-allocation data, and `RenderKm` support. It is not required to claim a CPU-copy path. |
| `PresentationCaps.DriverSupportsCddDwmInterop` (bit 8) | **unverified for the current adapter:** do not set without implementing and checking the associated CDD/DWM interoperability contract. |
| `PresentationCaps` remaining format/blit flags | **documented:** describe specific operations/limitations; report only implemented operations. |

The bit positions above follow the Microsoft [DXGK_FLIPCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_flipcaps) and [DXGK_PRESENTATIONCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentationcaps) declarations. Repo evidence: `src/nvidia/src/rmapi/mod.rs` currently writes `FlipCaps = 0x2` (`FlipOnVSyncMmIo`) and `MaxQueuedFlipOnVSync = 1`; this reporting is **verified from repo**, while a complete DIRQL flip/scanout implementation remains **unverified**. Treat that mismatch as a Cycle 2 review item, not as justification to add more caps.

## 4. Cycle 2 acceptance checklist

- Trace and correlate `hAllocation`, `AllocationOffsetInBytes`, `UpdateMode`, PTEs, Present source/destination handles, and committed primary address for the same primary allocation.
- Establish a documented CPU mapping with lock/residency/synchronization lifetime before any CPU blit. Never infer CPU accessibility from a PTE or GPU address.
- Implement complete clipped copies and real scanout programming; preserve format, pitch, source rectangles, rotations, and multi-target behavior or reject unsupported cases explicitly.
- Report each flip/presentation cap only after its advertised behavior is implemented. Validate DWM/CCD through the required offline gate and then a disposable VFIO VM with KD attached; no bare-metal claim from this contract.
