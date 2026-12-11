# CPU surface ops (P1-26)

`[V]` `umd/nvdriver-umd/src/surface.rs` is host-testable `core` code. It borrows caller bytes and does not allocate. Nothing here was run on a GPU or in a VM.

`copy_rect` between two surfaces cannot alias in safe Rust. `copy_rect_same` is the one-buffer path: if any copied row's byte range overlaps, it returns `SurfaceError::Overlap` and writes nothing. It does not use memmove.

8-bit premultiplied over is `src + dst * (255 - src_a) / 255` with the bias `+ 127` before the division. `B8G8R8X8` forces the fourth byte to `0xFF` on write, and as a blend source it is treated as opaque. `R10G10B10A2` blends with a 2-bit alpha (`/ 3`). `R16G16B16A16F` blends in `f32`. `R8` has no alpha and `blend_over` returns `FormatMismatch`.

Clipping uses `i32` origins. A zero width or height is `ZeroSize`. A rect that misses the surface entirely is `FullyOutside`. A partial rect writes only the inside pixels. `blt_stretch_nearest` keeps the original destination rectangle as the sample domain and skips samples that land outside the source surface.

## DDI mapping

These are the calls a windowed compositor would be expected to turn into the ops. The mapping is **UNVERIFIED** against a `d3d11.dll` / DXGI trace. Layouts of the argument structs that were measured are in `docs/UMD_D3D11_CONTRACT.md` section 11.

| Op | DDI | Notes |
|---|---|---|
| `clear` | `ClearRenderTargetView` | The DDI color is four floats. This op writes raw pixel bytes. The conversion is **UNVERIFIED**. |
| `copy_rect` / `copy_rect_same`, same format | `ResourceCopy`, `ResourceCopyRegion` | Whole-subresource versus box is **UNVERIFIED**. Overlap rejection is this UMD's choice, not a quoted DDI rule. |
| `copy_rect` channel swap and X8 alpha force | no single DDI | A present color conversion, not `ResourceCopy`. **UNVERIFIED**. |
| `blt_stretch_nearest` | `DXGI_DDI_ARG_BLT` / `Blt1` | Nearest-neighbor is **UNVERIFIED**. The measured `DXGI_DDI_ARG_BLT` has a destination rectangle and no source rectangle; `Blt1` adds the source rectangle and was not in this probe. |
| `blend_over` | not Present | A windowed Present blt is a copy or stretch, not a premultiplied over. Over belongs to the compositor after the back buffer is available. **UNVERIFIED** as a DDI. |
