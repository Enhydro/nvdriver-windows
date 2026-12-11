# Color pipeline + hardware cursor model (pure logic, no MMIO)

**[A]** Static analysis only. No VM execution, no hardware execution. This doc describes `src/nvidia/src/gpu/display/color_cursor_model.rs` (plus `color_cursor_model/tests.rs`): the 1D LUT descriptor/validator/builders, the fixed-point 3x4 CSC planner, and the hardware cursor validator/step planner. The KMD owns every LUT upload, CSC register write, and cursor surface bind.

## 1D LUT pipeline

**[A]** Descriptors are interleaved 16-bit samples (`RGBRGB...`), validated for channel count (1..=4), entry bounds (2..=1024), exact buffer fit, and a non-decreasing ramp per channel; any violation returns a `LutError` class instead of touching hardware. **[A]**

**[A]** The identity builder emits the exact linear ramp `0..0xFFFF` with exact endpoints. The sRGB builder evaluates the ITU-R BT.709 transfer (`12.92 * L` below `0.0031308`, else `1.055 * L^(1/2.4) - 0.055`) with a deterministic f32 binary search for the fractional power — `core`-only arithmetic, no heap, no panics — quantized to 16 bits with exact 0/`0xFFFF` endpoints and a monotone ramp. **[A]**

**[A]** KMD integration note: the builder uses SSE2 f32 arithmetic, so LUT builds belong at `PASSIVE_LEVEL` with extended processor state saved per `docs/KERNEL_COMPAT.md`, or precomputed offline; this constraint is UNVERIFIED on hardware and must be confirmed before any kernel call. **[A]**

## CSC matrix planner

**[A]** Matrices are S3.16 row-major `C' = M x [R, G, B, 1]` exactly as documented in the open header (`nvkms-api-types.h:325-335`), with values taken from the open FMT coefficient tables for Rec.601/709/2020, limited/full range, and 8/10/12bpc (`nvkms-evo3.c:82-101` selector enum, `:111-237` values). RGB input is always identity, matching the open table's own comment. Application is saturating fixed-point with round-half-up, panic-free. **[A]**

**[A]** Planner rule: YUV input selects by (standard, range, bit depth) with limited-range rows shared across depths; any RGB input returns identity regardless of range or depth. All 18 selector combinations resolve to a valid table. **[A]**

**[A]** Coefficient validation (T-e): `validate_csc` rejects any of the 12 entries outside `[-0x20_0000, 0x1F_FFFF]` (`CSC_COEF_MIN/MAX`). All 13 preset matrices (identity + 12 YUV tables) pass; boundary values pass and one step outside rejects, in coefficients and offsets alike. **[A]/[V]**

**[A]** Scaling finding (T-e, UNVERIFIED): the preset table as stored does **not** behave as uniform S3.16 under `apply_csc` — several coefficients/offsets exceed the S3.16 range, and full-range white maps to `~0x21xxxx/0x40xxxx` (dominated by the offset column), not to `0x10000`. The exact hardware coefficient/offset scaling therefore remains UNVERIFIED; current deterministic outputs are pinned as characterization vectors (Rec.601/709 full-8 white/black) so any future scaling correction is a deliberate test change. Do not "fix" the tables from this evidence alone. UNVERIFIED.

## Hardware cursor plane

**[A]** Sizes are exactly 64, 128, and 256 pixels per the open modeset (`nvkms-evo3.c:6077-6087`); hotspot `(x, y)` must be strictly inside the size (`< size`); the surface is an opaque KMD id that must be nonzero. Formats are `Argb8888`, premultiplied `Argb8888`, and a legacy XOR mask path. **[A]**

**[A]** Visibility is classified against the active `DisplayTiming` (fully visible, partially visible, off-screen) with the visible rectangle clamped to the mode; any i32 position is safe via saturating arithmetic, including `i32::MIN`/`i32::MAX`. Show requires a programmed pointer and surface — never visible without one — while hide and move are always legal and idempotent, with clipping evaluated at latch time. **[A]**

**[A]** Step plans (`SetPointer`, `Show`, `Hide`, `Move`) are deterministic fixed arrays with stable byte encoding (`encode_plan`); identical inputs yield byte-identical plans. **[A]**

**[A]** Pitch planning (T-e): `cursor_min_pitch_bytes` gives the minimum row pitch per size/format (ARGB/premul `width*4`; XorMask `ceil(width/8)`); `validate_cursor_pitch` accepts the minimum and any padded stride above it and rejects below-minimum pitches (`CursorError::BadPitch`). The hardware maximum pitch is UNVERIFIED and deliberately not invented. **[A]/[V]**

**[A]** Hotspot positioning (T-e): `plan_cursor_position` applies the programmed pointer's hotspot offset (`top_left = pos - hotspot`, saturating via `cursor_top_left`) and classifies visibility/clip against the mode in one immutable plan; it rejects when no pointer is programmed. This semantic plan is the single cursor-plan source for the KMD: the EVO word encoding stays solely in `evo_method_stream::build_cursor_hotspot_stream` (G5-2 lane, coordinated T-e↔G5-2 — this module contains no second word encoder). **[A]/[V]**

**Fail-closed rule (T-e follow-up, orchestrator ruling):** `CursorPositionPlan` may carry the raw point plus the hotspot-derived top-left, but the KMD must **not** encode, show, or move the cursor through `SET_CURSOR_HOT_SPOT_POINT_OUT` until the point semantics (top-left vs hotspot anchor) are established by permitted open evidence. Do not guess either interpretation; the plan shape stays as-is and the ambiguity remains an explicit open question (matching contract/OQ on the G5-2 side in `docs/EVO_METHOD_STREAM.md`).

## Tests

**[A]** Hand-built `[A]` vectors: exact identity ramp, LUT shape rejections (empty, zero/oversize channels, overlong, short buffer, non-monotonic channel), sRGB endpoints/monotonicity/midpoint/quarter-point within ±4 LSB of the public transfer values, identity CSC exactness, all 18 selector combinations, the Rec.709 limited first row against the open table, saturating extremes, cursor sizes/hotspots/surfaces, clipping in all four directions plus extremes, show-without-surface rejection, and plan determinism. T-e adds: CSC envelope validation (all presets + boundaries), identity round-trip exactness, pinned preset white/black characterization vectors, max-size (1024-entry) identity/sRGB LUT properties, the degenerate 2-entry ramp, cursor pitch planner bounds, and hotspot-position plan edges (corner clipping, saturating extremes, no-pointer rejection). **[A]/[V]**

## UNVERIFIED Items

- Exact Evo Core/Cursor channel pushbuffer method offsets for LUT upload, CSC programming, and cursor programming (e.g. `clc57d.h`): not traced in the open tree for this ticket, so the step plans carry semantic ops only and the KMD must derive the methods separately. UNVERIFIED.
- The f32 kernel-use constraint above (extended-state save vs precompute): not exercised on hardware. UNVERIFIED.
- The XOR-mask cursor path and pre-multiplication blending semantics on current silicon: kept as typed variants for the KMD to reject or handle. UNVERIFIED.
- CSC coefficient/offset scaling: preset table data exceeds the documented S3.16 range and full-range white does not map to white under `apply_csc` (see CSC section). Exact field widths/scalings UNVERIFIED; characterization vectors pin current behavior only. UNVERIFIED.
- Maximum hardware cursor pitch (`nvkms-evo3.c:3198` cited in the module header): value not reproduced here; only the per-format minimum pitch is validated. UNVERIFIED.
- EVO hotspot point semantics: G5-2 confirmed (T-e↔G5-2 coordination) that the sole encoder `build_cursor_hotspot_stream(x, y)` (`CURSOR_CHANNEL_DWORDS` stays 4) packs the raw output point with no hotspot adjustment (Nouveau `dispnv50/wndw.c:365-368`, `cursc37a.c:41-45`); whether that point is semantically cursor top-left or hotspot anchor is UNVERIFIED in the open sources. `CursorPositionPlan` therefore carries both the raw point and the hotspot-derived top-left explicitly. **Fail-closed: do not encode/show/move via this method until semantics are established by permitted open evidence — do not guess.** UNVERIFIED.
- Live `[VM]`/`[H]` confirmation of LUT ramps, CSC output colors, and on-screen cursor behavior: none performed; offline `[A]`/`[V]` only. UNVERIFIED.
