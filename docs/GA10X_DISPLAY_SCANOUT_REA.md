# GA10x and GB202 display scanout REA

This note records a source-based path from a WDDM primary allocation to pixels on one physical display head. It is an offline analysis of the checked-out reference trees and this repository. It is not a WDK contract document and does not report VM or hardware execution.

Evidence labels in this document: **[A]** means source reading or static repository inspection; **[unverified]** means the inspected sources do not establish the claim strongly enough to implement it without further REA. Reference trees are read-only. No reference code or header text is reproduced here.

## Scope and evidence base

**[A]** The reference checkout includes the NVIDIA open GPU kernel modules under `~/nvdriver-ref/open-gpu-kernel-modules`, the separate `~/nvdriver-ref/nvdriver` Rust project, and `~/nvdriver-ref/linux-nouveau`. The open-kernel-modeset files inspected include `src/nvidia-modeset/src/nvkms-rm.c`, `nvkms-evo3.c`, `nvkms-evo4.c`, `nvkms-evo.c`, and the display RM implementation under `src/nvidia/src/kernel/gpu/disp/`. The independent Rust channel/method analysis inspected includes `nvdriver/src/nvidia/src/gpu/display_channels.rs`, `nvdisp_pushbuf.rs`, and `display_kms.rs`.

**[A]** The NVDisplay channel and method names below are corroborated by both the independent Rust analysis and the open NVIDIA modeset implementation. The former describes its constants as REA from a 580.178.04 binary; this note does not assert that the checked-out open-module tree is precisely release 620.85. Generation-specific details must be checked against the target GPU's RM class list and the selected modeset HAL before use.

**[unverified]** The source review does not establish every allocation constraint, required WDDM DDI ordering rule, every class method payload bit, or the exact GA104 and GB202 class set at runtime. Method names and the broad sequence are useful implementation inputs, not permission to copy guessed field encodings into the KMD.

## Minimum one-head path

### 1. Establish a real scanout allocation

**[A]** WDDM must provide a live primary allocation whose backing storage remains resident and pinned for the scanout interval. The KMD needs the allocation's segment and GPU-visible address, byte pitch, dimensions, format, and layout, plus a lifetime rule that prevents paging or destruction while the display engine can fetch it. A linear XRGB8888 surface has four bytes per pixel, but pitch need not equal `width * 4`.

**[unverified]** This source review did not establish the exact WDDM allocation callback / segment fields to translate into the NVDisplay address representation for this driver, or the exact pitch alignment and scanout constraints for GA104/GB202. Do not treat a CPU virtual address, a PFN, or the WDDM segment offset as automatically equal to the GPU address expected by a window channel. The translation must follow the memory manager and RM mapping contract.

### 2. Allocate channel resources through RM

**[A]** The NVIDIA modeset implementation's `RmAllocEvoChannel` allocates a notifier surface and pushbuffer DMA object, allocates an RM channel object with the selected class and instance, then maps the channel control page so software can publish PUT/observe GET. The method also initializes channel state through the selected HAL. `nvRMSetupEvoCoreChannel` allocates the Core channel and binds its notifier surface descriptor. `nvRMAllocateWindowChannels` chooses a supported Window DMA class from the advertised class list, allocates one channel per window instance, and allocates an immediate channel and post-syncpoint for each window.

**[A]** For NvDisplay v03.00+, the independent `display_channels.rs` analysis maps Core to channel 0; Window instance *n* to channel *n + 1* if the capability mask permits it; WindowImm to *n + 0x21*; CursorImm to *n + 0x49*; and Any to `0x7f`. The same analysis identifies Core, Window, and WindowImm as DMA pushbuffer channels. These are reference-analysis results, not values inferred from WDDM.

**[A]** The public class families in that analysis include Core `0xc37d`, `0xc57d`, `0xc67d`, `0xc77d`, `0xc97d`, `0xca7d`, `0xcb7d`, and `0xcc7d`, with corresponding Window families ending in `...7e`; the RM class list determines which are actually supported. The open modeset's `nvRMAllocateWindowChannels` performs a class-list selection rather than assuming one fixed class.

**[unverified]** Do not assume a specific class ID for RTX 3070 GA104 or GB202 solely from this family list. Query/derive the device's supported display class list and head/window masks through the exact RM path first. A requested class can be valid on a family and unavailable on a particular SKU or fused configuration.

### 3. Program output routing and raster on the Core channel

**[A]** The independent `encode_core_modeset` reference sequence programs the Core channel in this order: SOR control/ownership and protocol; optional Window ownership plus Window usage bounds; head display ID; head output/color control and head control; raster size, sync end, blank end/start, and vertical blank extension; pixel clock; output scaler and input/output viewports; requested interlock state; then `CORE_UPDATE`. The reference encoder identifies these methods as `SOR_SET_CONTROL`, `WINDOW_SET_CONTROL`, `WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS`, `WINDOW_SET_WINDOW_USAGE_BOUNDS`, `HEAD_SET_DISPLAY_ID_0`, `HEAD_SET_CONTROL_OR`, `HEAD_SET_CONTROL`, the `HEAD_SET_RASTER_*` methods, `HEAD_SET_PIXEL_CLOCK_*`, `HEAD_SET_OUTPUT_SCALER`, `HEAD_SET_VIEWPORT_*`, and `UPDATE`.

**[A]** Open NVIDIA modeset has corresponding HAL functions such as `EvoSetRasterParamsC6`, `EvoSetHeadControlC3`, `EvoHeadSetControlORC5`, `EvoORSetControlC6`, `EvoHeadSetDisplayIdC3`, and `nvEvoUpdateC3` in `nvkms-evo3.c`. `nvEvoUpdateC3` commits the Core update and then processes Window channel updates selected by the update mask. `nvkms-evo4.c` supplies generation-specific window behavior as well. Thus a mode transaction is more than writing a timing record into KMD software state.

**[A]** For a DisplayPort output, the physical path also requires a valid head-to-output route and a trained DP link. The open modeset RM layer uses `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED`, `NV0073_CTRL_CMD_SYSTEM_GET_HEAD_ROUTING_MAP`, `NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO`, connector/DFP queries, and DP AUX control operations. The display RM implementation contains DP link/topology and display-bandwidth controls. These controls are used to discover and prepare the output path; they are not substitutes for programming the head and scanout window.

**[unverified]** The exact minimally sufficient DP link-training control sequence, pixel-clock programming semantics for GA104 and GB202, and whether a particular board requires additional mux/retimer actions were not fully traced here. Use the RM controls and HAL selected for the connected output; do not hard-code a generic SOR configuration from a single example.

### 4. Program the primary Window surface and latch it

**[A]** The independent `encode_window_flip` reference sequence writes Window control, full size, cropped input size, output size, storage/layout, pixel format parameters, plane storage/pitch, plane address, and finally `WIN_UPDATE`. It names the associated methods `SET_CONTROL`, `SET_SIZE`, `SET_CROPPED_SIZE_IN`, `SET_SIZE_OUT`, `SET_STORAGE`, `SET_PARAMS`, `SET_PLANAR_STORAGE(0)`, and `UPDATE`. For XRGB8888 the independent analysis maps DRM fourcc XRGB8888 to the NvDisplay Window format encoding `0xe6`. Treat this numeric encoding as REA evidence from that analysis and confirm it against the target class/HAL before implementation.

**[A]** In the reference channel analysis, pre-Blackwell NvDisplay uses a context-DMA handle and an offset shifted by eight bits for ISO plane 0 address methods. Blackwell C9+ uses 64-bit surface-address high/low methods with address/aperture flags. The reference `nvdisp_pushbuf.rs` deliberately has separate paths for these generations. **GB202 must use the Blackwell-specific address method path; it must not be sent the pre-Blackwell context-DMA encoding by assumption.**

**[A]** Linear pitch is represented through Window storage mode plus `SET_PLANAR_STORAGE(0)` pitch in 64-byte units in the reference analysis. Block-linear storage has a different encoding and block geometry. This request's linear XRGB8888 path should therefore use the verified pitch mode and must not label a block-linear surface as pitch-linear (or vice versa).

**[A]** The open modeset's `EvoFlipC6` calls common Window flip programming and then programs a semaphore; `nvEvoUpdateC3` later submits the corresponding channel update. The reference code also handles Window/Core interlocks and a transition workaround when the surface context-DMA changes between null and non-null. These synchronization details show why a successful DDI return or changed software address alone does not prove a completed or visible flip.

**[unverified]** The precise notifier/semaphore payload, completion ownership, page-flip completion criteria, and the safe WDDM IRQL at which this KMD may submit or wait were not established from these sources. A KMD implementation must not wait for an interrupt while holding a spin lock or at an IRQL where the wait is illegal. Use the WDK DDI contract and the driver's actual submission/interrupt design for that rule.

### 5. Submit, observe completion, and keep the allocation alive

**[A]** A DMA display channel requires a valid pushbuffer, a valid channel object and control mapping, ordered method packets, and a PUT update after packet contents are visible to the device. The reference Rust `display_kms.rs` names the NvDisplay Core PUT/GET registers and submits the new PUT only after encoding a complete packet. The open modeset channel allocator establishes the pushbuffer/control/notifier resources and uses the HAL's update path. The display engine then latches the Core/Window updates according to their update methods and interlock state.

**[unverified]** Cache-coherency barriers, BAR mapping attributes, exact PUT/GET register use for the selected class, and all required notifier status checks must be derived for the actual WDDM memory type and chipset. The source snippets inspected here do not prove a safe direct mapping from every VidMm allocation to an EVO context-DMA object.

## RM and GSP-RM ownership boundary

**[A]** NVIDIA modeset delegates object lifecycle and mapping to RM APIs: `nvRmApiAlloc`, `nvRmApiMapMemory`, `nvRmApiUnmapMemory`, channel class selection, notifier and pushbuffer DMA allocation, and controls on display object `NV0073`. RM owns validation and creation of display objects, supported-class checks, memory-context binding, and hardware-specific mode/output controls. Modeset software constructs EVO method packets and advances the channel submission state through its HAL.

**[A]** This repository's `gsp_rpc.rs` defines a `GSP_RM_CONTROL` RPC and `rmapi/mod.rs` has live GSP-RM forwarding for supported RM control operations. `dxgk.rs` also calls into the GSP session for live hardware execution paths. That establishes a general RM control forwarding mechanism, not an implemented display channel or modeset transaction.

**[unverified]** The current source review did not find a complete, working WDDM-to-RM path for allocating NV0073/EVO display channels, binding scanout memory, training an output, and submitting/latching the corresponding Core and Window methods. Nor does the existence of GSP-RM forwarding establish that all display allocation/map/control RPC variants are supported by the current Rust codecs and dispatcher. Verify every specific `NV0073` control and RM allocation against the selected open-module source and the runtime GSP-RM protocol before relying on it.

## Existing repo state and ordered work to pixels

### Current implementation snapshot

**[A]** `src/nvidia/src/gpu/display/mod.rs` currently has a stateful `DisplayEngine::commit_mode`, `flip_primary`, and `set_visibility`; `flip_primary` records the segment/address/plane count and increments a counter. It does not encode or submit Core/Window EVO methods. `get_scanline` advances a synthetic software scanline.

**[A]** `kernel-wddm/src/dxgk.rs` routes `DxgkDdiSetVidPnSourceAddress` and `SetVidPnSourceAddressMpo3` into `flip_primary`. The MPO3 path supplies `segment = 2` and `address = 0`, so it cannot describe an actual primary surface address. `SetVidPnSourceVisibility` only changes the software visibility flag. The current `DxgkDdiPresent` path emits a small NOP into the WDDM DMA buffer and returns success; it does not perform the NVDisplay Window flip.

**[A]** `src/nvidia/src/gpu/display/` has DCB parsing, DP AUX, HDCP, and VRR-related modules, but those pieces do not themselves allocate EVO channels or program a primary Window surface. `src/nvidia/src/gpu/gsp_rpc.rs`, `gsp_transport.rs`, and `rmapi/mod.rs` provide general GSP-RM RPC and RM control infrastructure, but the inspected display path does not connect it to an end-to-end scanout operation.

### Work items, in order

1. **[A] Derive the exact WDDM allocation-to-scanout address contract.** Trace primary allocation creation, residency/paging, segment mapping, aperture, byte pitch, and lifetime through the WDDM callbacks in `kernel-wddm/src/dxgk.rs`. Add no address conversion until the VidMm and RM mapping ownership are proven. Confirm GA104's and GB202's address/aperture paths independently.
2. **[A] Implement display RM object/channel lifecycle in the Rust core.** Port the behavior represented by `RmAllocEvoChannel`, `nvRMSetupEvoCoreChannel`, and `nvRMAllocateWindowChannels` into safe core codecs/state plus thin KMD FFI. Obtain supported classes and head/window masks at runtime. Preserve cleanup for every partially allocated DMA, notifier, mapping, and RM object.
3. **[A] Implement a generation-selected Core modeset packet.** Add pure encoders corresponding to the reference `encode_core_modeset` and HAL functions (`EvoSetRasterParamsC6`, `EvoSetHeadControlC3`, `EvoHeadSetControlORC5`, `EvoORSetControlC6`, `EvoHeadSetDisplayIdC3`, `nvEvoUpdateC3`). Select class, method family, head stride, output routing, and link protocol from verified GPU/output capabilities, not from one fixed class table.
4. **[A] Implement the Window primary-surface flip.** Add GA104's verified C5/C6-family path and GB202's C9+ physical-address path, including XRGB8888 format, linear pitch storage, dimensions, ownership, address and aperture. Model Core/Window interlocks, update ordering, and the reference transition workaround. Reject unsupported pitch, format, address alignment, or surface geometry rather than emitting a guessed packet.
5. **[A] Connect WDDM callbacks to real scanout work.** Replace metadata-only effects in `flip_primary`, `set_visibility`, and Present with the appropriate validated modeset/flip/submission paths. Treat `SetVidPnSourceAddressMpo3` plane descriptors as input to parse and validate; do not use a placeholder zero address. Ensure repeated visibility notifications are idempotent and do not retrigger a full modeset unless state actually changes.
6. **[A] Add completion and interrupt handling before advertising flip capabilities.** Wire channel notifier/semaphore completion and the correct display VBlank interrupt delivery, then prove allocation lifetime through completion. Keep DWM/flip-related caps conservative until the hardware path has correct completion semantics. A synthetic scanline is not a VSync implementation.
7. **[A] Validate offline before VM use, then verify on the disposable VM.** Add packet golden tests for method order and payloads, bounds/layout tests, lifecycle/error cleanup tests, and generation-specific GA104/GB202 tests. Only after the repository's offline validation gate passes should a VM run verify that the physical monitor shows changing desktop pixels, with klog/KD evidence for Core/Window submission, hardware completion, and stable visibility.

## Explicit unknowns to resolve before implementation

- **[unverified]** Exact WDDM DDI/IRQL constraints for invoking the channel submit path from Present, source-address, and visibility callbacks; consult the WDK contract directly.
- **[unverified]** Which WDDM callback provides the authoritative primary allocation address/pitch and how it maps to RM's context-DMA or C9 physical address model.
- **[unverified]** Exact channel class list, head/window assignment masks, and relevant head stride for the target GA104 and GB202 devices.
- **[unverified]** RM control command payloads and RPC support required for display object creation, DP AUX/link training, display bandwidth allocation, channel mapping, and cleanup.
- **[unverified]** Exact legal XRGB8888 pitch alignments, surface address alignment, aperture values, notifier semantics, and update flags for each target generation.
- **[unverified]** Whether all reference methods and workarounds apply unchanged to the repo's target driver/WDDM versions and both GPUs.

The important source-derived constraint is straightforward: the display callback must eventually cause a correctly owned EVO Core/Window transaction and a real completion signal. Updating software metadata, returning success, or generating synthetic scanline state cannot make a VRAM surface appear on the monitor.
