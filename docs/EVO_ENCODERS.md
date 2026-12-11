# Offline NvDisplay EVO encoder notes

**[A]** The two encoder modules are part of the `no_std` shared core. Their initial method values and packet order came from the sibling reference checkout's `nvdisp_pushbuf.rs` (`inc_method_hdr`, `CoreHeadModeset`, `encode_core_modeset`, `WindowFlip`, `encode_window_flip`, and helper packers), cross-checked with `display_channels.rs`, `display_kms.rs`, and the open-module functions `RmAllocEvoChannel`, `nvRMSetupEvoCoreChannel`, `nvRMAllocateWindowChannels`, `nvEvoUpdateC3`, and `EvoFlipC6`.

**[V]** The temporary crate tests compare emitted `u32` packet arrays to golden vectors derived from the sibling encoder's existing expected arrays and calculations. These are offline encoder tests only; they do not prove RM allocation, address mapping, submission, timing validity, link training, or scanout.

## New files and API

- `src/nvidia/src/gpu/display/evo_window.rs`: `encode_window_flip_pre_blackwell` for the Ampere/C6+ ISO context-DMA + offset form, and `encode_window_flip_blackwell` for the Blackwell CA7E 64-bit address form. Both encode XRGB8888 pitch-linear surfaces into caller-owned storage and return the number of `u32` words.
- `src/nvidia/src/gpu/display/evo_core.rs`: `encode_core_modeset` for one Core channel head and one SOR, with `Generation::Ampere` or `Generation::Blackwell`, typed `RasterTiming`, and explicit caller-supplied route/control/bounds values.
- Both modules declare `#![forbid(unsafe_code)]` and inherit `no_std` from the crate root. Validation and capacity errors leave caller buffers intact.

**[A] Rehearsal-only status:** the two `evo_window` packet encoders and
their `scanout_plan` wrapper are legacy packet rehearsal utilities. The
gate-6 repeated-flip path is `evo_method_stream::build_window_flip_stream`
fed by the KMD translator from a `ProgramFlip` outcome plus validated
allocation and DMA bindings. Do not route live KMD flips through the
legacy encoders; their deletion or API migration is a separate KMD-lead
decision.

The core encoder emits SOR control; Window ownership and usage bounds; display ID, output control, and head control; raster timing; pixel clock; output scaler and viewports; then Core UPDATE. Its zero input viewport origin, zero pixel-clock configuration, and caller-selected values are explicit packet inputs/defaults drawn from the oracle's encoder path. The encoder is a packet utility, not a complete validated modeset policy.

## Constant and field derivation table

The Rust modules use `// source:` comments for these packet constants.

| Encoded values | Source symbols |
| --- | --- |
| Method header `(count << 18) \| (offset & 0xfffc)` | `nvdisp_pushbuf.rs:inc_method_hdr` |
| Shared Window offsets `0x0308`, `0x0224`, `0x0298`, `0x02a4`, `0x0228`, `0x022c`, `0x0230`, `0x0200`. Ampere ctxDMA and offset `0x0240`, `0x0260`. | `nvdisp_pushbuf.rs:WIN_SET_*`, `WIN_UPDATE` |
| XRGB8888 format `0xe6` | `nvdisp_pushbuf.rs:DRM_FORMAT_XRGB8888`, `drm_fourcc_to_nvdisp_format` |
| Ampere pitch storage `0`, pitch units `pitch_bytes >> 6`, maximum `0x1fff` | `nvdisp_pushbuf.rs:pack_win_storage`, `pack_win_planar_storage` |
| CA7E ISO plane 0 high/low methods `0x0658/0x0670`, address low bits 31:4, target bits 3:2, pitch bit 1 clear, enable bit 0 set | `clca7e.h:863–875`, `nvkms-evo4.c:GetSurfaceAddress` and ISO address emission at lines 1768–1786 |
| SOR method base/stride, protocol nibble and owner mask | `nvdisp_pushbuf.rs:sor_set_control_off`, `pack_sor_set_control`, `SOR_PROTOCOL_*` |
| Window ownership/usage bounds offsets | `nvdisp_pushbuf.rs:win_set_control_off`, `win_format_usage_bounds_off`, `win_usage_bounds_off` |
| Head base/strides and head method offsets | `nvdisp_pushbuf.rs:head_base`, `HEAD_STRIDE_LEGACY`, `HEAD_STRIDE_BLACKWELL`, `HEAD_SET_*` |
| Raster/viewport coordinate packing | `nvdisp_pushbuf.rs:pack_xy15`, `pack_xy16` |
| Core UPDATE and scaler payloads | `nvdisp_pushbuf.rs:CORE_UPDATE`, `CoreEncoder::update`, `OUTPUT_SCALER_TAPS_2`, `OUTPUT_SCALER_TAPS_5` |
| Core programming order and representative values | `nvdisp_pushbuf.rs:encode_core_modeset`, tests `core_modeset_volta_turing_vs_blackwell_c9_stride_and_pclk` |
| Window programming order and representative values | `nvdisp_pushbuf.rs:encode_window_flip`, tests `window_flip_volta_c3_vs_ampere_c6_vs_blackwell_c9` |
| Channel allocation and update context | `display_channels.rs:nvdisp_v0300_channel_num`, open modules `RmAllocEvoChannel`, `nvRMSetupEvoCoreChannel`, `nvRMAllocateWindowChannels`, `nvEvoUpdateC3`, `EvoFlipC6` |

## Explicit limitations

- **[unverified]** The caller must establish that the selected SOR, head, and Window instance are supported by the actual RM class list and capability masks. These encoders validate packet-space bounds and payload categories, not device capabilities.
- **[unverified]** `window_format_usage_bounds`, `window_usage_bounds`, `control_or`, `head_control`, `display_id`, `update_flags`, and the C9 aperture are not inferred from the timing structure. They must come from the verified display configuration path. The encoder accepts those payloads only where the API explicitly requires them; it does not claim all such values are correct for a target monitor.
- **[unverified]** The C6+ pre-Blackwell encoder is intentionally scoped to the Ampere pitch-storage encoding. It must not be used for older C3/C5 channel classes, whose pitch storage payload differs.
- **[unverified]** Core raster bounds and known protocol/scaler values are checked, but the encoder does not validate sync/blank ordering, monitor limits, available pixel-clock range, DP bandwidth, link training, required interlocks, notifier semantics, or safe IRQL.
- **[unverified]** Converting a live WDDM primary segment reference to a CA7E address and aperture remains an integration task. See the [WDDM primary contract](WDDM_PRIMARY_SCANOUT_CONTRACT.md).

## Integration instructions

`evo_core`, `evo_window` and `scanout_plan` are declared in [the display module](../src/nvidia/src/gpu/display/mod.rs).

## Scanout plan

**[A]** The encoders and the new `scanout_plan` module are now public submodules of `gpu::display`. The crate root supplies `no_std`, and each encoder and the planner forbid unsafe Rust. `plan_scanout` emits one Core modeset, then one Window update into separate caller buffers. It returns their populated dword counts. Fixed staging arrays keep both outputs intact on error and preserve their unused tails on success. The staging sizes come from the encoder packet lengths and are annotated in the source. [Planner](../src/nvidia/src/gpu/display/scanout_plan.rs).

- **[A]** `ModeTiming` includes the existing `CoreModeset` and explicit Window control and update payloads. The caller chooses the route and supplies those values. The architecture must match the Core generation. The planner accepts pitch-linear XRGB8888 only, with nonzero surface dimensions equal to the active timing and totals at least as large as the active area. The Window encoder checks 64-byte pitch alignment, minimum bytes per row, and the encoded pitch limit.
- **[A]** Ampere takes a nonzero ISO context DMA handle and its base. Checked subtraction of that base from the supplied display-accessible address produces the byte offset. The Window encoder requires a 256-byte-aligned offset that fits in the 32-bit shifted field. Offset zero is valid at a nonzero base. Blackwell passes the resolved 64-bit address to the CA7E encoder, which checks 16-byte alignment and the pre-shifted aperture bits. A zero surface address is rejected on either path.
- **[V]** The scratch crate includes the modules beneath a `#![no_std]` root. It checks both 1080p60 packet streams dword-for-dword against the existing golden method order and surface payloads, using the 1080p60 raster coordinates for Core. Negative cases cover planner errors, reachable encoder validation errors, short buffers and unchanged outputs on failure.
- **[A] NOT implemented:** channel allocation, method submission, or completion. Allocation range and residency, link setup, and hardware synchronization are outside this packet planner. The separate [bring-up machine](EVO_BRINGUP.md) orchestrates allocation and completion through a platform implementation.

## GB202 CA aperture and method audit

**[A]** For a coherent WDDM system-memory scanout surface on discrete GB202, use physical PCI coherent (`0xc`) once the allocation has a resident, display-visible address resolved for that target. NVKMS selects physical PCI coherent for discrete GPU sysmem and IOVA for SoC sysmem. Its allocator queries the RM memory object's aperture and offset and can map it for display access. The WDDM equivalent must resolve the VidMm segment reference and preserve the mapping through scanout. The encoder accepts the packed target values `0x0` IOVA, `0x4` physical NVM (VRAM), `0x8` physical PCI, and `0xc` physical PCI coherent. Sources: open modules `class/clca7e.h:863–875` and `nvkms-evo4.c:66–107,1588–1649,1768–1786`.

| Status | Audit result |
| --- | --- |
| **FIXED [A]/[V]** | CA7E ISO target validation now accepts all four target encodings and rejects any bits outside the target field. The address-low payload preserves bits 31:4, clears the pitch-kind bit and sets enable. The goldens exercise all four apertures, including coherent PCI through the planner. Ampere packet vectors are unchanged. |
| **FIXED [A] (terminology)** | At `0x0308` and `0x0298`, CA7E names the methods `SET_PRESENT_CONTROL` and `SET_SIZE_IN`. Their offsets match the emitted stream. `SET_SIZE`, `SET_SIZE_IN`, and `SET_SIZE_OUT` have 16-bit dimensions. The encoder retains its conservative 15-bit crop/output limits. `SET_STORAGE` carries block height, while the ISO kind bit selects pitch. CA7E confirms X8R8G8B8 `0xe6` and plane-0 pitch bits 12:0. NVKMS programs the C6-family pitch in 64-byte units on the inherited flip path. Sources: `clca7e.h:123–173,203–208,302–313,863–875`, `nvkms-evo3.c:3935–3940`, `nvkms-evo4.c:2995–3008`. |
| **FIXED [A]/[V] (legacy method)** | CA7D confirms the SOR and Window method strides, the `0x800` head stride, the raster and viewport offsets, and the 31-bit low plus 4-bit high clock split. The planner omits the legacy `head_base + 0x74` write on both C67D and CA7D. Neither header defines a method there. The NVKMS C67D and CA7D raster paths omit the write as well. Sources: `clc67d.h:838–841`, `clca7d.h:311–330,363–385,492–512,832–878,957–995,1091–1094`, `nvkms-evo3.c:1511–1620,1700–1719`, `nvkms-evo4.c:193–286`. |
| **UNVERIFIED [A] (mode setup)** | NVKMS's CA raster path also programs minimum frame idle and HBlank delay. Those derived settings are absent from the planner. Window format and usage bounds and output routing are caller inputs. The golden's all-ones format bounds are a test sentinel, including bits outside the named CA7D fields. Header-defined values alone do not establish valid resource ownership or a trained link. Sources: `clca7d.h:385–436,492–512,645–705,1342–1344,1663–1665`, `nvkms-evo4.c:EvoSetRasterParams9,EvoSetRasterParamsCA`. |
| **UNVERIFIED [A] (update coordination)** | Both channels define UPDATE at `0x0200`. Value `1` in the goldens is release-ELV. Separate interlock methods are required when the update state calls for Core/Window coordination. The planner supplies no interlock packets or channel completion protocol, and the golden values are not submission policy. Sources: `clca7d.h:80–92,153`, `clca7e.h:53–56,344–346`, `nvkms-evo4.c:2995–3008`. See the [channel allocation audit](EVO_CHANNEL_ALLOC_REA.md). |

## EVO push ring

**[A]** [PushRing](../src/nvidia/src/gpu/display/evo_ring.rs) starts with PUT and GET at zero. The default 4 KiB buffer has a 48-byte tail pad and an offset limit of 4048 bytes. Reservations use NVKMS's strict free-count comparison, with the five-dword chase check and one-dword free-count deduction when PUT trails GET. An exact tail fit triggers a wrap when GET is nonzero. Recalculate from the observed offsets each time. Sources: `nvkms-types.h:78–79`, `nvkms-rm.c:3027–3045`, `nvkms-dma.c:94–145`.

**[A]** A `RingWrite::Packet` reservation gives one contiguous span. Write it, call `publish`, then order the DMA writes before updating MMIO PUT with the returned byte offset. A `RingWrite::Jump` gives one word (`0x20000000`) at the old PUT. Write it and publish PUT zero before retrying the original reservation. After `Full`, sample GET again under the caller's timeout. Use one serialized writer and pass reservations back to their originating ring. Register access, barriers, backing memory, timeouts and channel bring-up belong to the caller. Hardware support for alternate sizes and GET values outside the submitted spans is **UNVERIFIED**. Sources: `nvkms-dma.c:37–92,103–145`.

## EVO completion notifier

**[A]** [The notifier helper](../src/nvidia/src/gpu/display/evo_notifier.rs) handles the four-dword C67D and CA7D record and the same Window completion format selected by NVKMS for C67E and CA7E. Dword 0 carries status in bits 31:30, present count in bits 7:0, field in bit 8 and flip type in bit 9. Dword 1 is reserved. Dwords 2 and 3 carry the low and high timestamp. Status 0/1/2 means NOT_BEGUN/BEGUN/FINISHED. The helper rejects status 3 and follows NVKMS's snapshot rule for timestamp sentinels, including suppressing a timestamp whose high half is zero. The present counter has no verified mapping to a WDDM PresentId. Sources: `clc67d.h:34–54`, `clca7d.h:34–54`, `clc67e.h:117–125`, `clca7e.h:119–122,851–861`, `nvkms-evo3.c:3766–3792,8028`, `nvkms-evo4.c:3008`, `nvkms-sync.c:29–89,111–139`.

**[A]** Arm a quiesced slot before submission. The helper resets the status and timestamps and preserves the reserved dword. The caller programs the notifier methods, orders writes, and supplies a coherent snapshot. GET reaching PUT measures command consumption. FINISHED identifies notifier completion. Scanout latch and VBlank still require separate evidence.

**[V]** Offline vectors exercise byte-offset publication, exact-fit wrap and chase boundaries, the jump word, invalid requests and GET samples, and notifier status, timestamp and reset fields across the supported classes.
