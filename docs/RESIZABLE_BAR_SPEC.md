# Resizable BAR (ReBAR) Support on GA10x / Ada / Blackwell in the Windows KMD

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`),
no hardware execution (`[H]`), and no PCI configuration-space access of any kind was
performed for this document. It specifies (a) read-only detection of the PCIe
Resizable BAR capability, (b) how the current codebase at `53cb4966` already consumes
the firmware/Windows-assigned BAR1 size, and (c) the smallest honest wiring steps from
detection to a size-aware segment plan. Any BAR *resize* (a configuration-space write)
is **MUTATING**, is out of scope for the steps below, and would need a separate,
explicitly user-approved stage inside a disposable VM — never on a shared host GPU
(see "Firmware, Windows, and why this driver must not resize by itself"). **[A]**

## Provenance (`file:line`, open sources and public docs only)

- PCI-SIG Resizable BAR Capability ECN (PCIe Base 2.0, 2008-04-24) and Expanded
  Resizable BAR ECN (Base 3.1, 2016-05-05): the capability reports the sizes a BAR
  "will operate properly" at and lets software program the size; the original encoding
  is 1 MB (`2^0`) through 512 GB in the control register. **[A]**
  (<https://pcisig.com/resizable-bar-capability>, <https://pcisig.com/PCIExpress/ECN/Base/ExpandedResizableBARs>)
- Linux PCI core (public upstream tree, read via the public web mirror; **absent
  locally** — `~/nvdriver-ref/linux-nouveau/drivers/` contains `gpu/` plus
  `Kconfig`/`Makefile` only, no `pci/` subtree): `drivers/pci/rebar.c` `pci_rebar_find_pos` /
  `pci_rebar_get_possible_sizes` / `pci_rebar_get_current_size` /
  `pci_rebar_set_size`, and `include/uapi/linux/pci_regs.h`
  (`PCI_EXT_CAP_ID_REBAR = 0x15`, `PCI_REBAR_CAP_SIZES = 0xFFFFFFF0`,
  `PCI_REBAR_CTRL_BAR_IDX` bits 2:0, `PCI_REBAR_CTRL_NBAR_MASK` bits 7:5,
  `PCI_REBAR_CTRL_BAR_SIZE` bits 12:8, `1ULL << (size + ilog2(PCI_REBAR_MIN_SIZE))`
  with `PCI_REBAR_MIN_SIZE = 1 MB`). **[A]**
- `open-gpu-kernel-modules` (MIT/GPLv2 tree at `~/nvdriver-ref/open-gpu-kernel-modules/`):
  - `src/nvidia/arch/nvalloc/common/inc/nvpcie.h:348,360,396-397` —
    `PCIE_CAP_ID_RESIZABLE_BAR = 0x15`, `PCIE_CAP_ID_VF_RESIZABLE_BAR = 0x24`,
    structure size `0x34` for both. **[A]**
  - `src/common/inc/swref/published/blackwell/gb100/dev_pcfg_pf0.h:51,61-62,152,163,302` —
    GB100 PF Resizable BAR header at `0x198`, capability at `0x19c`, control at `0x1a0`,
    `BAR_SIZE` field `13:8`. **[A]**
  - `src/common/inc/swref/published/hopper/gh100/dev_xtl_ep_pcfg_gpu.h:79-81,120` —
    GH100 PF resize-BAR cap at `0x138`, control at `0x13c`, `BAR_SIZE` field `13:8`,
    `BAR_SIZE_MIN = 0x06`. **[A]**
  - `src/common/inc/swref/published/ampere/ga100/dev_nv_xve.h:38-41` — GA100
    `NV_XVE_RESIZE_BAR1_CTRL` at `0xbc0` (PCFG-relative), `BAR_SIZE` field `12:8`,
    min `0x06`, max `0x13` (19 = 512 GB). **[A]**
  - `src/common/inc/swref/published/ada/ad102/dev_nv_pcfg_xve_regmap.h` (whole file) —
    **no** resize-BAR entry exists in the inspected Ada published header (71 lines);
    an Ada absolute offset must not be guessed (see OPEN Q2). **[A]**
  - `kernel-open/nvidia/nv-pci.c:460-572` — Linux `nv_resize_pcie_bars`: gated by the
    `EnableResizableBar` regkey (`src/nvidia/arch/nvalloc/unix/include/nv-reg.h:787-800`,
    "currently only implemented for Linux"), reads `pci_rebar_get_possible_sizes`,
    refuses when the host bridge preserves config, clears `PCI_COMMAND_MEMORY`,
    releases BAR1/BAR3, calls `pci_resize_resource` largest-first stepping down on
    `-ENOSPC`, restores the old size on failure, reassigns bus resources, then
    re-enables memory decode. **[A]**
  - `src/nvidia/src/kernel/gpu/bus/arch/blackwell/kern_bus_gb100.c:112-196` (and the
    Hopper/Ampere twins `kbusCacheBAR1ResizeSize_WAR_BUG_3249028_GH100`,
    `..._GA100`): cache the `BAR_SIZE` index at init and *restore* it after power
    transitions if firmware changed it, because "Windows has a strict requirement
    that the PCIE config has to stay the same across power transitions" and early
    SBIOS did not restore it (BUG_3249028). **[A]**
  - `src/common/sdk/nvidia/inc/class/cl00de.h:80-88` — `RUSD_BAR1_MEMORY_INFO`
    (`bar1Size`, `bar1AvailSize`): BAR1 aperture sizing is a *reported* quantity. **[A]**
- Microsoft Learn (public documentation):
  - "System and Driver Support for Resizable BAR" — discrete GPUs usually claim
    256 MB for firmware compatibility; *Windows renegotiates the BAR size after
    firmware initialization in WDDM v2 and later*, "mostly invisible to the
    kernel-mode driver"; on success the driver observes the BAR "resized to its
    maximum size" and should expose a single `CpuVisible` segment; no PCI
    transaction may occur toward the GPU during renegotiation and the display must
    keep showing a static image. **[A]**
    (<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/resizable-bar-support>)
  - `DXGK_SEGMENTDESCRIPTOR` / `DXGK_SEGMENTDESCRIPTOR4` — `CpuTranslatedAddress`
    is the CPU/bus-relative base of a `CpuVisible` segment (for PCI, the BAR base);
    `Size` is the segment size. **[A]**
  - `DXGK_DEVICE_INFO` — `TranslatedResourceList` is the translated `CM_RESOURCE_LIST`
    assigned to the adapter. **[A]**
  - "Accessing PCI Device Configuration Space" — sanctioned reads are the
    `BUS_INTERFACE_STANDARD` `GetBusData` method or `IRP_MN_READ_CONFIG` (at
    `PASSIVE_LEVEL`); extended config (>256 B) is readable the same way;
    `HalGetBusDataByOffset`/`HalSetBusDataByOffset` are legacy fallbacks only.
    **[A]** (<https://learn.microsoft.com/en-us/windows-hardware/drivers/pci/accessing-pci-device-configuration-space>)
- QEMU upstream (public): `hw/vfio/pci.c` `vfio_setup_rebar_ecap` exposes a *static*
  ReBAR capability to the guest — the capability bitmap is masked to the single
  currently-enabled size, so the control register is effectively read-only in the
  guest; sizes outside 1 MB..512 GB hide the capability entirely. Older QEMU hid
  ReBAR from VFIO guests altogether. **[A]**
- EDK II / OVMF (public upstream `OvmfPkg/RUNTIME_CONFIG.md`, "Platform:
  `opt/ovmf/X-PciMmio64Mb`"): the `-fw_cfg name=opt/ovmf/X-PciMmio64Mb,string=<MB>`
  knob changes the size of OVMF's 64-bit PCI MMIO window (historically a 32 GB
  default; recent OVMF sizes it from the CPU-supported address space, so the knob
  is now rarely needed to enlarge it). Note this knob sizes the guest MMIO
  *window*; it does not itself resize any BAR. Whether the repo's own VM setups
  pass this knob, and with what value, is UNVERIFIED (OPEN Q9).
  (<https://github.com/tianocore/edk2/blob/master/OvmfPkg/RUNTIME_CONFIG.md>) **[A]**
- Repo records (already in-tree, not new verification): `reports/wave14-live-rtx5090-wire-verification.md:21`
  records a live RTX 5090 BAR1 of 32 GiB (`CmResourceTypeMemoryLarge`) and
  `reports/wave15-live-rtx5090-bringup.md:22` records enumeration of BAR1
  "32 GiB ReBAR" by this KMD. **[A]**

## The capability, read-only (PCIe extended capability `0x15`)

**[A]** The Resizable BAR capability is a PCIe extended capability (ID `0x15`; the VF
variant is ID `0x24` and is out of scope here — see OPEN Q5). Firmware/software walks
the extended-capability chain starting at config offset `0x100`: each header dword
carries the capability ID in bits 15:0 and the next-capability offset in bits 31:20
(`0` ends the chain). Absolute offsets are per-architecture (GA100 PCFG-relative
`0xbc0`, GH100 `0x138`, GB100 `0x19c` — all cited above), so **no offset may be
hard-coded**; the chain walk is the portable read-only detection. **[A]**

Per resizable BAR, at capability base `pos` (stride 8 bytes per entry):

| Field | Offset | Bits | Meaning |
|---|---|---|---|
| Capability register | `pos + 0x04` | 31:4 (`0xFFFFFFF0`) | Supported-sizes bitmap: bit *n* (at dword bit `n+4`) set ⇒ size `1 MB << n` is supported. Bit 0 = 1 MB. |
| Control register | `pos + 0x08` | 2:0 | BAR index this entry governs (0 = BAR at `0x10`, 1 = `0x14`, …, 5 = `0x24`; 64-bit BARs name the low dword). |
| Control register (entry 0 only) | `pos + 0x08` | 7:5 | Number of resizable BARs in the structure (1..6). |
| Control register | `pos + 0x08` | 12:8 (Linux/GA100) — but `13:8` in the published GH100/GB100 headers | Current BAR size code: `0` = 1 MB, `8` = 256 MB, `10` = 1 GB, `13` = 8 GB, `15` = 32 GB; bytes = `1 MB << code`. |

**[A]** Current size = `1 MiB << BAR_SIZE_code`; maximum supported size = highest set
bitmap bit (`fls(sizes) - 1` in the Linux/Open-NVIDIA code above); a zero bitmap or a
missing capability (`regVal == 0` in `kern_bus_gb100.c`) means "no resizable BAR".
For every GPU framebuffer in scope (≤ 32 GiB ⇒ code ≤ 15) the 12:8 vs 13:8 field-width
disagreement does not change the decoded value; it **does** block any future write
path until resolved per architecture (OPEN Q1). **[A]**

**Read-only detection contract (proposed seat, no writes anywhere):**

1. At `StartDevice`, after the translated resources are known and at `PASSIVE_LEVEL`,
   read the extended capability chain through a sanctioned Windows config read
   (`BUS_INTERFACE_STANDARD.GetBusData` or `IRP_MN_READ_CONFIG`; both already-used
   patterns in this codebase are the PnP interface query in
   `kernel-wddm/src/pci.rs:154-264` and `IoGetDeviceProperty` in
   `kernel-wddm/src/pci.rs:449-488` — neither is a config-space read today). **[A]**
2. Walk the chain with a hard bound (e.g. ≤ 64 entries, offsets ≥ `0x100`, 4-byte
   aligned, terminating on next-offset `0`); find ID `0x15`; read entry 0's control
   dword for `NBARs`; for each entry record `BAR_IDX`, the capability bitmap, and the
   `BAR_SIZE` code. Keep only the entry with `BAR_IDX == 1` for BAR1. **[A]**
3. Cross-check the decoded current size against the translated BAR1 size from the
   `CM_RESOURCE_LIST` (the authoritative assignment Windows handed us). Log both
   (proposed klog tags `RebarCap`/`RebarCtrl`/`RebarGeo`); a mismatch is logged, not
   fatal — the translated size stays authoritative for all mapping decisions. **[A]**
4. Fail-closed shape: capability absent, chain malformed, `NBARs == 0` or `> 6`, no
   entry for BAR1, zero bitmap, or a current-size code whose bit is not set in the
   bitmap ⇒ record "ReBAR unknown/absent" and continue with the translated size
   exactly as today. Detection must never make a working small-BAR boot fail. **[A]**

## What the repo does today (main `53cb4966`)

**[A]** There is **no PCI configuration-space read or write anywhere in the tree**
(no `GetBusData`/`SetBusData`/`HalGetBusData*`/`IRP_MN_READ_CONFIG` in
`kernel-wddm/src/` or `src/`), and no ReBAR capability parser. The BAR1 size used
everywhere is the size Windows assigned, obtained as follows. **[A]**

- **Resource translation:** `DxgkDdiStartDevice` calls
  `DxgkCbGetDeviceInformation` and reads `translated_resource_list`
  (`kernel-wddm/src/dxgk.rs:1829-1859`); `extract_all_bars_from_cm_resource_list`
  (`kernel-wddm/src/pci.rs:89-152`) decodes the first three memory BARs, including
  the `CM_RESOURCE_TYPE_MEMORY_LARGE` length scaling (bits 9..11 of `flags`:
  `<<8`/`<<16`/`<<32`) at `pci.rs:119-132` — this is how a 32 GiB BAR1 arrives.
  `ctx.bar1_pa`/`ctx.bar1_size` are stored and klogged as `StartBAR1`
  (`dxgk.rs:1861-1863`). **[A]**
- **BAR0 is the only BAR the KMD maps wholesale:** `MappedBar0::map`
  (`pci.rs:36-51`) calls `MmMapIoSpaceEx` capped at 64 MiB with
  `PAGE_READWRITE | PAGE_NOCACHE`. BAR1 is never mapped as a whole; the only KMD
  BAR1 mappings are 4 KiB probe windows (`MmMapIoSpaceEx(..., 0x1000,
  PAGE_READWRITE | PAGE_NOCACHE)`) at `dxgk.rs:2153-2174` (BAR1 config probe at
  `+1 MiB`) and `dxgk.rs:5357-5368`. **[A]**
- **`bar_engine_init_model` is a naming trap:** despite the name it models GPU
  master-enable/engine-reset ordering (`NV_PMC_ENABLE 0x200` /
  `NV_PMC_DEVICE_ENABLE 0x600`, PTIMER, WPR boot gate) — see
  `src/nvidia/src/gpu/bar_engine_init_model.rs:1-38` and
  `docs/BAR_ENGINE_INIT_MODEL.md`. It contains no PCI BAR sizing and no ReBAR logic;
  its only BAR-adjacent token is the lifecycle step tag `LifecycleStep::MapPciBars`
  (`bar_engine_init_model.rs:582,591`). **[A]**
- **Segment planner (pure model):** `PhysicalMemory::new(vram_base, vram_size,
  bar1_size, gart_base, gart_size)` splits VRAM into a CPU-visible segment of
  `min(bar1_size, vram_size)` at `vram_base` and an invisible remainder
  (`src/nvidia/src/gpu/vram_vaspace_model.rs:894-952`), with the standalone helper
  `visible_invisible_sizes` at `vram_vaspace_model.rs:867-878`. Visible maps to
  `vidmm_model::SegmentKind::CpuVisibleAperture`, invisible to `Vram`, GART to
  `SystemMemory` (`vram_vaspace_model.rs:102-110`; `vidmm_model.rs:73-114`). The
  planner is size-aware already — a ReBAR `bar1_size == vram_size` makes the visible
  segment span all of VRAM with no artificial cap. **[A]**
- **Planner instantiation:** the GSP session stores the runtime `bar1_size`
  (`kernel-wddm/src/gsp_session.rs:196-199`, set at `gsp_session.rs:1001-1006` /
  `gsp_session/ampere.rs:415-421`) and builds the S2 planner as
  `PhysicalMemory::new(0, fb, bar1, 0, 0)`, refusing when `fb == 0 || bar1 == 0`
  (`gsp_session/ampere.rs:3374-3394`). **[A]**
- **BAR1 VA identity extent:** `bar1_identity_extent(bar1_size, fb_length)`
  (`src/nvidia/src/gpu/ga10x_gsp.rs:40-48`) caps the 1:1 BAR1 identity window at
  `min(bar1_size, align_up(fb, 512 MiB))` / 512 GiB; its tests cover the 32 GiB
  ReBAR case (64 PD0 pages) and the 256 MiB non-ReBAR case (1 partial page) at
  `ga10x_gsp.rs:675-683`. **[A]**
- **QuerySegment4 reporting (the segment plan dxgkrnl actually sees):**
  `fill_query_segment4_header` reports 2 segments (`src/nvidia/src/rmapi/mod.rs:1915-1933`);
  segment 0 (local VRAM) is filled by `fill_segment_descriptor4`
  (`rmapi/mod.rs:1938-1968`): flags are `CpuVisible | LocalBudgetGroup`
  (`0x0008_0004`) only when `bar1_phys != 0 && bar1_size >= 1 MiB`, otherwise
  `LocalBudgetGroup` alone (`0x0008_0000`) (`rmapi/mod.rs:1949-1955`);
  `CpuTranslatedAddress = bar1_phys` unconditionally (`rmapi/mod.rs:1967`); and
  the size is `min(bar1_size, 30 GiB)` (hard cap `0x7_8000_0000`) when
  `bar1_size >= 1 MiB`, but a hard floor `sz = 0x1000_0000` (256 MiB) when
  `bar1_size < 1 MiB` (`rmapi/mod.rs:1956-1962`, commented as staying below
  top-of-VRAM GSP-RM reservations on a 32 GiB card);
  segment 1 is an 8 GiB system-memory aperture (`rmapi/mod.rs:1969-1981`). The
  handler in `dxgk.rs:3973-4014` computes `visible_invisible_sizes(vram_total,
  bar1.size)` and klogs it as `KdSegGeo`, but the descriptors actually emitted do
  not use it — and no descriptor represents invisible VRAM at all. When
  `probed_vram()` is unknown, `vram_total` falls back to `bar1.size`
  (`dxgk.rs:3975`), which would report `invisible = 0` on a small-BAR system.
  **[A]**
- **RM bus-info control divergence:** `handle_bus_pci_bar_info`
  (`src/nvidia/src/rmapi/controls.rs:626-645`) reports BAR1 as *full VRAM*
  (`specs.vram_mb`) with a hard-coded `0x3828_0000_0000` offset, "matching live
  RTX 5090" — i.e. it claims ReBAR sizing unconditionally, regardless of the
  runtime assigned BAR1. **[A]**
- **GSP-RM registry flag:** `GspUnlockRegistryConfig::enable_resizable_bar` defaults
  to `true` and emits a GSP-RM registry entry named `EnableResizableBar`
  (`src/nvidia/src/gpu/gsp_rpc.rs:1299-1345`). This is a firmware-side unlock flag
  carried over from `nvdriver`; it performs no PCI resize (the resize in the open
  Linux driver happens in the OS PCI layer, `nv-pci.c`, before RM owns the device).
  **[A]**
- **Present-path assumption:** `present_blit_model` path (a) streams dirty pixels
  through a write-combining BAR1 mapping (`src/nvidia/src/gpu/present_blit_model.rs:7-9`);
  the KMD today has no whole-BAR1 mapping and its BAR1 probes use `PAGE_NOCACHE`,
  so path (a) is model-only until a bounded WC window exists (the codebase already
  knows `MM_WRITE_COMBINED` for DMA buffers at `kernel-wddm/src/nt.rs:27` /
  `dma.rs:50-52`, but applies it to system-memory DMA allocations, not BAR1). **[A]**

## Segment plan: 256 MiB BAR1 vs full-VRAM BAR1

**[A]** Using a 32 GiB GA104/Ada/Blackwell framebuffer as the running example
(arithmetic from the planner rules above; encodes: 256 MiB = code 8, 32 GiB = code 15):

| Quantity | 256 MiB BAR1 (firmware default) | Full-VRAM BAR1 (ReBAR) |
|---|---|---|
| `visible_invisible_sizes(fb, bar1)` | visible 256 MiB, invisible 31.75 GiB | visible 32 GiB, invisible 0 |
| `PhysicalMemory` segments | `VramVisible` 256 MiB + `VramInvisible` rest + GART | one `VramVisible` spanning all VRAM (invisible segment omitted) |
| QuerySegment4 segment 0 today | `CpuVisible`, size 256 MiB, `CpuTranslatedAddress = BAR1_PA` | `CpuVisible`, size capped at 30 GiB |
| CPU access to VRAM beyond the window | impossible through BAR1; CPU-visible allocations must live in the first 256 MiB (VidMm-internal reserves at FB base compete for it) | any VRAM offset is CPU-reachable at `BAR1_PA + offset` |
| GPU access | unaffected: GMMU page tables address all of FB (`MapAttr::default_vram`); BAR1 size only bounds the *CPU* window | unaffected, plus CPU staging of any allocation |
| Present blit path (a) WC copy | only scanout surfaces inside the visible window can be CPU-streamed; anything else must use CE DMA path (b) | path (a) available for the whole scanout |
| BAR1 VA identity (`bar1_identity_extent`) | 256 MiB ⇒ 1 partial 512 MiB PD0 span | 32 GiB ⇒ 64 PD0 pages |

**[A]** Two consequences follow for the KMD segment plan. First, on a small BAR the
*invisible* remainder must still be representable as GPU memory: today QuerySegment4
emits no descriptor for it, so VidMm sees only 256 MiB of local memory plus the
system aperture — allocations that need local VRAM beyond the CPU window have
nowhere to go until a non-`CpuVisible` local segment (or a single segment sized to
usable FB with `CpuVisible` limited by banking/`CommitLimit` semantics) is reported.
Which shape is correct is OPEN Q6; Microsoft's guidance ("expose a single
`CpuVisible` segment" after a successful resize) covers only the resized case.
Second, the 30 GiB hard cap in `fill_segment_descriptor4` is a 32 GiB-RTX-5090-shaped
constant; on a 16 GiB card with a 16 GiB BAR it is inert (`min` picks BAR1 size), but
it also ignores probed `fb_length` and top-of-VRAM reserves — the honest replacement
is `visible` minus cited top reserves, computed from reported values (step 3 below).
**[A]**

**[A]** Reserved ranges interact with the split: `PhysicalMemory::reserve` refuses a
range crossing the visible/invisible boundary with `OutOfRange`
(`vram_vaspace_model.rs:1006-1035`), and `apply_reserve_set` splits a straddling
range only at the visible-segment end (`docs/VRAM_VASPACE_MODEL.md:29`). A 256 MiB
BAR therefore makes boundary-straddling carves (e.g. a display instance carve or a
caller reserve near FB base+256 MiB) split/refuse where the full-VRAM BAR accepts
them whole. This is planner-correct and must be preserved when the BAR size becomes
runtime-detected: never clamp `bar1_size` up to `fb_length` in the planner inputs.
**[A]**

## DMA and mapping implications

- **CPU mappings are made by dxgkrnl, not by whole-BAR `MmMapIoSpaceEx`.** For a
  `CpuVisible` segment, VidMm maps CPU virtual addresses directly via
  `CpuTranslatedAddress` (Microsoft, "Mapping Virtual Addresses to a Memory
  Segment": the allocation offset in the segment equals its offset in the PCI
  aperture). The KMD must not `MmMapIoSpaceEx` a 32 GiB BAR: that would consume
  system VA/page-table resources for the entire aperture, pin a translation the
  driver would then have to keep coherent with VidMm's own CPU-visible mapping
  lifecycle, and buys nothing — the KMD's own BAR1 needs today are 4 KiB probes.
  **[A]**
- **Cache attributes:** the existing BAR1 probes use `PAGE_NOCACHE`
  (`dxgk.rs:2156-2160`), which is correct for a read/write/restore probe but is the
  wrong attribute for bulk CPU→VRAM staging (path (a) wants write-combining).
  `PAGE_WRITECOMBINE` (WDK `0x400`) is **not** yet declared in this codebase's NT
  surface, which today defines only `PAGE_READONLY`/`PAGE_READWRITE`/`PAGE_NOCACHE`
  (`kernel-wddm/src/nt.rs:20-22`) plus `MM_WRITE_COMBINED` for DMA-cache allocation
  (`nt.rs:27`); a future staging-window step would add the declaration. That window
  must be page-bounded, mapped WC, unmapped exactly once, and its
  `[PA, PA+len)` range checked against the *visible* window
  (`PA ∈ [bar1_pa, bar1_pa + bar1_size)`) before the call. CPU access beyond BAR1
  size through a stale WC mapping is exactly the failure a resize creates.
  **[A]**
- **GPU DMA is not BAR1-bound.** Device DMA to system memory goes through the
  GMMU/GART apertures and DMA buffers are allocated by the KMD's DMA path
  (`dma.rs`, `MM_WRITE_COMBINED` at `dma.rs:50-52`); BAR1 size changes only which
  VRAM the *CPU* can stage through, not which VRAM engines can reach. A small BAR
  therefore degrades CPU staging (present path (a)) and CPU-visible allocation
  capacity, never engine reach. **[A]**
- **BAR1 mode register:** the KMD already forces GB202 BAR1 into PHYSICAL VID_MEM
  mode (base 0) so CPU BAR1 writes land 1:1 at the GPU-PTE offset
  (`dxgk.rs:2139-2151`). That 1:1 property is what makes
  `CpuTranslatedAddress = BAR1_PA` with segment offset == FB offset sound for any
  BAR1 size; if a future platform reports a non-zero BAR1 window base, the segment
  base arithmetic must change with it (OPEN Q8). **[A]**

## Firmware, Windows, and why this driver must not resize by itself

**[A]** The chain of custody for BAR1 size is: **UEFI firmware** enumerates the
device and programs BARs at POST (Above 4G Decoding controls whether 64-bit MMIO
windows may be placed above 4 GB — a *placement* knob, distinct from the ReBAR
*size* knob, though firmware usually gates one behind the other); **Windows**
then renegotiates/resizes on WDDM v2+ systems ("mostly invisible to the
kernel-mode driver", Microsoft page above); the **KMD observes** the result in the
translated resource list. The open Linux NVIDIA driver resizes in the OS PCI layer
(`pci_resize_resource`, `nv-pci.c:460-572`) because Linux expose that as a driver
operation and the NVIDIA regkey opts in. For Windows, the sources read name no
driver-visible opt-in (caps bit, INF key, or DDI) by which a display miniport
requests a resize, and the Microsoft page does **not** state that renegotiation
completes before `StartDevice` nor that no sanctioned call exists — it states
only that Windows renegotiates after firmware initialization, that this is
"mostly invisible to the kernel-mode driver", and that on success the driver
observes the maximum size and should expose a single `CpuVisible` segment.
Until OPEN Q3 closes, the only defensible posture is observe-only: assume no
miniport resize call is available. **[A]**

**[A]** A config-space write to the ReBAR control register is classified
**MUTATING** in this repo's gate vocabulary (`docs/GATE5_RM_SEQUENCE.md` convention):
enlarging BAR1 changes the aperture the *same bridge window* must contain, can move
BAR2/BAR3, requires memory decode off and no PCI transactions in flight (Microsoft:
the OS keeps the display showing a static image during renegotiation), must be
restored identically across power transitions (the BUG_3249028 WAR above), and on a
shared host GPU would corrupt the host driver's live aperture. Therefore: **no
resize write in the KMD, on any host, at any gate.** If a small-BAR system ever
needs resizing, the honest venue is firmware setup (Above 4G + Re-Size BAR support)
or a separately approved VM-only experiment — tracked as step 6, not implemented by
this spec. **[A]**

## VFIO / QEMU implications

**[A]** In a VFIO passthrough guest the BAR1 size is whatever the host/QEMU device
model presents: the guest firmware (OVMF) must have a 64-bit MMIO window large
enough for BAR1 (that window's size is host-configurable via the
`opt/ovmf/X-PciMmio64Mb` fw_cfg knob — EDK II `OvmfPkg/RUNTIME_CONFIG.md`, cited in
Provenance; recent OVMF sizes the window from CPU address bits by default, so the
knob is rarely needed — but which value, if any, the repo's VM setups pass is
UNVERIFIED, OPEN Q9), and the guest KMD's translated BAR1 will match the *host-side*
size at device-bind time. Current QEMU exposes a **static** ReBAR capability to
VFIO guests (bitmap masked to the single current size, control effectively
read-only), so a guest-side detector will read "supported = {current size}" and
must treat "max == current" in-guest as normal, not as failure. Older QEMU hid the
capability entirely; a detector must also handle "capability absent in guest"
without failing StartDevice (fail-closed-to-current-size, §detector contract 4).
**[A]**

**[A]** This repo's own VFIO bring-up records a guest-visible 32 GiB BAR1 on the
RTX 5090 (`reports/wave14-...md:21`, `reports/wave15-...md:22` — pre-existing repo
records cited as provenance, not re-verified here). Host-side pre-sizing (firmware
Re-Size BAR enable, or a Linux host `resource*_resize` write before binding
`vfio-pci`) is a host/operator action outside this driver; the KMD spec only
requires that both worlds — 256 MiB guest BAR and full-VRAM guest BAR — produce a
correct segment plan (steps 1–3). **[A]**

## Ranked wiring steps (smallest honest first, each with its offline proof)

All steps are `[A]` design; none is implemented by this document. "Offline proof"
means host-side: pure-model unit tests plus the repo validation gate
(`tools/validate_all.ps1`: fmt, clippy `-D warnings`, workspace tests, `.sys` build,
PE hygiene) and the KMD host type-check (`docs/KERNEL_WDDM_HOST_CHECK.md`). No step
below involves a VM run, a GPU, or a config write. **[A]**

1. **Pure ReBAR decoder model** (`nv-win-core`, `#![no_std]`, `#![forbid(unsafe_code)]`):
   decode caller-supplied dwords into `{present, nbars, bar_idx, sizes_bitmap,
   current_code, current_bytes, max_bytes}` with fail-closed errors mirroring the
   detector contract above; `size_code -> bytes` checked arithmetic
   (`1 MiB << code`, code > 40 rejected as overflow-class, not wrapped).
   *Offline proof:* host tests over synthetic dwords — 256 MiB (code 8 / bit 12),
   32 GiB (code 15 / bit 19), bitmap with holes, `BAR_IDX != 1` entry skipped,
   `NBARs` 0 and 7 rejected, absent capability (all-zero) ⇒ `Absent`, current code
   not in bitmap ⇒ error, chain-walk table fixtures (next-offset 0 terminator,
   self-loop, unaligned, >64 entries). **[A]**
2. **KMD read-only seat:** add the sanctioned config-read FFI (BUS_INTERFACE_STANDARD
   `GetBusData` preferred; `IRP_MN_READ_CONFIG` as the alternative — one of them,
   not both), read the chain at `PASSIVE_LEVEL` in `StartDevice` after
   `extract_all_bars_from_cm_resource_list`, run step 1's decoder, klog
   `RebarCap` (chain offset, bitmap), `RebarCtrl` (bar_idx, current code),
   `RebarGeo` (decoded current bytes vs translated BAR1 size, max bytes), and store
   the decoded struct next to `ctx.bar1_size` (`dxgk.rs:1861-1862`). Zero writes.
   *Offline proof:* decoder tests (step 1) + KMD host type-check + IRQL audit
   (`docs/IRQL_AUDIT.md` baseline unchanged: the read is PASSIVE-only by
   construction and must be recorded as such); clippy/fmt gate. **[A]**
3. **Size-aware segment reporting:** make QuerySegment4 consume the geometry it
   already computes — segment 0 size = `visible` from
   `visible_invisible_sizes(probed_fb, bar1_size)` minus cited top-of-FB reserves
   (replacing the hard 30 GiB cap and the `probed_vram().unwrap_or(bar1.size)`
   fallback), decide the invisible-VRAM descriptor shape (OPEN Q6), and make
   `handle_bus_pci_bar_info` report the runtime `bar1_size` instead of unconditional
   full VRAM (`controls.rs:626-645`). All three are pure-function changes first.
   *Offline proof:* host tests parametrized over (256 MiB BAR / 32 GiB FB),
   (32 GiB BAR / 32 GiB FB), (BAR > FB), (BAR = 0), (FB unknown ⇒ refuse/fallback
   exactly as today); byte-exact descriptor tests in `rmapi/mod.rs` style; planner
   reserve-straddle tests at the 256 MiB boundary. **[A]**
4. **Mapping policy:** keep the prohibition on whole-BAR `MmMapIoSpaceEx` explicit in
   code review terms: KMD BAR1 touches stay 4 KiB `PAGE_NOCACHE` probes; if/when
   present path (a) needs a WC staging window, add a bounded window mapper that
   checks `[pa, pa+len) ⊆ [bar1_pa, bar1_pa + bar1_size)` in the pure model first
   (`present_blit_model` gains a visible-window precondition), maps with
   `PAGE_WRITECOMBINE`, and unmaps exactly once on every path.
   *Offline proof:* pure bounds-check tests (window ending exactly at BAR1 end,
   window crossing into invisible VRAM rejected, `bar1_size == 0` rejected);
   unsafe-site SAFETY audit regenerated (`docs/UNSAFE_SAFETY_AUDIT.md`). **[A]**
5. **Power-transition persistence check (read-only half of BUG_3249028):** cache the
   decoded `BAR_SIZE` code at StartDevice; on resume, re-read (step 2 seat) and
   klog a mismatch (`RebarPwr`) without writing anything back. The open driver's
   restore-write stays out (MUTATING, see below).
   *Offline proof:* decoder + lifecycle-ordering host tests (cache set-once,
   mismatch ⇒ log record, match ⇒ silent); no behavior change on the happy path.
   **[A]**
6. **Guarded resize stage (MUTATING — separate, user-approved, VM-only; not part of
   this spec's implementation steps):** only if a future stage is ever approved,
   preconditions would be: disposable VFIO VM, decode-off window, no PCI traffic,
   static display image, bridge-window fit for the new size plus BAR2/BAR3
   relocation, old-size rollback path, and post-write re-read verification — i.e.
   the Linux `nv_resize_pcie_bars` shape transplanted into a Windows stage whose
   driver-visible mechanism (OPEN Q3) is not named in the sources read.
   *Offline proof before any VM attempt:* the pure plan/rollback model of step 1
   extended with a write-plan encoder and a byte-identical rollback test — and even
   then, execution requires its own approval. Never on the host GPU. **[A]**

## OPEN questions

- **Q1 FIELD WIDTH:** `BAR_SIZE` is bits 12:8 in Linux `pci_regs.h` and the GA100
  published header, but bits 13:8 in the published GH100/GB100 headers. Decoded
  values ≤ code 15 (≤ 32 GiB) agree under both; a write path must resolve the field
  per architecture first. UNVERIFIED which width each GA10x/Ada SKU implements.
- **Q2 ADA OFFSET:** the inspected AD102 published regmap has no resize-BAR entry;
  whether Ada exposes the capability at a GA100-like PCFG offset or a GB100-like
  config offset is UNVERIFIED. The chain walk (step 2) sidesteps this; do not
  hard-code either offset.
- **Q3 WINDOWS RESIZE SEAT:** Microsoft states Windows renegotiates after firmware
  in WDDM v2+, but the sources read do not name the driver-visible opt-in (caps bit?
  INF? `DxgkDdiQueryAdapterInfo` type?) nor whether a miniport may request a resize
  through any sanctioned call. Until answered, the KMD seat is observe-only.
- **Q4 FIRMWARE DEPENDENCY:** whether Above 4G Decoding + Re-Size BAR are both
  enabled on any given test host/VM, and whether the guest's OVMF 64-bit MMIO
  window fits the requested BAR1, is per-platform operator state — UNVERIFIED here;
  the detector must (and does, per contract 4) work when the answer is "256 MiB".
- **Q5 VF REBAR (`0x24`):** SR-IOV VF BAR resizing shares the register layout
  (`nvpcie.h:360,397`) but this driver has no VF path; explicitly out of scope.
- **Q6 INVISIBLE SEGMENT SHAPE:** for a small BAR, should invisible VRAM be a
  second local segment without `CpuVisible`, or one local segment sized to usable
  FB with CPU visibility limited another way? Microsoft's single-`CpuVisible`
  guidance addresses only the post-resize case; the pure-model seam
  (`Vram` vs `CpuVisibleAperture`, `vidmm_model.rs:73-82`) supports either — decision
  needed before step 3 codes it.
- **Q7 30 GiB CAP REPLACEMENT:** `fill_segment_descriptor4`'s hard cap
  (`rmapi/mod.rs:1959`) vs an `fb_length`-derived usable-visible size minus cited
  top reserves (WPR2/FRTS/GSP heap): the exact reserve set per arch is reported by
  GSP-RM at runtime and not yet parsed by the session (seam documented at
  `gsp_session/ampere.rs:3365-3368`); step 3 must not guess it.
- **Q8 BAR1 WINDOW BASE:** the GB202 PHYSICAL VID_MEM forcing at `dxgk.rs:2139-2151`
  assumes base 0; whether every in-scope arch guarantees window-base-0 semantics for
  `CpuTranslatedAddress == BAR1_PA` is UNVERIFIED beyond GB202.
- **Q9 QEMU VERSION:** which QEMU/vfio-pci actually wraps the repo's VFIO test VMs,
  and whether it uses the static-ReBAR exposure (single-size bitmap) or hides the
  capability, is UNVERIFIED here and must be read from the VM configuration at run
  time, not assumed from upstream. The same applies to the guest MMIO window: the
  `opt/ovmf/X-PciMmio64Mb` knob is documented upstream (EDK II `RUNTIME_CONFIG.md`,
  Provenance), but whether the repo's VM configurations pass it, and with what
  value, is UNVERIFIED here.
- **Q10 POWER PERSISTENCE ON WINDOWS:** the BUG_3249028 WAR proves some SBIOS fail
  to restore `BAR_SIZE` across power transitions (Linux-side observation in open
  sources); whether Windows `pci.sys` guarantees restoration on the target
  platforms is UNVERIFIED — step 5 detects, never repairs.

## Verification status

**Open-source status for OPEN Q1–Q10: see [OPEN_SOURCE_REFERENCES.md](OPEN_SOURCE_REFERENCES.md) rows 23–28 `[A]`.**

**[A]** This spec adds no code. Step 1's decoder, step 2's seat, and step 3's
reporting changes are future work items, each gated on the offline proofs listed
above. Prior in-tree records of a 32 GiB BAR1 (`reports/wave14-...md:21`,
`reports/wave15-...md:22`, `HANDOFF.md`) are cited as repo provenance only; this
document ran no VM (`[VM]`) and no hardware (`[H]`) test, and performed no PCI
configuration-space reads or writes. **[A]**
