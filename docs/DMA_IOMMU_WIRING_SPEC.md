# DMA / IOMMU KMD Wiring Spec — mapping `dma_sg_iommu_model` to the WDDM miniport

**[A]** Design-only wiring spec. No VM execution (`[VM]`), no hardware execution (`[H]`), no build was run for this document. Clean-room sources only: the pure model and KMD in this repo at base `53cb4966`, plus public Microsoft Learn pages cited inline. Companion model doc: [docs/DMA_SG_IOMMU_MODEL.md](DMA_SG_IOMMU_MODEL.md).

**[A]** One-sentence verdict: today the KMD owns every GPU-visible sysmem buffer as a physically contiguous, CPU-physical-address-programmed allocation (`DmaAllocation`, `kernel-wddm/src/dma.rs:20`), and it never touches an MDL, a DMA adapter object, or a `Dxgkrnl` allocation callback; the pure SG model is correct as a validator/coalescer/plan-recorder, but its physical addresses are **identity addresses that are only valid in passthrough mode** — under IOMMU isolation or WDDM 3.0 linear remapping the KMD must consume the IOMMU logical address returned by the `DxgkCb` physical-memory callbacks, not the CPU physical address. The wiring order in §7 sequences that change without a flag-day rewrite.

## 1. What the pure model is, and what it is not

`src/nvidia/src/gpu/dma_sg_iommu_model.rs` (host-tested, `[V]`, see [docs/DMA_SG_IOMMU_MODEL.md](DMA_SG_IOMMU_MODEL.md)) provides three things:

| Model piece | Location | KMD meaning |
|---|---|---|
| `ScatterGatherList::push` validation (alignment, overflow, segment cap, GPU-phys limit, OS mask) | `dma_sg_iommu_model.rs:208` | Gate any future non-contiguous (MDL/PFN-array) buffer before programming a descriptor |
| `coalesce_sg_runs` / `split_run` (4K→64K→2M spans, exact coverage) | `dma_sg_iommu_model.rs:277`, `:319` | Plan the GMMU page-table writes for a sysmem backing; today only used via `first_workload_model` rehearsal (`src/nvidia/src/gpu/first_workload_model.rs:1478`) |
| `map_sg_into_gmmu` / `lookup_sg_va` / `unmap_sg_spans` (records `EntryWrite`s, no MMIO) | `dma_sg_iommu_model.rs:419`, `:477`, `:492` | The only safe way to build Ampere sysmem mappings offline; the KMD seat must execute the recorded writes, never invent entries inline |

**[A]** What the model does **not** do: it never allocates OS memory, never builds an MDL, never programs an IOMMU, and its `DmaError::NeedsBounceBuffer` (`dma_sg_iommu_model.rs:64`, raised at `:224` when a range is GPU-addressable but above the OS mask) is a *report*, not a bounce-buffer implementation. There is no bounce buffer anywhere in `kernel-wddm/` today (search: no `bounce` symbol). The model also hard-caps extent lists at `MAX_SG_EXTENTS = 64` (`dma_sg_iommu_model.rs:41`) — a real MDL can describe far more pages, so the KMD adapter (§7 step 3) must chunk or stream extents into the model instead of assuming one list holds a whole allocation.

## 2. The three Windows allocation families (Learn contracts)

**[A]** A WDDM display miniport has three distinct ways to get GPU-accessible sysmem. They are not interchangeable.

### 2.1 Raw `Mm*` contiguous / MDL allocation — works in passthrough, fails IOMMU isolation

- `MmAllocateContiguousMemorySpecifyCache` allocates contiguous nonpaged physical memory mapped into the system address space, page-aligned, and must be freed with the matching free routine; Microsoft Learn warns contiguous memory is scarce and should be allocated at init and freed at unload ([MmAllocateContiguousMemorySpecifyCache](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-mmallocatecontiguousmemoryspecifycache)). This is the **only** family the repo uses today (§4).
- `MmAllocatePagesForMdlEx` allocates nonpaged physical pages into an MDL, zeroed by default, with Low/High/Skip address ranges and cache type ([MmAllocatePagesForMdlEx](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmallocatepagesformdlex)). The repo uses it **nowhere** (no `MDL`/`Mdl` symbol exists in `kernel-wddm/src/`).
- `MmProbeAndLockPages` probes, pins, and PFN-fills an MDL for DMA, must be paired with `MmUnlockPages`, must run under try/except, at IRQL ≤ APC_LEVEL for pageable addresses ([MmProbeAndLockPages](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmprobeandlockpages)). Also unused today. Its pairing rule is the exact discipline §7 step 3 must copy for any MDL seat.

**[A]** Decisive constraint: when IOMMU GPU isolation is enabled, an HLK test scans the driver import table and **fails the driver if it calls** `MmAllocateContiguousMemorySpecifyCache`, `MmAllocatePagesForMdlEx`, `MmProbeAndLockPages`, or their siblings — all allocation must instead go through `Dxgkrnl` callbacks, because once remapped, the logical address may no longer equal the physical address ([IOMMU-based GPU Isolation — Testing](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-based-gpu-isolation)). The repo's current `nt.rs` imports already include the banned `MmAllocateContiguousMemorySpecifyCache` (`kernel-wddm/src/nt.rs:346`), so §7 is a prerequisite for ever reporting IOMMU support, not an optional hardening.

### 2.2 WDM DMA adapter objects — not a display-miniport path

**[A]** The classic WDM bus-master flow — `IoGetDmaAdapter` → `AllocateAdapterChannel`/`GetScatterGatherList` → `AdapterListControl` callback → `PutScatterGatherList` ([Using Scatter/Gather DMA](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/using-scatter-gather-dma), [PGET_SCATTER_GATHER_LIST](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nc-wdm-pget_scatter_gather_list)) — exists for WDM drivers, not for WDDM display miniports, which get their memory services from `Dxgkrnl` (§2.3). The repo correctly has **no** `IoGetDmaAdapter`, no `DMA_ADAPTER`, and no scatter/gather callback anywhere in `kernel-wddm/src/`. **Ruling: do not add one.** If a future non-display component (e.g. a separate function driver) needs it, that is a different driver binary and a different spec.

### 2.3 `Dxgkrnl` callbacks — the only IOMMU-safe allocation path

Two generations exist; the KMD must pick one per WDDM target and not mix them for the same buffers.

**Generation 1 — IOMMU isolation (WDDM 2.4+, Windows 10 1803+).** `Dxgkrnl` provides callback analogues of the `Mm` routines (`DxgkCbAllocateContiguousMemory`, `DxgkCbAllocatePagesForMdl`, `DxgkCbMapMdlToIoMmu`, …); the MDLs they return describe pages already mapped through the IOMMU, `Dxgkrnl` tracks leaks, and a driver-managed MDL used with `DxgkCbMapMdlToIoMmu` must outlive its unmap call or behavior is undefined — the same lifetime rule as `MmProbeAndLockPages`/`MmUnlockPages`. Callbacks must run at IRQL ≤ APC_LEVEL. Opt-in is via the `IoMmuSecureModeSupported` cap in `DXGK_VIDMMCAPS`, the `DxgkDdiBeginExclusiveAccess`/`DxgkDdiEndExclusiveAccess` DDIs, and INF `DmaRemappingCompatible=3` ([IOMMU-based GPU Isolation](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-based-gpu-isolation)).

**Generation 2 — IOMMU linear remapping / DMA remapping (WDDM 3.0+, Windows 11 22H2+).** Before 3.0, isolation was 1:1 physical remapping only; 3.0 lets `Dxgkrnl` hand the GPU a logically contiguous range inside the GPU-visible window mapped to arbitrary physical pages, which is also how adapters start on systems with more RAM than the GPU can address. Discrete GPUs **must** support it for WDDM 3.0 certification. Required caps: `DXGKQAITYPE_PHYSICAL_MEMORY_CAPS` (highest visible physical address) **and** `DXGKQAITYPE_IOMMU_CAPS`, plus `MapAperture2Supported` in `DXGK_VIDMMCAPS` to receive `MAP_APERTURE_SEGMENT2`. The Gen-1 callbacks are deprecated for 3.0 drivers reporting logical-remapping support and cannot be used; the replacement set is `DXGKCB_CREATEPHYSICALMEMORYOBJECT` / `DESTROYPHYSICALMEMORYOBJECT` / `MAPPHYSICALMEMORY` / `UNMAPPHYSICALMEMORY` / `ALLOCATEADL` / `FREEADL` / `OPENPHYSICALMEMORYOBJECT` / `CLOSEPHYSICALMEMORYOBJECT`, still IRQL ≤ APC_LEVEL (bugchecked at DISPATCH+ from WDDM 3.2) ([IOMMU DMA Remapping](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-dma-remapping)).

**[A]** Repo posture at `53cb4966`: **neither generation is wired.** `DXGKRNL_INTERFACE` is mirrored at `kernel-wddm/src/dxgk.rs:141` but the `DxgkCbMapMemory`/`DxgkCbUnmapMemory` slots (`+0x28`/`+0x50`, `dxgk.rs:155`, `:173`) are stored as untyped `Pvoid` and never called (initialized to null at `dxgk.rs:209`, `:214`; no other reference exists). Note those two callbacks are *not* allocation callbacks at all: `DxgkCbMapMemory` maps a translated physical range assigned to the adapter (e.g. a BAR resource obtained via `DxgkCbGetDeviceInformation`) into system or user space at PASSIVE_LEVEL ([DXGKCB_MAP_MEMORY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_map_memory), [DXGKCB_UNMAP_MEMORY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_unmap_memory)) — relevant if BAR mapping ever moves off raw `MmMapIoSpaceEx`, irrelevant to sysmem allocation. No `DXGK_PHYSICAL_MEMORY_CAPS` / `DXGK_IOMMU_CAPS` query type is handled in `dxgk_ddi_query_adapter_info` (`dxgk.rs:3861`), no `IoMmuSecureModeSupported`/`MapAperture2Supported` cap is set, and the INF has no `DmaRemappingCompatible` key (`packaging/inf/nvdriver_wddm.inf`, no `dma`/`iommu` match). Consequence: with isolation/remapping off, the OS runs the adapter in passthrough and §4 works; the moment either feature is enabled by policy, every `phys_addr()` the KMD programs into hardware is the wrong address space.

## 3. Kernel DMA Protection and DMA-remapping policy effects

**[A]** Kernel DMA Protection uses the system IOMMU to block external/hot-plug PCIe peripherals from starting or DMA-ing until sign-in/unlock, unless the driver supports memory isolation (DMA remapping); graphics devices gained DMA-remapping support in Windows 11 / WDDM 3.0, and Windows 10 does not support the feature for GPUs ([Kernel DMA Protection](https://learn.microsoft.com/en-us/windows/security/hardware-security/kernel-dma-protection-for-thunderbolt)). Driver-side opt-in is an INF registry value: per-device `DMA Management\RemappingSupported=1` (24H2+, recommended; `RemappingFlags=1` limits opt-in to external devices or Driver-Verifier DMA verification), or legacy per-driver `Parameters\DmaRemappingCompatible=1` (≤23H2), with the display-specific `DmaRemappingCompatible=3` for the `Dxgkrnl`/HAL negotiation ([Enable DMA Remapping for Device Drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/pci/enabling-dma-remapping-for-device-drivers), [IOMMU DMA Remapping — INF Changes](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-dma-remapping)).

Practical effects for this repo, in order of bite:

1. **External/Thunderbolt dGPU on a DMA-protection system:** without opt-in the device may be blocked from starting until unlock — a VM/host bring-up failure that looks like “GPU not found,” not a driver bugcheck.
2. **Secure VM / Application Guard:** isolation is mandatory; Gen-1 caps + callbacks (or Gen-2 on 3.0+) plus `BeginExclusiveAccess` are required, and starting a secure VM fails without driver support ([IOMMU-based GPU Isolation](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-based-gpu-isolation)).
3. **>GPU-addressable RAM:** without linear remapping, `Dxgkrnl` fails adapter init when installed RAM exceeds the GPU-visible ceiling the driver reports — today the driver reports nothing, so this is latent (see OPEN Q2).

**[A]** The KMD must **not** set any of these INF values until §7 steps 1–4 land; opting in early converts a working passthrough driver into a blocked or faulting one.

## 4. What the repo does today — complete DMA allocation inventory

**[A]** Method: searched `kernel-wddm/src/**` for every allocation primitive (`MmAllocate*`, `IoAllocateMdl`, DMA-adapter symbols, `DxgkCb*`, `MDL`) and every `DmaAllocation` use. Result: exactly **one** allocator exists, used by **77 call sites in 4 files** (plus the wrapper itself). There is no MDL, no scatter/gather list from the OS, no DMA adapter, and no bounce buffer in the KMD today.

### 4.1 The single wrapper

`kernel-wddm/src/dma.rs:20` `DmaAllocation { va, phys, size, cache_type }`; `alloc_with_cache` (`dma.rs:57`) calls `MmAllocateContiguousMemorySpecifyCache(size, 0, max_phys, 0, cache_type)` (`dma.rs:63`, FFI at `kernel-wddm/src/nt.rs:346`), zero-fills volatilely, resolves `MmGetPhysicalAddress`, and frees-and-fails on a zero result (`dma.rs:84`). Constructors: `alloc_coherent` = `MM_CACHED` (`dma.rs:32`), `alloc_uncached` = `MM_NON_CACHED` (`dma.rs:41`, used only for `libos_args_dma`, §4.2), `alloc_write_combined` (`dma.rs:50`, **zero call sites** — dead today). Ceilings: `DEFAULT_DMA_MAX_PHYS = 0x0000_7fff_ffff_ffff` (47-bit, `dma.rs:17`) for most sites; `0xffff_ffff` (32-bit) tried first with 47-bit fallback in GSP boot staging (`gsp_session.rs:1079` ff.) and Ampere staging (`ampere.rs:237`), and in FRTS (`ga10x_frts.rs:44`, `:106`). Lifetime primitive: explicit `free()` (`dma.rs:144`, nulls the fields first) plus `Drop` (`dma.rs:158`) — so an owner that simply drops or `take()`s a `Some(DmaAllocation)` frees it; an owner that leaks the `Option` (budget-blown stop, §5) leaks the pages, which is deliberate.

**[A]** Two wrapper facts matter for wiring: (a) `phys_addr()` (`dma.rs:99`) returns the **CPU physical** address — correct only in passthrough; (b) `as_page_run()` (`dma.rs:120`) already adapts an allocation to the core's `PageRun` vocabulary (`src/nvidia/src/gpu/gsp_boot.rs:339`), which is the seam §7 step 3 extends to PFN arrays. IRQL contract is documented at `dma.rs:5`: alloc ≤ APC_LEVEL, free ≤ DISPATCH_LEVEL — compatible with the ≤APC_LEVEL the `DxgkCb` callbacks require.

### 4.2 GSP sessions (`GspRuntimeSession`, fields at `gsp_session.rs:218`–`:263`)

All fields are `Option<DmaAllocation>` on one shared struct; GB202 (`gsp_session.rs`) and Ampere (`gsp_session/ampere.rs`) populate the same fields. Freeing is uniform: `release_dma()` (`gsp_session.rs:861`) `take()`s + `free()`s every field (take lines cited per row). `s2_arena_dma` (field `gsp_session.rs:218`) has **no assignment site** at `53cb4966` — it is always `None`; its take at `gsp_session.rs:880` is defensive for the step-2 arena seat.

| Field (size) | GB202 alloc site(s) | Ampere alloc site(s) | Freed by |
|---|---|---|---|
| `shm_dma` — GSP queues (`queues.total_bytes()`) | `gsp_session.rs:1342` | `ampere.rs:1121`, `:1237` | `gsp_session.rs:895` |
| `rmargs_dma`, `rmargs_shared_page_dma` (1 page ea.) | `gsp_session.rs:1346`, `:1349` | `ampere.rs:1123`, `:1126` (shared only in non-R570) | `:898`, `:901` |
| `libos_args_dma` (1 page, **uncached**) | `gsp_session.rs:1352` | `ampere.rs:1128`, `:1241` | `:904` |
| `log_*_dma` ×8 (64 KiB class; root/rmon 1 page) | `gsp_session.rs:1311`–`:1337` | `ampere.rs:1103`–`:1117` (all 8), `:1229`–`:1233` (3, R570) | `:907`–`:928` |
| `radix3_dma` (PT bytes) | `gsp_session.rs:1133` | `ampere.rs:667` via `alloc()` (`:233`) | `:931` |
| `image_runs[]` + `page_runs[]` | `gsp_session.rs:1118` (stored `:1127`) | `ampere.rs:659` via `alloc_with` (`:242`, stored `:662`) | `:888` |
| `signature_dma`, `bootloader_dma` | `gsp_session.rs:1157`, `:1092` | `ampere.rs:528`, `:529` via `alloc_with` | `:934`, `:937` |
| `ucodes_runs[]` + `ucodes_radix3_dma` | `gsp_session.rs:1257`, `:1271` | reuse of image path | `:847`, `:854` — **early**: `release_ucodes_dma()` (`:844`) also fires right after `EVENT_GSP_INIT_DONE` (`:1260`, `:1282`, `:1867`, `:1906`) |
| `wpr_meta_dma`, `fmc_dma`, `fmc_args_dma` (1 page / image-sized) | `gsp_session.rs:1498`, `:1197`, `:1200` | `ampere.rs:722`, fwsec path `:562` | `:940`, `:943`, `:946` |
| `sysmem_flush_dma` (1 page) | `gsp_session.rs:1079` | `ampere.rs:756` via `alloc()` | `:949` |
| `oom_report_dma` (0x4000), `crash_report_dma` (1 page) | `gsp_session.rs:1355`, `:1358` | `ampere.rs:1130`, `:1132`, `:1243` | `:952`, `:955` |
| `frts_sysmem_dma` (`FRTS_BYTES`) | `gsp_session.rs:1696` | — (Ampere uses `hs_fwsec_dma`, next row) | `:958` |
| `hs_fwsec_dma`, `hs_booter_dma` | — | `ampere.rs:562` (from `stage_fwsec`, `ga10x_frts.rs:106`), `:704` via `alloc_with` | `:961`, `:970` |
| `disp_pb_dma`, `disp_win_pb_dma` (1 page ea., EVO push buffers) | — | `ampere.rs:1766`, `:1838` via `alloc()` | `:964`, `:967` |

**[A]** Notable: reassigning a field (e.g. a second `ampere_stage_libos` run) drops the previous `DmaAllocation` via `Drop` — safe only because staging owns the buffers before handoff to hardware; once a PA is programmed into a register/descriptor, reassignment without a quiesce would be a use-after-free. §7 step 2 makes that rule explicit with a taken-or-refuse guard.

### 4.3 Hardware execution (`HwExecManager`, `kernel-wddm/src/hw_exec.rs`)

**VASpaces** (`HwVaSpace` fields `hw_exec.rs:157`–`:163`): root PD4/PD3/KMD PD1/PD0/PT, 1 page each (`hw_exec.rs:372`–`:380`), plus lazy GR window PTs (`hw_exec.rs:507`, stored into `kmd_gr_pts`). These are programmed into the GPU GMMU as sysmem PDEs pointing at CPU physical addresses (`hw_exec.rs:389` ff.) — the purest passthrough assumption in the KMD.

**GR context buffers**: GPU-global set `gr_global.bufs[]` (`hw_exec.rs:177`), one alloc per nonzero size at `hw_exec.rs:622`; per-channel `main_ctx_dma`/`patch_ctx_dma` (`hw_exec.rs:247`–`:248`) at `hw_exec.rs:654`, `:662` via `promote_gr_channel_ctx` (`hw_exec.rs:646`).

**Channels** (`HwChannel` fields `hw_exec.rs:240`–`:248`; siblings `hw_exec.rs:194`–`:199`): primary channel allocates instance 1p (`:1424`), userd 1p (`:1426`), mthdbuf 64 KiB (`:1428`), `err_notif_dma` 1p (`:1430` — the channel error notifier), GPFIFO ring `GPFIFO_RING_BYTES` (`:1433`), fence push buffer 1p (`:1435`), semaphore 1p (`:1437`). Siblings allocate the same set minus `err_notif`/ctx at `hw_exec.rs:930`–`:942`. The GPFIFO/fence/sem pages are then mapped into the channel VASpace at `KMD_VA_BASE` offsets (`hw_exec.rs:1441`–`:1446`) — again by CPU physical address, so the GPU GMMU entry and the IOMMU entry would both need the logical address under isolation.

### 4.4 FRTS staging transients (`kernel-wddm/src/ga10x_frts.rs`)

`stage_fwsec` allocates a 1 MiB ROM staging buffer (`ga10x_frts.rs:44`, 32-bit ceiling) that is **CPU-only** (PROM reads into it) and released by scope `Drop` on every return path after `:44`; and the patched FWSEC image (`:106`) returned to the caller. `probe_frts` binds it as `_img_dma` (`ga10x_frts.rs:184`, “released on drop” at `ga10x_frts.rs:215`) after `run_frts` completes. Ampere boot instead stores it in `hs_fwsec_dma` (`ampere.rs:562`) for session lifetime. These are pre-GSP, pre-IOMMU_ATTACH buffers in practice only if the falcon reads them before any domain attach — OPEN Q4.


## 5. Lifetime on stop, remove, and TDR — who frees what, and when it must not

**[A]** The existing discipline is sound and §7 preserves it verbatim; only the address space changes. The rules, with seats:

1. **Poller first.** `DxgkDdiStopDevice` (`dxgk.rs:2223`) and `dxgk_ddi_remove_device` (`dxgk.rs:2373`) both stop/join the HW-completion poller (`stop_hw_completion_poller`, `dxgk.rs:5498`) before any DMA free; if the join does not complete they return success having freed **nothing** (leak-safe skip from `dxgk.rs:2262`). Any future callback-based allocator must inherit this gate — freeing an IOMMU-mapped buffer under a live poller is the same bug with a second translator.
2. **Channels before GSP.** Stop runs `HwExecManager::teardown_and_free` (`hw_exec.rs:2781`) under the stop budget, which per channel calls `destroy_channel` (`hw_exec.rs:2294`): disarm `sem_cpu_va` (`hw_exec.rs:2302`), stop channels, evict GR ctx (`hw_exec.rs:2347`), free GSP objects, and only then `take()` the nine primary DMA fields (`hw_exec.rs:2447`–`:2455`), six sibling fields (`:2463`–`:2468`), the VASpace PDs/PTs when the last channel leaves (`:2494`–`:2500`), and finally `gr_global.bufs` (`:2834`–`:2835`). **TDR does not free any of this**: `dxgk_ddi_reset_from_timeout` (`dxgk.rs:7177`) only fixes up fences in place (volatile semaphore write at `dxgk.rs:7212`, `notify_dma_completed_sync`) and `dxgk_ddi_restart_from_timeout` (`dxgk.rs:7236`) re-arms chains; DMA buffers survive TDR by design. §7 must therefore treat TDR as “quiesce and keep mappings,” never “unmap and remap.”
3. **GSP DMA freed only after halt confirmed.** `stop_live` (`gsp_session.rs:749`) sends unload, waits for RISC-V halted, programs the sysmem flush, and only then calls `release_dma()` (`gsp_session.rs:833`); on timeout it keeps everything pinned and logs `GspLeakDm` (`gsp_session.rs:836`). Ampere mirrors this: `ampere_unload_r570` (`ampere.rs:2897`) returns early keeping buffers pinned unless mailbox + WPR teardown both confirm (`ampere.rs:2923`, `:2941`). `GspRuntimeSession::destroy` (`gsp_session.rs:979`) re-checks `fsp_sent` before releasing.
4. **Budget-blown abandonment is a leak, not a free.** If the stop budget expires mid-teardown, `teardown_and_free` stops starting RPCs and the manager block is freed with DMA descriptors abandoned un-freed (`hw_exec.rs:2777` doc; caller nulls the pointers at `dxgk.rs:2319`, `:2347`). Under IOMMU isolation this becomes worse: leaked *IOMMU mappings* pin domain entries too, so the Gen-1/Gen-2 mapping handle must be the thing abandoned, in the same step, never freed early.
5. **Remove-without-stop** routes through the same bounded teardown with `gsp=None` for channels (`dxgk.rs:2425`) and then `GspRuntimeSession::destroy`; it must not assume `stop_live` ran.

**[A]** One gap to close in §7 step 2: `release_ucodes_dma` early-free after `EVENT_GSP_INIT_DONE` (`gsp_session.rs:1260`) is safe today because the CPU sequencer has consumed the pages; under a callback allocator the free must additionally be the *unmap* (Gen-1 `DxgkCbUnmapMdlFromIoMmu` / Gen-2 `UNMAPPHYSICALMEMORY`) in that order — unmap after CPU consumption, never before.

## 6. How the pure model maps onto the KMD (seat map)

| Model concept | KMD seat today | KMD seat under IOMMU (target) |
|---|---|---|
| Extent = one contiguous physical run (`SgExtent`, `dma_sg_iommu_model.rs:148`) | One `DmaAllocation` = one extent; `phys_addr()` is the extent base | One callback allocation = one extent; base is the **logical (IOMMU) address** from the callback output; CPU VA obtained from the same callback’s mapping output, never from `MmGetPhysicalAddress` |
| `ScatterGatherList` (≤64 extents) | Not used in KMD; `PageRun[]` slices in GSP staging (`gsp_session.rs:1127`, `ampere.rs:662`) | Built from the MDL PFN array / ADL returned by the callback, chunked to ≤64 extents per `push` batch (§1 cap) |
| `DmaMask::covers` / `NeedsBounceBuffer` (`:112`, `:224`) | `max_phys` ceilings at alloc sites (§4.1) — a blunter, allocation-time version of the same check | Pre-check before choosing callback vs bounce: mask = min(GPU-visible ceiling from `DXGK_PHYSICAL_MEMORY_CAPS`, OS mask). `NeedsBounceBuffer` → allocate via callback (which remaps) instead of a literal bounce copy whenever Gen-1/2 is active; literal bounce only as passthrough fallback |
| `coalesce_sg_runs` spans | KMD writes GMMU PDEs by hand (`hw_exec.rs:389` ff.); model coalescing exercised only in `first_workload_model` rehearsal | KMD executes `EntryWrite`s recorded by `map_sg_into_gmmu` — hand-written PDE loops for these buffers are deleted, not dual-maintained |
| `sysmem_attr(coherent)` (`:385`) | VA spaces use `Aperture::SystemCoherent` today | Unchanged semantics; attribute choice stays a model decision, IOMMU cache-type is set at allocation (`MemoryCachingType` in the callback args) |
| No allocation in model | `DmaAllocation` wrapper (`dma.rs`) | Wrapper gains a second backend (§7 step 2); call sites keep one API |

## 7. Safe wiring order (ranked, offline-provable steps)

**[A]** Each step is independently landable and leaves the driver working in passthrough. No step requires a VM to *prove* its logic; each lists its offline proof. Steps 5–7 are gated on a VM run and are **not** authorized by this spec.

1. **Freeze the inventory as a test.** Add a host-side source audit (pattern of `tools/audit_gate_isolation.py`): every `MmAllocateContiguousMemorySpecifyCache` import/use and every `DmaAllocation::alloc_*` call site must appear in a checked-in allowlist keyed by `file:line`-symbol, and any new raw-`Mm` DMA import fails the audit. *Offline proof:* audit passes at `53cb4966` inventory (§4); deliberately adding a fake import in a scratch copy makes it fail. This converts §4 from prose into a shrink-only ratchet.
2. **Dual-backend `DmaAllocation`.** Add a `backend` field: `PassthroughContiguous` (today) vs `DxgkPhysicalMemory` (Gen-2 objects or Gen-1 MDL). `phys_addr()` is renamed in intent to `device_addr()` returning CPU-physical in passthrough and IOMMU-logical under the callback backend; keep `phys_addr()` as a deprecated passthrough-only alias during migration. Add the taken-or-refuse guard from §4.2: overwriting a live (`Some`) field with a new allocation is refused in debug/test builds. *Offline proof:* existing host tests over `dma.rs` call-site accounting plus unit tests for the guard; passthrough path byte-identical.
3. **SG adapter: MDL/ADL → model.** Write one adapter that walks a callback-provided MDL PFN array (Gen-1) or ADL (Gen-2) and feeds page-granular extents through `ScatterGatherList::push` in ≤64-extent chunks, then `coalesce_sg_runs` + `map_sg_into_gmmu`, returning recorded `EntryWrite`s for the KMD to execute. This is the only new logic; it mirrors the `MmProbeAndLockPages` lock/unlock pairing rule from §2.1 (see [MmProbeAndLockPages](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmprobeandlockpages)). *Offline proof:* model tests extended with synthetic PFN arrays (fragmented, straddling 64 KiB/2 MiB boundaries, >64 extents) asserting exact-coverage spans and fail-closed errors — the existing suite in `dma_sg_iommu_model/tests.rs` is the template.
4. **Caps plumbing, still reporting “no.”** Parse and store (do not yet advertise) `DXGK_PHYSICAL_MEMORY_CAPS` ceiling and the `IoMmuSecureModeSupported`/`MapAperture2Supported` slots in the KMD caps structs, and compute the effective `DmaMask` (§6) from them. Advertising stays off; INF stays untouched. *Offline proof:* layout `size_of`/`offset_of` asserts in `nv-win-abi` style plus query-handler unit tests returning `STATUS_NOT_SUPPORTED` until step 5.
5. **Advertise Gen-1 isolation (WDDM 2.4 path) — VM-gated.** Set `IoMmuSecureModeSupported`, implement `DxgkDdiBeginExclusiveAccess`/`EndExclusiveAccess`, migrate GSP queue buffers first (`shm_dma` — smallest, well-fenced lifetime, §5 rule 3), then channel rings/notifiers (`gpfifo_dma`, `fence_pb_dma`, `sem_dma`, `err_notif_dma`), then VASpace pages last (they are the GPU GMMU itself). INF `DmaRemappingCompatible=3` lands in the same change, never before. *Proof:* disposable VFIO VM run with `IOMMUFlags` forced on (§3), klog evidence of halt-before-free ordering unchanged.
6. **Gen-2 linear remapping (WDDM 3.0 path) — VM-gated, replaces step 5’s callbacks.** Report both `PHYSICAL_MEMORY_CAPS` and `IOMMU_CAPS`, set `MapAperture2Supported`, switch the step-2 backend to physical-memory objects. Gen-1 callbacks are then removed (they are illegal for 3.0 logical-remapping drivers, §2.3) and the step-1 audit allowlist shrinks to zero raw `Mm` DMA imports. *Proof:* VM run on a DMA-protection-enabled host config or secure-VM launch.
7. **Kernel DMA Protection acceptance — host-gated.** Only after step 6: INF per-device `RemappingSupported=1` (24H2+) and verification that the adapter starts while locked on an external-port topology. *Proof:* bare-metal-adjacent test per `docs/GPU_BRINGUP_GUIDE.md`; never the first proof of the feature.

**[A]** Explicit non-goals: no WDM DMA-adapter path (§2.2 ruling); no literal bounce-buffer copy engine (the callback *is* the remap); no `DxgkCbMapMemory` adoption for sysmem (it maps adapter resources, §2.3 — revisit only if BAR mapping moves).

## 8. OPEN questions

- **Q1 (generation choice):** Target Gen-1 (2.4) first for VM bring-up breadth, or go straight to Gen-2 (3.0) since the DDI table already targets WDDM 3.3 (`dxgk.rs:1`)? Step 5→6 above assumes 5 first; if the VM fleet is uniformly Windows 11 22H2+, skip 5. Needs an Orchestrator decision; the step-2 backend must not pretend to serve both at once for one buffer.
- **Q2 (reported ceiling):** What is the honest `DXGK_PHYSICAL_MEMORY_CAPS` ceiling per arch — the 47-bit `DEFAULT_DMA_MAX_PHYS` (`dma.rs:17`), the GA10x sysmem PTE 46-bit field, or a per-SKU value? Reporting too high reintroduces the >RAM init failure (§3.3); too low needlessly forces remapping. The model’s `max_phys_bits_for_arch_aperture` (`dma_sg_iommu_model.rs:128`) is UNVERIFIED outside Ampere/Ada sysmem/vidmem fields.
- **Q3 (GMMU vs IOMMU double translation):** For VASpace PGD buffers (§4.3), under Gen-2 the GPU MMU entries point at IOMMU-logical addresses — confirm no stock behavior expects the GMMU layer to be bypassed for root PDs, and that `SystemCoherent` aperture semantics survive logical addressing.
- **Q4 (pre-attach staging):** FRTS/FWSEC staging (§4.4) runs before any plausible domain attach; is passthrough staging still readable by the falcon after `BeginExclusiveAccess` domain assignment, or must `hs_fwsec_dma` migrate in step 5’s first batch?
- **Q5 (uncached libos args):** `libos_args_dma` is the sole `alloc_uncached` user. Do the Gen-1/Gen-2 callbacks expose the needed cache-type control for this buffer, or does it stay on the raw path with an audit exception?
- **Q6 (TDR mapping retention):** §5 rule 2 keeps allocations across TDR. Confirm `Dxgkrnl` Gen-1/Gen-2 mappings likewise survive `ResetFromTimeout`/`RestartFromTimeout` without re-registration, on the target Windows builds.
- **Q7 (budget-blown mapping leak):** On the abandonment path (§5 rule 4), is leaking the mapping handle (process-lifetime pin) acceptable to `Dxgkrnl` leak tracking, or must stop force a smaller unmap-only operation inside the budget? Needs a Learn/forum-grade source before implementation; do not guess.

## 9. Learn reference list (every URL cited above)

- [MmAllocateContiguousMemorySpecifyCache](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntddk/nf-ntddk-mmallocatecontiguousmemoryspecifycache)
- [MmAllocatePagesForMdlEx](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmallocatepagesformdlex)
- [MmProbeAndLockPages](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-mmprobeandlockpages)
- [Using Scatter/Gather DMA](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/using-scatter-gather-dma)
- [PGET_SCATTER_GATHER_LIST](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nc-wdm-pget_scatter_gather_list)
- [DXGKCB_MAP_MEMORY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_map_memory)
- [DXGKCB_UNMAP_MEMORY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_unmap_memory)
- [IOMMU-based GPU Isolation](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-based-gpu-isolation)
- [IOMMU DMA Remapping](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/iommu-dma-remapping)
- [Enable DMA Remapping for Device Drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/pci/enabling-dma-remapping-for-device-drivers)
- [Kernel DMA Protection](https://learn.microsoft.com/en-us/windows/security/hardware-security/kernel-dma-protection-for-thunderbolt)
