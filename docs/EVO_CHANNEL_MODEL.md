# EVO (NvDisplay) Channel Allocation Model (GA10x `C67x`, GSP-RM R570)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`evo_channel_model.rs`](../src/nvidia/src/gpu/display/evo_channel_model.rs) (with [`evo_channel_model/tests.rs`](../src/nvidia/src/gpu/display/evo_channel_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of the GA10x NvDisplay channel allocation sequence over GSP-RM: display-common/root allocation, per-channel pushbuffer registration, core (`0xC67D`) / window (`0xC67E`) DMA channel allocation, cursor (`0xC67A`) PIO channel allocation, teardown order with rollback, user-channel (PUT/GET) control-page semantics, and the notifier/ISO context-DMA descriptors bound afterwards — plus [`evo_ctxdma_model.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model.rs) (with [`evo_ctxdma_model/tests.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model/tests.rs)), the G5-7 N1 provision: display instance memory, RAMHT, ctxdma alloc/bind, DMA descriptors, and the instmem carve planner. Ticket G5-1. **[A]**

Scope note: packet *encoders* live in [`evo_core.rs`](../src/nvidia/src/gpu/display/evo_core.rs) / [`evo_window.rs`](../src/nvidia/src/gpu/display/evo_window.rs), ring bookkeeping in [`evo_ring.rs`](../src/nvidia/src/gpu/display/evo_ring.rs), notifier decode in [`evo_notifier.rs`](../src/nvidia/src/gpu/display/evo_notifier.rs), and the staged bring-up state machine in [`evo_bringup.rs`](../src/nvidia/src/gpu/display/evo_bringup.rs). This model covers the RM-object layer underneath them (what nouveau does in `r570_dmac_alloc` / `r570_disp_chan_set_pushbuf` / `r535_disp_init` and what RM validates in `disp_channel.c`). **[A]**

## Open-source provenance (`file:line`)

**[A]** Every class ID, control command, struct layout, byte offset, and flag below is derived from read-only open sources (`open-gpu-kernel-modules` 620.85.02, `linux-nouveau`, sibling `nvdriver`):

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc670.h:32,36-40` — `NVC670_DISPLAY` (`0xc670`), `NVC670_ALLOCATION_PARAMETERS` (`12` B; `numHeads`/`numSors`/`numDsis`). **[A]**
- `.../class/clc67d.h:32,76-79,126-135` — `NVC67D_CORE_CHANNEL_DMA` (`0xc67d`), `PUT` (`+0`) / `GET` (`+4`), `SET_CONTEXT_DMA_NOTIFIER` (`0x208`), `SET_NOTIFIER_CONTROL` (`0x20c`). **[A]**
- `.../class/clc67e.h:32,49-52,119-125,179-181` — `NVC67E_WINDOW_CHANNEL_DMA` (`0xc67e`), `PUT`/`GET`, notifier methods (`0x21c`/`0x220`), `SET_CONTEXT_DMA_ISO(b)` (`0x240+b*4`), `SET_OFFSET(b)` (`0x260+b*4`). **[A]**
- `.../class/clc67b.h:32` — `NVC67B_WINDOW_IMM_CHANNEL_DMA` (`0xc67b`). **[A]**
- `.../class/clc67a.h:31` — `NVC67A_CURSOR_IMM_CHANNEL_PIO` (`0xc67a`): the cursor channel is PIO, not DMA. **[A]**
- `.../class/cl0073.h:32` — `NV04_DISPLAY_COMMON` (`0x73`; the header name is `NV04_`, not `NV50_`). **[A]**
- `.../nvos.h:2876-2883` — `ChannelPBSize` (`PB_SIZE_4KB=0` .. `PB_SIZE_64KB=4`, 4-byte enum). **[A]**
- `.../nvos.h:2885-2902` — `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` (`sizeof` 40: instance `+0`, `hObjectBuffer` `+4`, `hObjectNotify` `+8`, `offset` `+12`, `pControl` `+16`, `flags` `+24`, `channelPBSize` `+28`, `subDeviceId` `+32`, 4 tail-pad bytes). **[A]**
- `.../nvos.h:2897-2899` — `CONNECT_PB_AT_GRAB` bit `1:1` (`YES=0`, `NO=1`). **[A]**
- `.../nvos.h:2904-2910` — `NV50VAIO_CHANNELPIO_ALLOCATION_PARAMETERS` (`sizeof` 16: instance `+0`, `hObjectNotify` `+4`, `pControl` `+8`). **[A]**
- `.../nvtypes.h:268,272,515` — `NvHandle` = `NvU32`, `NvBool` = `NvU8`, `NV_DECLARE_ALIGNED` (8-byte member alignment, hence the 8-byte struct alignments above). **[A]**
- `.../ctrl/ctrl2080/ctrl2080internal.h:1399,1403-1414` — `NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` (`0x20800a58`) and its params (`sizeof` 56: `addressSpace` `+0`, `physicalAddr` `+8`, `limit` `+16`, `cacheSnoop` `+24`, `hclass` `+28`, `channelInstance` `+32`, `valid` `+36`, `pbTargetAperture` `+40`, `channelPBSize` `+44`, `subDeviceId` `+48`, 4 tail-pad bytes). **[A]**
- `.../ctrl/ctrl0080/ctrl0080fb.h:171-172` — `ADDR_SYSMEM=1`, `ADDR_FBMEM=2`. **[A]**
- `open-gpu-kernel-modules/src/nvidia/generated/g_kern_disp_nvoc.h:1292-1298` — `PBTARGETAPERTURE` (`IOVA=0`, `PHYS_NVM=1`, `PHYS_PCI=2`, `PHYS_PCI_COHERENT=3`). **[A]**
- `.../g_kern_disp_nvoc.c:572-579` — GA102/GA103/GA104/GA106/GA107 route to `kdispGetPBTargetAperture_v03_00`. **[A]**
- `open-gpu-kernel-modules/src/nvidia/src/kernel/gpu/disp/arch/v03/kern_disp_0300.c:407-431` — aperture HAL: sysmem+coherent → `PHYS_PCI_COHERENT`, sysmem → `PHYS_PCI`, else `PHYS_NVM`. **[A]**
- `open-gpu-kernel-modules/src/nvidia/src/kernel/gpu/disp/disp_channel.c:49-104` — `dispchnParseAllocParams`: `hObjectNotify` is explicitly ignored ("not used in Display channel allocation"); `offset` becomes the initial GET/PUT; `flags` selects connect-at-grab. **[A]**
- `.../disp_channel.c:514-645` — `dispchnDestruct_IMPL`: free unbinds ctxdmas, unmaps, releases HW; purges satellite channels before the core; sends **no** pushbuffer unregister. **[A]**
- `.../disp_channel.c:829-908` — `kdispSetPushBufferParamsToPhysical_IMPL`: CPU-RM builds the same 56-byte struct from a ctxdma; validates `2^(channelPBSize+12)-1 <= limit` (lines 886-893); sets `valid=FALSE` only for the non-DMA (`else`) branch. **[A]**
- `linux-nouveau/.../nvkm/subdev/gsp/rm/r570/disp.c:15-31` — `r570_dmac_alloc`: handle `(oclass<<16)|inst` under the display root, `sizeof` params, sets only `channelInstance`/`offset`/`subDeviceId=BIT(0)`. **[A]**
- `.../r570/disp.c:34-77` — `r570_disp_chan_set_pushbuf`: `sizeof` control; HOST → sysmem/snoop-1/`PHYS_PCI_COHERENT`; `valid = ((oclass&0xff)!=0x7a)`; always `subDeviceId=BIT(0)`. **[A]**
- `linux-nouveau/.../nvkm/subdev/gsp/rm/r535/disp.c:46-59` — `r535_chan_user`: core `0x680000/0x10000`, window `0x690000+head*0x1000`, `0x7b` → `0x6b0000+head*0x1000`, cursor `0x6d8000+head*0x1000`. **[A]**
- `.../r535/disp.c:115-133,184-196` — `r535_curs_init` (PIO: `set_pushbuf(NULL)` then instance-only alloc) and `r535_dmac_init` (DMA: `set_pushbuf(mem)` then alloc with `suspend_put`). **[A]**
- `.../r535/disp.c:1423-1432` — `r535_disp_init`: root alloc `handle=oclass<<16`, **`argc=0`** (the 12-byte `NVC670_ALLOCATION_PARAMETERS` is *not* sent on the GSP path). Teardown (`r535_disp_fini`, lines 1405-1421) frees root, then common; channels are freed earlier by their owners. **[A]**
- `linux-nouveau/.../nvkm/subdev/gsp/rm/r535/rpc.c:420-432` — `r535_gsp_cmdq_get` uses `kvzalloc`: unset alloc/control fields are zero. **[A]**
- `linux-nouveau/.../dispnv50/disp.c:231-325` — `nv50_dmac_create`: 4 KiB coherent pushbuffer, sync ctxdma (`NV_DMA_IN_MEMORY`/VRAM/RDWR, 4 KiB window) + whole-VRAM ctxdma; **no ctxdmas on Blackwell** (lines 282-289). **[A]**
- `linux-nouveau/.../dispnv50/wndw.c:57-115` — per-framebuffer ISO ctxdma (VRAM/RDWR/whole aperture, GF119 LP page + kind). **[A]**
- `linux-nouveau/.../dispnv50/corec37d.c:82-101` — notifier arm (`NOT_BEGUN`) and 2000 ms `FINISHED` wait (reused by the C57D/C67D core driver). **[A]**
- `linux-nouveau/include/nvhw/class/cl507c.h:60-63` — user-channel `PUT_PTR`/`GET_PTR` are bits `11:2`: PUT/GET hold **byte** offsets. **[A]**
- `linux-nouveau/include/nvif/class.h:107-111,164,177` — `GA102_DISP=0xc670`, `GA102_DISP_CORE_CHANNEL_DMA=0xc67d`, `GA102_DISP_WINDOW_CHANNEL_DMA=0xc67e`. **[A]**
- Sibling `nvdriver/.../display_channels.rs:233,3864-3871` (user BAR0 map) and `.../kernel/gsp_route.rs:5690-5697` (aperture `3/2/1` selection) corroborate the HAL mapping. **[A]**

`sizeof`/offset claims were additionally verified by compiling a probe with `gcc` against the real open headers (`nvos.h`, `ctrl2080internal.h`, `clc670.h`): DMA params `size=40`, PIO params `size=16`, pushbuffer params `size=56`, root params `size=12`, all offsets as listed. **[V]**

## Wire formats

### `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` (40 bytes)

Sent as the RM-alloc params for every DMA channel (`0xC67D` core, `0xC67E` window, `0xC67B` WindowImm). The "NV50VAIO" prefix is the historical class-family name of these *parameter structs*, not a separate RM object: the ticket's "NV50VAIO?" resolves to "the struct family in `nvos.h:2885-2910`", allocated *under* the display root with the channel class ID. **[A]**

| Offset | Field | R570 value (fresh channel) | Notes |
|---|---|---|---|
| `+0` | `channelInstance` | instance (core 0) | **[A]** `nvos.h:2887`, `r570_dmac_alloc` |
| `+4` | `hObjectBuffer` | 0 | pushbuffer ctxdma is a CPU-RM-path field; GSP carries the pushbuffer in the internal control instead **[A]** `disp_channel.c:860-868` |
| `+8` | `hObjectNotify` | 0 | **explicitly ignored by RM** (warning only) **[A]** `disp_channel.c:84-87` |
| `+12` | `offset` | 0 fresh; saved PUT on resume | initial PUT/GET **[A]** `nvos.h:2892`, `r535_dmac_init` |
| `+16` | `pControl` | 0 | UDISP mapping aid, CPU-RM only **[A]** `nvos.h:2893` |
| `+24` | `flags` | 0 (`CONNECT_PB_AT_GRAB_YES`) | bit `1:1` **[A]** `nvos.h:2895-2899` |
| `+28` | `channelPBSize` | 0 (`PB_SIZE_4KB`) | RM checks `2^(v+12)-1 <= limit` **[A]** `disp_channel.c:886-893` |
| `+32` | `subDeviceId` | 1 (`BIT(0)`) | R570 only; R535 sent 0 **[A]** |
| `+36` | tail padding | 0 | C `sizeof` rounding to align 8 **[V]** gcc probe |

### `NV50VAIO_CHANNELPIO_ALLOCATION_PARAMETERS` (16 bytes)

Cursor (`0xC67A`) alloc params: `channelInstance` `+0` = head, `hObjectNotify` `+4` = 0 (ignored, `disp_channel.c:99-102`), `pControl` `+8` = 0. Nouveau sets only the instance (`r535_curs_init`). **[A]**

### `NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS` (56 bytes)

Sent on the GSP-internal subdevice (`0x20800a58`) **before** each channel alloc. R570 values for a 4 KiB host-coherent ring: **[A]**

| Offset | Field | HOST/coherent | NCOH sysmem | VRAM | Cursor (`NULL`) |
|---|---|---|---|---|---|
| `+0` | `addressSpace` | 1 | 1 | 2 | 0 |
| `+8` | `physicalAddr` | PA | PA | PA | 0 |
| `+16` | `limit` | `size-1` | `size-1` | `size-1` | 0 |
| `+24` | `cacheSnoop` | 1 | 0 | 0 | 0 |
| `+28` | `hclass` | class | class | class | class |
| `+32` | `channelInstance` | inst | inst | inst | head |
| `+36` | `valid` | 1 | 1 | 1 | **0** |
| `+40` | `pbTargetAperture` | **3** | 2 | 1 | 0 |
| `+44` | `channelPBSize` | 0 | 0 | 0 | 0 |
| `+48` | `subDeviceId` | 1 | 1 | 1 | 1 |

R535 differences (same struct): `pbTargetAperture` was left 0 (IOVA) and `subDeviceId` left 0 — the aperture/sub-device wiring is new in R570 (`r535_disp_chan_set_pushbuf` vs `r570_disp_chan_set_pushbuf`). The 620.85 GSP in use here is R570-family, so R570 values apply. **[A]**

### Display root (0 params on GSP)

`NVC670_ALLOCATION_PARAMETERS` (`numHeads`/`numSors`/`numDsis`, 12 bytes, `clc670.h:36-40`) exists in the headers but nouveau's GSP path allocates the root with `argc=0` (`r535_disp_init`); the struct is for the CPU-RM path. Handle is `class << 16` (`0xC6700000`); channel handles are `(class << 16) | instance`. **[A]**

## Bring-up / teardown order

Per channel (`r535_dmac_init` / `r535_curs_init`): **[A]**

1. `set_pushbuf(class, instance, memory)`: internal control `0x20800a58` on `(internal_client, internal_subdevice)`. DMA channels pass the pushbuffer memory; the cursor passes `NULL` (→ `valid=0`, class+instance+sub-device only).
2. `dmac_alloc`: `RM_ALLOC(parent=display_root, handle=(class<<16)|inst, class, sizeof(params))`.

Whole-adapter order (`nv50_dmac_create` callers, `r535_disp_init/fini`): sync-BO (VRAM page for notifiers) → display-common (`0x73`) → display-root (`0xC670`, empty params) → core channel → core init methods (`SET_CONTEXT_DMA_NOTIFIER` + window usage bounds, `corec57d_init`) → window channels (instances from `windowPresentMask`, `r570_disp_get_static_info`) → notifier arm → kick. Window instances come from the `windowPresentMask` static-info query, never hardcoded. **[A]**

Teardown is the exact reverse — channels (window before core; RM additionally purges satellites when the core is freed, `dispchnDestruct_IMPL`), then root, then common (`r535_disp_fini`, `nv50_dmac_destroy`). **No pushbuffer unregister is ever sent**: neither nouveau's `r535_chan_fini` (bare `rm_free`) nor RM's `dispchnDestruct_IMPL` emits a `valid=FALSE` update. The `else { valid = NV_FALSE }` branch in `kdispSetPushBufferParamsToPhysical_IMPL` (`disp_channel.c:897-900`) is the *PIO-channel setter*, not a teardown path. **[A]**

## PUT/GET / user-channel semantics

- User control pages (`r535_chan_user`): core `BAR0 0x680000` size `0x10000`; window `0x690000+inst*0x1000`; WindowImm `0x6B0000+inst*0x1000`; cursor `0x6D8000+inst*0x1000` (size `0x1000` each). Sibling `nvdriver/display_channels.rs:233,3864-3871` agrees. **[A]**
- `PUT` at `+0`, `GET` at `+4` (both C67D/C67E headers). The registers hold **byte** offsets in bits `11:2` (`cl507c.h:60-63`, the view nouveau programs with `NVIF_WV32(..., PUT, PTR, dwords)` which shifts into place): valid values are `0..0xFFC` step 4, covering a 4 KiB ring. `clc67d.h:76-79` / `clc67e.h:49-52` describe the same 10 significant bits as `9:0`. **[A]**
- Fresh channel: `PUT == 0 && GET == 0` (nouveau's fresh `offset=0`; `evo_bringup`'s `InitialControl` gate). Resume passes the saved PUT (`r535_dmac_fini` / `r535_core_fini` snapshot BAR0 first). **[A]**
- Idle = `GET == PUT`, but completion additionally requires the notifier slot to read `FINISHED` (`corec37d_ntfy_wait_done`, 2000 ms; `evo_bringup::poll` drains both). Ring-space waits keep a 5-dword gap from GET (`nv50_dmac_free`: "NVIDIA stay 5 away from GET"). **[A]**

## Notifier / ISO context DMAs (post-alloc, KMS layer)

On the GSP path the *pushbuffer* has no context DMA (`hObjectBuffer=0`); the notifier and scanout-surface bindings still do (pre-Blackwell; Blackwell drops ctxdmas entirely, `nv50_dmac_create`): **[A]**

- Sync/notifier ctxdma: `NV_DMA_IN_MEMORY` (`0x3D`), target VRAM, RDWR, one 4 KiB page of the sync BO (`dispnv50/disp.c:291-304`), programmed via `SET_CONTEXT_DMA_NOTIFIER` + `SET_NOTIFIER_CONTROL` (`0x208`/`0x20C` core, `0x21C`/`0x220` window). Handles (`0xF0000000`) are nouveau-chosen, not NVIDIA's (`handles.h`). **[A]**
- ISO ctxdma: per-framebuffer-kind object, VRAM/RDWR/whole aperture (`dispnv50/wndw.c:88-115`), programmed via `SET_CONTEXT_DMA_ISO(0)` + `SET_OFFSET(0) = addr >> 8` (`wndwc67e_image_set`). RM requires ISO/NISO ctxdmas 4 KiB aligned (`disp_channel.c:699-711`). **[A]**
- Notifier slot layout (16 bytes: status/present-count/field/flip-type word, reserved word, timestamp lo/hi) is `clc67d.h:34-54`, already decoded by `evo_notifier`. Nouveau arms with `NOT_BEGUN` + zeroed words (`corec37d_ntfy_init`); `evo_notifier::arm_notifier` uses NVKMS's invalid-timestamp markers instead — both converge on `NOT_BEGUN`; the timestamp-marker convention differs. **[A]**

## StopBudget coordination (Ember stop lane)

**[A]** `DxgkDdiStopDevice`/`RemoveDevice` gate five phases with the shared `StopBudget` (5 s default, `KdStopP` records, [`dxgk.rs:2196-2319`](../kernel-wddm/src/dxgk.rs:2196), [`stop_trace.rs`](../kernel-wddm/src/dxgk/stop_trace.rs), [`STOP_DEVICE_LATENCY.md`](STOP_DEVICE_LATENCY.md)). Gate5 rollback reuses the same budget and tick (`gate5_rollback_model::simulate_rollback` builds a `StopBudget`); [`gate5_budget_fit.rs`](../src/nvidia/src/gpu/display/gate5_budget_fit.rs) proves the fit and pins the mapping `undo_stop_phase`: `LocalAlways` undo steps → `Cleanup` exemption (proceed past expiry; CPU-only journal/gate ops the kernel's poller rule does not govern — the kernel `Cleanup` phase additionally requires the poller confirmed stopped before unmapping BAR0, and a wedged poller early-returns before `ChannelTeardown` entirely, so G5 objects leak-safe rather than freed under a live poller); `QuiesceGate` (`ProveQuiesce`) and engine legs → `ChannelTeardown` (deadline-clamped to their `budget_ms` slices); link/stream/display legs (`BlankHead`, SOR power, stream/link clears, AUX D3) → `GspStop`. Skip semantics proven by differential tests against the real executor: clean runs agree row-for-row (`Ran`↔`Ok`, `SkippedBudget`↔`SkippedBudget`, same final tick) across budgets {0,1,285,1000,1850,2234,2285,5000} and prefixes; once blown the first-blown phase is sticky and no later bounded step starts; locals always run; totals saturate. Full 16-step plan costs 2285 ms of the 5000 ms budget (2715 ms headroom for one slow RPC leg); minimum fitting budget is exactly 2285. The same module proves the combined handle space disjoint (1 root + 73 EVO channels + 3 RAMHT binds + 15 journal bits + 64 engine seeds = 156, zero collisions; RAMHT keys scoped per-chid so a shared sync handle across channels is legal, same-chid collisions rejected) with child-before-parent free order. **[A][V]**

## Cross-model seams (main `86baf4a`)

- **G5-2 method stream** (`evo_method_stream.rs`): `evo_notifier::NotifierSlot` carries a `NotifierCtxDma` descriptor and a record index. The Window `IsoProgram` is resolved from the G5-5 `ScanoutAlloc` plus this model's `IsoCtxDma`; it carries the handle, 256-byte offset units and pitch units. G5-2 checks the encoded offset against the shared 1024-byte alignment rule. These are complementary layers (method payloads vs RM DMA binding), with no duplicate handle descriptors. **[A]**
- **G5-3 RM sequence** (`gate5_rm_sequence_model.rs`): `Nvc670AllocParams` carries the same 12 bytes as `DisplayRootAllocParams` here (planner carrier + encoder vs wire-layout witness); `cross_root_params_agree_with_g5_3` pins them byte-identical. Its doc's **OQ-5** ("whether GSP-RM expects them at all") is **answered by this ticket**: the GSP path allocates the display root with zero params (`r535_disp_init`, `r535/disp.c:1423-1432`); the 12-byte struct is CPU-RM-path only. G5-3's `AllocNvc670Display` step args (`num_heads`, `num_sors`) remain valid as *planner* inputs; they must not be sent as alloc params on GSP. (OQ-5 closure itself is left to the G5-3 owner/orchestrator.) **[A]**
- **G5-4 vblank path**: IRQ/PDISP-register layer (`VBLANK_HW_PATH.md`); no EVO channel-alloc overlap, no contradictions. **[A]**
- **G5-5 scanout surface** (`vram_vaspace_model.rs`): `ScanoutAlloc` owns VRAM placement + residency and explicitly excludes the ISO handle ("UNVERIFIED on GSP-RM for WDDM"); `IsoCtxDma` here is the RM binding descriptor for that handle (VRAM/RDWR/whole-aperture per nouveau's GSP path). The WDDM handle-management half stays with G5-5/KMD. **[A]**
- **G5-6 rollback** (`gate5_rollback_model.rs`): unwinds Window-then-Core like `EvoChannelSequencer::tear_down`; different layer (modeset rehearsal vs RM objects), same order. This module is gate-agnostic: the KMD applies `evo_gate_model` / `hw_gate` before executing any plan. **[A]**

## N1 provision: ctxdma / RAMHT / instance memory (`evo_ctxdma_model`)

G5-7 N1 (HIGH, gate-5 NO-GO): nothing builds the ctxdma/RAMHT objects for the C67E scanout and notifier path, and display instance memory is a hard-coded VRAM block nothing reserves. The pure half now lives in [`evo_ctxdma_model.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model.rs) (with [`evo_ctxdma_model/tests.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model/tests.rs)); the KMD/VidMm half is scoped below. **[A]**

Provenance additions (all open, `file:line`): `ctrl2080internal.h:904-913` (`WRITE_INST_MEM`, 24 B); `class/cl0002.h:42` (`NV01_CONTEXT_DMA = 0x02`); `nvos.h:1612-1619` (`NV_CONTEXT_DMA_ALLOCATION_PARAMS`, 32 B) and `nvos.h:305-307,338-344,376-378` (`NVOS03_FLAGS_*`); `ctrl/ctrl0002.h:147-153,169` (BIND `0x20102`, 4-byte `{hChannel}`; UNBIND `0x20103` exists); `nv_memory_type.h:30-32` (WC = 2); `swref/published/disp/v03_00/dev_disp.h:27-33` (HW chids: core 0, win `1+i`, winim `33+i`, curs `73+i`); open `nvidia-modeset/src/nvkms-ctxdma.c` (alloc/bind/free lifecycle, syncpt-GC retry); `nvkms-rm.c:2835-2838,2958-2961` (notifier/pushbuffer flags), `:5948-5976` (surface flags + bind to core and every layer), `:2932-3054` (`RmAllocEvoChannel`: `hObjectBuffer` set on CPU-RM, offset 0, fail→free rollback), `:3066-3139` (`RmFreeEvoChannel`: bare channel free + DMA frees); nouveau `r535/disp.c:1478-1497` (64 KiB VRAM instmem + `WRITE_INST_MEM`), `:1668-1670` (RAMHT in inst), `:150-155` (`r535_dmac_bind` context), `ga102.c:135,150` (`ramht_size = 0x2000`); `nvkm/core/ramht.c:30-99,141-162` (hash/probe/8-byte entries); `nvkm/engine/dma/usergv100.c:38-60,105-117` (24-byte descriptor; GA102 uses `gv100_dma`). All struct offsets re-verified with `gcc` against the real headers. **[A][V]**

What G5-1 provides (pure, tested): `DisplayInstMem::reserve` (64 KiB / 64 KiB-aligned / VRAM-required validator replacing the `0x0200_0000` hard-code) + exact `WRITE_INST_MEM` encoder; `DisplayRamht` (1024-entry hash/probe/insert/search/remove mirror + 8-byte `[handle, context]` entry encoder with the `(chid<<25)|(client&0x3fff)|(inst<<9)` context word); HW chid table + bind eligibility (core/window only — WindowImm and cursor carry no `.bind` op); `CtxDmaAllocParams` (32 B) with the three nvkms flag recipes + `BIND` encoder; `DmaobjRange` 24-byte gv100 descriptor encoder + `flags0` builder; `InstMemCarve` bump planner (RAMHT `[0, 0x2000)` + 24-byte descs at 16-alignment); `CtxDmaPhase` lifecycle order (alloc → bind → idle-verify → free). **[A][V]**

Left to G5-5 / KMD lead (out of G5-1's lane): carving the 64 KiB block out of VidMm segment 0 (or reporting it reserved) so VidMm cannot place over it; choosing the producer route (CPU-RM alloc+bind via GSP RPC — UNVERIFIED whether GSP-RM implements `0x20102` for display — vs nouveau-style host writes of descriptor + RAMHT entries into instmem); replacing the `0xbeef_0001` fixture with real handles; performing the writes (this model only plans/encodes). The KMD-side closure of all four is specified in [EVO_CTXDMA_KERNEL_WIRING_SPEC.md](EVO_CTXDMA_KERNEL_WIRING_SPEC.md) (carve decision: top-of-segment static carve; producer verdict: host-written). **[A]**

## Divergences from current repo code

### D1 (HIGH, `kernel-wddm`): pushbuffer aperture 2 instead of 3

`ampere_evo_register_pb` originally wrote `pb[40..44] = 2` while commenting it as `PHYS_PCI_COHERENT`; `PBTARGETAPERTURE` (`g_kern_disp_nvoc.h:1292-1298`) numbers `PHYS_PCI=2`, `PHYS_PCI_COHERENT=3`. For the host-coherent (`addressSpace=1`, `cacheSnoop=1`) pushbuffer the kernel allocates, RM's own GA104 HAL (`kdispGetPBTargetAperture_v03_00`), nouveau's R570 setter, and sibling `nvdriver/gsp_route.rs` all select **3**. **Fixed in the KMD source:** the shared `ampere_evo_register_pb` helper now writes 3 for both Core and Window registrations, and the D1 source test is enabled. GSP-RM's runtime reaction is still unverified because the consumer is closed firmware; this source correction does not claim a VM result. **[A][V]**

### D2 / X9 (MEDIUM, `evo_bringup` + `gate5_rollback_model`): unregister step has no precedent — REMOVE

`WireAction::Unregister` (`evo_bringup/wire.rs`, `valid=false` pushbuffer control on teardown) cites `disp_channel.c:854-856,897-905`, but those lines are the *PIO-channel branch of the setter*, not a teardown path. G5-7 follow-up X9 asked to settle this for rollback; re-verified against **five** independent open sources, all agreeing teardown/unwind sends **no** pushbuffer unregister: (1) nouveau GSP `r535_chan_fini` = bare `rm_free` (`r535/disp.c:67-70`); (2) CPU-RM `dispchnDestruct_IMPL` unbinds ctxdmas, unmaps, releases HW (`disp_channel.c:514-645`); (3) the pushbuffer setter has exactly two callers, both setup paths — `dispchnConstruct_IMPL` (`disp_channel.c:202`) and `dispchnGrabChannel_IMPL` (`disp_channel.c:350`); (4) open nvkms `RmFreeEvoChannel` (`nvkms-rm.c:3066-3139`) frees the event, unmaps control, sets `PRESERVE_HW` only for Unix console-restore, then bare-frees the channel and both DMAs; (5) even `NV0002_CTRL_CMD_UNBIND_CONTEXTDMA` (`0x20103`), which *does* exist for ctxdmas, has zero callers in open nvkms — teardown is bare free everywhere. The `EvoChannelSequencer` here already implements the verdict (free-channels → free-root → free-common, oracle-pinned zero controls on teardown). **Applied:** `WireAction::Unregister` + `Step::UnregisterPushBuffer` deleted from `evo_bringup` (unwind now verifies retirement proof, then releases DMA with no control, at renamed `Step::RetirePushBuffer`; the `verified_pushbuffer_retirement` gate is unchanged), and `UndoStep::UnregisterPushBuffers` repurposed in place to `ReleasePushBuffers` (id 21, budget 400 ms, `PushBuffers` clearing, channels-freed dependency, and Held-on-unverified-retirement all preserved; only the nonexistent control-send is gone). `evo_bringup`'s wire encoders now delegate to this model's `r570_fresh` / `r570_register`, so the D1 aperture fix (value 3) lands in its golden traces too. **[A]**

### D3 (LOW, `kernel-wddm`): no cursor/PIO rule

`ampere_evo_register_pb` hardcodes `valid=1`. Nouveau sets `valid = ((oclass & 0xff) != 0x7a)` because the cursor class (`0xC67A`) is PIO with no pushbuffer (`clc67a.h:31`, `r570_disp_chan_set_pushbuf`, `r535_curs_init`). No live bug today (only core+window are allocated); any future cursor bring-up must use the `cursor()` constructors. **[A]**

### D4 (LOW, `kernel-wddm`): alloc retry loop is novel

`ampere_evo_core_alloc` retries the channel alloc up to 3 times with 3 s sleeps (10 s/8 s RPC timeouts). Nouveau attempts once and propagates the error (`r570_dmac_alloc`); resume reuses the saved PUT instead of retrying. Harmless but non-faithful; consider single-attempt + error propagation once D1 is fixed and the `EvoAlloc` stages discriminate the failure. **[A]**

### D5 (LOW, `kernel-wddm`): stage-3 control page is logged, not gated

`ampere_evo_core_alloc` / `ampere_evo_window_alloc` record PUT/GET after alloc but proceed regardless. Nouveau's fresh path implies `PUT==GET==0` (offset 0), and `evo_bringup` gates on it (`InitialControl`). Proposed: refuse (fail the gate, roll back) when either is nonzero, matching `is_initial_control_state`. **[A]**

### Confirmed matches (no action)

- 40-byte channel params with `channelInstance` `+0` / `subDeviceId` `+32 = 1` match R570 exactly (`ampere_evo_core_alloc`, `ampere_evo_window_alloc`, `evo_bringup/wire.rs` `Allocate`). **[A]**
- 56-byte pushbuffer layout/offsets match (`Register`); only the `+40` *value* is wrong (D1). `channelPBSize` 0 with `limit 0xFFF` satisfies RM's `2^(v+12)-1 <= limit` check. `[V]`-pinned by the gcc probe. **[A]**
- Display-root alloc with empty params (`ampere_evo_root`) matches `r535_disp_init` (`argc=0`); the 12-byte `NVC670_ALLOCATION_PARAMETERS` is correctly *not* sent. **[A]**
- Core `0x680000` / window `0x690000+inst*0x1000` control pages match `r535_chan_user`; byte-unit PUT/GET writes match `cl507c.h:60-63`. **[A]**
- `evo_bringup` teardown order (window → core → root → common) matches `dispchnDestruct_IMPL`'s satellite-first expectation. **[A]**

## Model components

- **Exact wire mirrors (`[A]`):** `#[repr(C)]` `ChannelDmaAllocParams` (40 B), `ChannelPioAllocParams` (16 B), `DisplayChannelPushbufferParams` (56 B), `DisplayRootAllocParams` (12 B, documented/not-sent) with compile-time `size_of`/`offset_of` asserts plus runtime layout tests. **[A]**
- **Byte-exact encoders (`[A]`):** explicit little-endian stores with zeroed padding; `r570_fresh` / `r570_register` / `cursor` constructors reproduce nouveau's field selection, including the `0x7A → valid=0` rule and `resolve_pb_aperture` (HAL mirror). **[A]**
- **Sequencer with rollback (`[A]`):** `ChannelPlan::build` validates handles/order/instances/pushbuffers before any I/O; `EvoChannelSequencer::bring_up` runs common → root → (register+alloc)×N and frees the exact completed prefix in reverse on failure (root only if it was allocated); `tear_down` reverses a full bring-up with zero unregister controls. **[A]**
- **Control-page + ctxdma helpers (`[A]`):** `user_channel_bar0` (the `r535_chan_user` table), `is_initial_control_state` / `is_channel_idle` / `put_get_in_range`, `NotifierCtxDma` / `IsoCtxDma` descriptors. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`evo_channel_model/tests.rs`](../src/nvidia/src/gpu/display/evo_channel_model/tests.rs) (18 tests) verify the `size_of`/`offset_of` layouts, byte-exact golden encodings (core/window DMA params, PIO params, HOST/NCOH/VRAM/cursor pushbuffer registrations incl. the aperture-3 vector), the aperture/size math, taxonomy/handles/BAR0 map, ctxdma descriptors, all 10 plan-validation rejections, a SimGpu-style scripted-transport oracle (golden bring-up trace, per-op rollback traces, rollback-failure reporting, teardown with zero controls, cursor trace), deterministic xorshift property tests (fault at every op index leaves zero live objects; frees exactly reverse the completed prefix; byte-identical replay; corrupt specs reject-or-run-clean), and a G5-3 cross-check pinning both 12-byte root-param definitions byte-identical. A `fuzz_models` integration test (see `src/nvidia/tests/fuzz_models.rs`) replays the sequencer against a seeded fault-injecting transport for the coverage gate. **[V]**

**[V]** Host unit tests in [`evo_ctxdma_model/tests.rs`](../src/nvidia/src/gpu/display/evo_ctxdma_model/tests.rs) (8 tests) verify the `WRITE_INST_MEM` (24 B) / ctxdma-alloc (32 B) / bind (4 B) layouts and golden encodings, instmem reservation rejections, the HW chid table and bind eligibility, RAMHT hash/probe/entry goldens with duplicate/full/not-found/channel-mismatch paths, the three nvkms ctxdma flag recipes, DMAOBJ descriptor/flags0 goldens and carve-planner exhaustion, strict lifecycle-phase advance, and a seeded RAMHT insert/search/remove property test (unique slots, probe termination, cookie recycling). A second `fuzz_models` test replays instmem/RAMHT/ctxdma/descriptor/lifecycle fuzz for the coverage gate. **[V]**

## UNVERIFIED items

- GSP-RM's runtime reaction to `pbTargetAperture=2` on coherent memory (D1): the consumer is closed GSP firmware; producer-side sources agree on 3. Needs a `[VM]` run after the fix.
- Whether physical RM clears pushbuffer registrations implicitly on channel free: five open sources agree no unregister is ever sent (X9), so implicit cleanup on channel free is the only consistent reading, but the firmware-side behavior itself remains UNVERIFIED.
- Whether GSP-RM implements `NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`) for display ctxdmas (CPU-RM route) or the KMD must write descriptors + RAMHT entries host-side (nouveau route): both encoders are provided; the route choice is the KMD lead's.
- The exact RAMHT hash/chid/context-word contract from RM's side: the model mirrors nouveau's writer (`ramht.c`, `r535_dmac_bind`) and RM's published chid numbers (`dev_disp.h`), which agree upstream; no open GSP-firmware reader to cross-check against.
- `channelPBSize` codes 1-4 (8-64 KiB rings) and VRAM-backed pushbuffers on the WDDM path: modelled from the headers/RM checks, never exercised here.
- Cursor/WindowImm channels on GA104: modelled from `r535_curs_init` / class headers, not wired to any gate.
- Live GSP-RM execution of this exact sequence on Windows WDDM (`[VM]`/`[H]`) remains UNVERIFIED.

