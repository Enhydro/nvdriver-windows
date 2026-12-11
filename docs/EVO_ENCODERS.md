# Offline NvDisplay EVO encoder notes

**[A]** This change adds two standalone `no_std` modules that are not wired into the crate yet. Their method values and packet order were derived from the sibling reference checkout's `nvdisp_pushbuf.rs` (`inc_method_hdr`, `CoreHeadModeset`, `encode_core_modeset`, `WindowFlip`, `encode_window_flip`, and helper packers), cross-checked with `display_channels.rs` and `display_kms.rs`, plus the previously inspected open-module functions `RmAllocEvoChannel`, `nvRMSetupEvoCoreChannel`, `nvRMAllocateWindowChannels`, `nvEvoUpdateC3`, and `EvoFlipC6`. No NVIDIA headers or source implementation were copied into the repository.

**[V]** The temporary crate tests compare emitted `u32` packet arrays to golden vectors derived from the sibling encoder's existing expected arrays and calculations. These are offline encoder tests only; they do not prove RM allocation, address mapping, submission, timing validity, link training, or scanout.

## New files and API

- `src/nvidia/src/gpu/display/evo_window.rs`: `encode_window_flip_pre_blackwell` for the Ampere/C6+ ISO context-DMA + offset form, and `encode_window_flip_blackwell` for the Blackwell C9+ 64-bit address form. Both encode XRGB8888 pitch-linear surfaces into caller-owned storage and return the number of `u32` words.
- `src/nvidia/src/gpu/display/evo_core.rs`: `encode_core_modeset` for one Core channel head and one SOR, with `Generation::Ampere` or `Generation::Blackwell`, typed `RasterTiming`, and explicit caller-supplied route/control/bounds values.
- Both files declare `#![no_std]` and `#![forbid(unsafe_code)]`. They do not allocate, panic, or partially write on validation/capacity errors.

The core encoder emits SOR control; Window ownership and usage bounds; display ID, output control, and head control; raster timing; pixel clock; output scaler and viewports; then Core UPDATE. Its zero input viewport origin, zero pixel-clock configuration, zero vertical-blank2 value, and caller-selected values are explicit packet inputs/defaults drawn from the oracle's encoder path. The encoder is a packet utility, not a complete validated modeset policy.

## Constant and field derivation table

Each constant in the Rust modules has an adjacent `// source:` comment naming the sibling source file and symbol. The table groups those constants by their reference symbols:

| Encoded values | Source symbols |
| --- | --- |
| Method header `(count << 18) | (offset & 0xfffc)` | `nvdisp_pushbuf.rs:inc_method_hdr` |
| Window offsets `0x0308`, `0x0224`, `0x0298`, `0x02a4`, `0x0228`, `0x022c`, `0x0230`, `0x0240`, `0x0260`, `0x0658`, `0x0670`, `0x0200` | `nvdisp_pushbuf.rs:WIN_SET_*`, `WIN_UPDATE` |
| XRGB8888 format `0xe6` | `nvdisp_pushbuf.rs:DRM_FORMAT_XRGB8888`, `drm_fourcc_to_nvdisp_format` |
| Ampere pitch storage `0`, pitch units `pitch_bytes >> 6`, maximum `0x1fff` | `nvdisp_pushbuf.rs:pack_win_storage`, `pack_win_planar_storage` |
| C9+ address high/low, valid bit `1`, aperture mask `0xc`, alignment mask `!0xf` | `nvdisp_pushbuf.rs:pack_c9_surface_addr`, `C9_ADDR_LO_VALID`, `C9_ADDR_LO_APERTURE_*` |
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
- **[unverified]** The C9 surface-address method encoding is source-derived; allocation address validity and aperture selection remain the caller's responsibility.

## Integration instructions

Once integration is assigned and `mod.rs` can be edited, add these declarations in `src/nvidia/src/gpu/display/mod.rs`:

```rust
pub mod evo_core;
pub mod evo_window;
```

No shared helper is needed. If the crate root later re-exports them, use the same module names. The temporary test crate used `#[path = "..."]` declarations and local imports; it did not require changes to the root workspace or crate dependencies.

## Scanout plan

**[A]** The encoders and the new `scanout_plan` module are now public submodules of `gpu::display`. The crate root supplies `no_std`, and each encoder and the planner forbid unsafe Rust. `plan_scanout` emits one Core modeset, then one Window update into separate caller buffers. It returns their populated dword counts. Fixed staging arrays keep both outputs intact on error and preserve their unused tails on success. The staging sizes come from the encoder packet lengths and are annotated in the source. [Planner](../src/nvidia/src/gpu/display/scanout_plan.rs).

- **[A]** `ModeTiming` includes the existing `CoreModeset` and explicit Window control and update payloads. The caller chooses the route and supplies those values. The architecture must match the Core generation. The planner accepts pitch-linear XRGB8888 only, with nonzero surface dimensions equal to the active timing and totals at least as large as the active area. The Window encoder checks 64-byte pitch alignment, minimum bytes per row, and the encoded pitch limit.
- **[A]** Ampere takes a nonzero ISO context DMA handle and its base. Checked subtraction of that base from the supplied display-accessible address produces the byte offset. The Window encoder requires a 256-byte-aligned offset that fits in the 32-bit shifted field. Offset zero is valid at a nonzero base. Blackwell passes the resolved 64-bit address to the C9+ encoder, which checks 16-byte alignment and the aperture bits. A zero surface address is rejected on either path. Binding or translating an arbitrary WDDM GPU VA into one of these forms remains the caller's responsibility.
- **[V]** The scratch crate includes the modules beneath a `#![no_std]` root. It checks both 1080p60 packet streams dword-for-dword against the existing golden method order and surface payloads, using the 1080p60 raster coordinates for Core. Negative cases cover planner errors, reachable encoder validation errors, short buffers and unchanged outputs on failure.
- **[A] NOT implemented:** channel allocation, method submission, or completion. Allocation range and residency, link setup, and hardware synchronization are outside this packet planner.
