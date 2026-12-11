# Color pipeline + hardware cursor model (pure logic, no MMIO)

**[A]** Static analysis only. No VM execution, no hardware execution. This doc describes `src/nvidia/src/gpu/display/color_cursor_model.rs` (plus `color_cursor_model/tests.rs`): the 1D LUT descriptor/validator/builders, the fixed-point 3x4 CSC planner, and the hardware cursor validator/step planner. The KMD owns every LUT upload, CSC register write, and cursor surface bind.

## 1D LUT pipeline

**[A]** Descriptors are interleaved 16-bit samples (`RGBRGB...`), validated for channel count (1..=4), entry bounds (2..=1024), exact buffer fit, and a non-decreasing ramp per channel; any violation returns a `LutError` class instead of touching hardware. **[A]**

**[A]** The identity builder emits the exact linear ramp `0..0xFFFF` with exact endpoints. The sRGB builder evaluates the ITU-R BT.709 transfer (`12.92 * L` below `0.0031308`, else `1.055 * L^(1/2.4) - 0.055`) with a deterministic f32 binary search for the fractional power — `core`-only arithmetic, no heap, no panics — quantized to 16 bits with exact 0/`0xFFFF` endpoints and a monotone ramp. **[A]**

**[A]** KMD integration note: the builder uses SSE2 f32 arithmetic, so LUT builds belong at `PASSIVE_LEVEL` with extended processor state saved per `docs/KERNEL_COMPAT.md`, or precomputed offline; this constraint is UNVERIFIED on hardware and must be confirmed before any kernel call. **[A]**

## CSC matrix planner

**[A]** Matrices are S3.16 row-major `C' = M x [R, G, B, 1]` exactly as documented in the open header (`nvkms-api-types.h:325-335`), with values taken from the open FMT coefficient tables for Rec.601/709/2020, limited/full range, and 8/10/12bpc (`nvkms-evo3.c:82-101` selector enum, `:111-237` values). RGB input is always identity, matching the open table's own comment. Application is saturating fixed-point with round-half-up, panic-free. **[A]**

**[A]** Planner rule: YUV input selects by (standard, range, bit depth) with limited-range rows shared across depths; any RGB input returns identity regardless of range or depth. All 18 selector combinations resolve to a valid table. **[A]**

## Hardware cursor plane

**[A]** Sizes are exactly 64, 128, and 256 pixels per the open modeset (`nvkms-evo3.c:6077-6087`); hotspot `(x, y)` must be strictly inside the size (`< size`); the surface is an opaque KMD id that must be nonzero. Formats are `Argb8888`, premultiplied `Argb8888`, and a legacy XOR mask path. **[A]**

**[A]** Visibility is classified against the active `DisplayTiming` (fully visible, partially visible, off-screen) with the visible rectangle clamped to the mode; any i32 position is safe via saturating arithmetic, including `i32::MIN`/`i32::MAX`. Show requires a programmed pointer and surface — never visible without one — while hide and move are always legal and idempotent, with clipping evaluated at latch time. **[A]**

**[A]** Step plans (`SetPointer`, `Show`, `Hide`, `Move`) are deterministic fixed arrays with stable byte encoding (`encode_plan`); identical inputs yield byte-identical plans. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: exact identity ramp, LUT shape rejections (empty, zero/oversize channels, overlong, short buffer, non-monotonic channel), sRGB endpoints/monotonicity/midpoint/quarter-point within ±4 LSB of the public transfer values, identity CSC exactness, all 18 selector combinations, the Rec.709 limited first row against the open table, saturating extremes, cursor sizes/hotspots/surfaces, clipping in all four directions plus extremes, show-without-surface rejection, and plan determinism. **[A]**

## UNVERIFIED Items

- Exact Evo Core/Cursor channel pushbuffer method offsets for LUT upload, CSC programming, and cursor programming (e.g. `clc57d.h`): not traced in the open tree for this ticket, so the step plans carry semantic ops only and the KMD must derive the methods separately. UNVERIFIED.
- The f32 kernel-use constraint above (extended-state save vs precompute): not exercised on hardware. UNVERIFIED.
- The XOR-mask cursor path and pre-multiplication blending semantics on current silicon: kept as typed variants for the KMD to reject or handle. UNVERIFIED.
- Live `[VM]`/`[H]` confirmation of LUT ramps, CSC output colors, and on-screen cursor behavior: none performed; offline `[A]`/`[V]` only. UNVERIFIED.
