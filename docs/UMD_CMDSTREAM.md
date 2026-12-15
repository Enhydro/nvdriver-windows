# UMD command stream

Hand-written. Not generated. Host tests `[V]` in `umd/nvdriver-umd/src/cmdstream.rs` encode and decode this format. Nothing here was submitted to a GPU. Draw and Present records are **NOT-GPU-VERIFIED**.

The buffer is fixed-capacity and does not allocate. The bytes are little-endian.

## Versions

Version 1 is types 1 through 12. Version 2 adds types 13 through 46. A stream stays version 1 until it contains one of those records; the encoder then stores version 2 in the header.

A decoder limited to version 1 rejects a version-2 header with `BadVersion`. If a version-1 header illegally contains a version-2 type, the decoder returns `Unsupported` and does not panic. A version-2 decoder accepts version-1 streams and version-2 streams. A header version above 2 is `BadVersion`.

| Offset | Field |
|---|---|
| 0 | magic `NVCS` |
| 4 | `u16` version = 1 |
| 6 | `u16` header size = 12 |
| 8 | `u32` total length, including this header |

Each record is a `u16` type, a `u16` payload length, then the payload. A truncated length, a bad magic, a bad version, or an unknown type is an error. A record that does not fit returns a full-buffer error, which the DDI maps to `E_OUTOFMEMORY`.

| Type | Name | Payload |
|---|---|---|
| 1 | topology | `u32` |
| 2 | viewports | `u16` count, then count times 6 `f32` |
| 3 | scissors | `u16` count, then count times 4 `i32` |
| 4 | render targets | `u8` count, `u8` unused |
| 5 | constant buffers | `u8` stage, `u8` start, `u16` count |
| 6 | shader resources | `u8` stage, `u8` start, `u16` count |
| 7 | samplers | `u8` stage, `u8` start, `u16` count |
| 8 | vertex buffers | `u16` start, `u16` count, then count `u32` strides |
| 9 | index buffer | `u32` format, `u32` offset |
| 10 | draw | `u32` vertex count, `u32` start vertex |
| 11 | draw indexed | `u32` index count, `u32` start index, `i32` base vertex |
| 12 | present | `u32` source subresource, `u32` destination subresource, `u32` flip interval |
| 13 | clear RTV (v2) | `u32` format (0 = B8G8R8A8, 1 = R8G8B8A8), `i32` x, `i32` y, `u32` width, `u32` height, 4-byte RGBA |
| 14 | clear DSV (v2) | `i32` x, `i32` y, `u32` width, `u32` height, `u8` depth byte, 3 bytes unused. With a depth-state format, the byte is `byte/255` stored as D16, D24, or D32 float. Without one, it is still one byte per pixel. |
| 15 | copy subresource (v2) | `i32` src x, `i32` src y, `u32` width, `u32` height, `i32` dst x, `i32` dst y. Skeleton: same-surface copy only. Full typed-subresource copy is **UNVERIFIED**. |
| 16 | update subresource (v2) | Same header as clear RTV. Skeleton: solid fill, not a sysmem upload. **UNVERIFIED** against the DDI. |
| 17 | fixed-function vertices (v2) | 4-byte RGBA, `u16` count (0 through 6), then count XY pairs in NDC. `Draw` rasterizes them. |
| 18 | depth state (v2) | `u8` enable, `u8` write mask (0 or 1), `u8` compare (1 never, 2 less, 3 equal, 4 less-equal, 5 greater, 6 not-equal, 7 greater-equal, 8 always), `u8` format (1 D16, 2 D24S8, 3 D32 float). Compare numbers follow the published `D3D10_DDI_COMPARISON_FUNC` order and are **UNVERIFIED** against the WDK header. Stencil is not evaluated. |
| 19 | blend state (v2) | `u8` enable, `u8` src factor, `u8` dest factor, `u8` op, `u8` write mask, 3 bytes unused. Factors 1 through 10 are zero, one, src color, inv src color, src alpha, inv src alpha, dest alpha, inv dest alpha, dest color, inv dest color. Ops 1 through 5 are add, subtract, reverse subtract, min, max. Min and max use the source and dest colors and ignore the factors. The write mask is R=1, G=2, B=4, A=8. Alpha-to-coverage is off. These numbers follow the published `D3D10_DDI_BLEND` / `D3D10_DDI_BLEND_OP` order and are **UNVERIFIED**. |
| 20 | bind SRV/sampler (v2) | `u8` filter (0 point, 1 bilinear), `u8` address (0 wrap, 1 clamp, 2 mirror), 6 bytes unused. Mip level 0 only. The texel bytes are a caller-owned texture, not this record. |
| 21 | UV vertices (v2) | 4-byte RGBA, `u16` count (0 through 6), then count XYUV tuples (4 `f32` each, XY in NDC). |
| 22 | index data (v2) | `u16` format (57 = R16_UINT, 42 = R32_UINT), `u16` count (0 through 12), then the indices. `DrawIndexed` reads one instance. |
| 23 | cull state (v2) | `u8` cull (0 none, 1 back, 2 front), `u8` front-is-positive (1 = a positive edge-function area is front), 2 bytes unused. |
| 24 | primitive depth (v2) | `f32` depth used by later draws, 4 bytes unused. |
| 25 | bind shader (v2) | `u8` stage (0 vertex, 1 pixel), `u8` unused, `u16` instruction budget (0 means 256), `u32` byte offset, `u32` byte length, 4 bytes unused. The bytes are a DXBC container in a caller-owned blob. See [UMD_DXBC.md](UMD_DXBC.md). |
| 26 | bind constant buffer (v2) | `u8` slot 0..3, 3 bytes unused, `u32` byte offset, `u32` byte length (multiple of 16), 4 bytes unused. Each 16 bytes is one little-endian vec4 in the same caller blob. |
| 27 | stencil state (v2) | `u8` enable, `u8` read mask, `u8` write mask, `u8` compare 1..8, `u8` fail op, `u8` depth-fail op, `u8` pass op, `u8` reference. Ops are keep, zero, replace, incr-sat, decr-sat, invert, incr, decr. Used on D24S8. Compare and op numbers follow the published D3D10 order and are **UNVERIFIED** against the WDK header. |
| 28 | clear stencil (v2) | `i32` x, `i32` y, `u32` width, `u32` height, `u8` stencil, 3 bytes unused. Writes only the D24S8 stencil byte. |
| 29 | shader resource slot (v2) | `u8` slot 0..3, 3 bytes unused. Marks `tN` bound to caller texture `N`. Slot 0 still falls back to the single texture argument when this record is absent. |
| 30 | sampler slot (v2) | `u8` slot 0..3, `u8` filter (0 point, 1 bilinear), `u8` address (0 wrap, 1 clamp, 2 mirror), 1 byte unused. Slot 0 falls back to the existing sampler record when this record is absent. |
| 31 | bind index buffer (v2) | `u16` format (57 = R16_UINT, 42 = R32_UINT), `u16` unused, `u32` byte offset, `u32` byte length. Offset and length must be multiples of 2 or 4. The bytes live in the caller blob. |
| 32 | draw indexed topology (v2) | `u32` index count, `u32` start index, `i32` base vertex, `u32` topology (4 triangle list, 5 triangle strip). Record 11 remains the earlier indexed draw. Odd strip triangles swap the first two vertices. A negative or out-of-range `index + base` fails the draw. |
| 33 | scissor rect (v2) | `u8` enable, 3 bytes unused, then `i32` left, top, right, bottom. Fragments are kept in `[max(0, left), min(width, right))` by `[max(0, top), min(height, bottom))`. An empty or inverted rect writes no pixels. |
| 34 | blend constant (v2) | 4 `f32` RGBA. Blend factors 11 and 12 are this constant and one minus this constant. A non-finite component is treated as 0. |
| 35 | draw instanced (v2) | `u32` vertices per instance, `u32` instance count, `u32` start vertex, `u32` start instance. Instance count must be 1 through 64. The vertex shader sees `start instance + i` as a finite float in `v2.x`. |
| 36 | draw indexed instanced (v2) | `u32` indices per instance, `u32` instance count, `u32` start index, `i32` base vertex, `u32` start instance, `u8` topology (4 triangle list, 5 triangle strip), 3 bytes unused. Instance count must be 1 through 64. `index + base` that is negative or past the vertex buffer fails the draw. Odd strip triangles swap the first two vertices, same as record 32. |
| 37 | depth bias (v2) | `i32` unit bias, `f32` slope, `f32` clamp. The offset is `bias / 16777216 + slope`, then limited to `[-clamp, clamp]`. Clamp must be finite and in 0..=1. A non-finite slope or clamp is rejected. The sum with the primitive depth is clamped to 0..=1 before the depth compare. |
| 38 | clear render target float (v2) | `u32` format, `i32` x, `i32` y, `u32` width, `u32` height, 4 `f32` RGBA. Formats are 0 BGRA8 UNORM, 1 RGBA8 UNORM, 2 R8 UNORM, 3 RGBA8 SNORM, 4 BGRA8 sRGB with linear alpha. UNORM and SNORM use round-to-nearest-even. NaN is 0. SNORM maps -1 to -127 and 1 to 127. |
| 39 | clear depth-stencil float (v2) | `i32` x, `i32` y, `u32` width, `u32` height, `u8` flags (1 depth, 2 stencil, 3 both), `u8` format (1 D16, 2 D24S8, 3 D32 float), `u8` stencil, 1 byte unused, `f32` depth. Depth must be finite and is clamped to 0..=1. Stencil is only legal on D24S8. |
| 40 | resolve subresource (v2) | `i32` src x, `i32` src y, `u32` src width, `u32` src height, `i32` dst x, `i32` dst y, `u8` samples (1 copy, 4 box average of each 2x2), 3 bytes unused. A 4-sample resolve requires even source edges and a destination that does not overlap the source. The average uses round-to-nearest-even. |
| 41 | generate mips (v2) | `u8` levels 1..=4, 3 bytes unused. The surface pitch must be tightly packed. Each level is a 2x2 box filter written after the previous level in the same caller buffer. |
| 42 | dispatch (v2) | `u32` group count x, y, z, `u32` UAV stride (0 means raw bytes; otherwise a multiple of 4 and at most 1024). The product of the group counts is at most 64, and the product with the shader's thread-group size is at most 64. Stage 2 of record 25 binds the compute shader. |
| 43 | create sampler (v2) | `u8` slot 0..3, `u8` filter (0 point, 1 linear, 2 anisotropic bounded to 2 taps), `u8` address (0 wrap, 1 clamp, 2 mirror, 3 border), `u8` max anisotropy 1 or 2, 4-byte border RGBA, `f32` mip bias in -16..=16. |
| 44 | set shader resource (v2) | `u8` slot 0..3, `u8` sRGB (0 UNORM, 1 sRGB decode on RGB), `u8` mip count 1..=4, 1 byte unused, `u16` width, `u16` height. Marks the slot bound. |
| 45 | map upload (v2) | `i32` x, `i32` y, `u32` width, `u32` height, `u32` blob offset, `u32` byte length. Length must equal width times height times the surface stride of one pixel. Bytes are copied from the caller blob. A rectangle outside the surface is rejected. |
| 46 | present flip (v2) | `u32` backbuffer subresource (0), `u32` sync interval 0..=4, `u32` flags (0). Packs the color surface into the caller UAV when that buffer is large enough. The host framebuffer checksum is the FNV-1a of those packed bytes. |

**[V]** `refexec` rasterizes into the caller framebuffer only. A non-finite or huge coordinate does not panic and does not write outside that rectangle. The fill rule is top-left: a boundary pixel belongs to the triangle that walks that edge downward, or leftward when the edge is horizontal. Back-face culling uses the cull record. Depth, blend, and sampling above are **NOT-GPU-VERIFIED**.

**[V]** `umd/nvdriver-umd/src/refexec.rs` replays a stream into a caller-owned framebuffer. Vertex and index scratch are caller-provided slices, not a heap allocation. The same path is **NOT-GPU-VERIFIED**.

Stages are VS 0, HS 1, DS 2, GS 3, PS 4, CS 5. Replay applies the version-1 records to a fresh pipeline tracker. Draw and present increment counters there and do not submit work. Pixel tests live in the reference executor.

`CreateBlendState`, `CreateDepthStencilState`, `CreateRasterizerState`, `CreateSampler`, `CreateElementLayout`, and `CreateQuery` stay `E_NOTIMPL`. Their argument structs are not in the measured create-resource probe. See [UMD_STATE_TRACKER.md](UMD_STATE_TRACKER.md). `Present1` stays `E_NOTIMPL` as well. DXGI `Present` now returns `E_NOTIMPL` too (honest-failure slice: no `PresentCb` stored, nothing submitted); record 12 remains defined in this format for replay. `DXGI_DDI_ARG_PRESENT` is the measured 0x38-byte record from [UMD_D3D11_CONTRACT.md](UMD_D3D11_CONTRACT.md) section 11.

**[V]** The device, allocation, capability, and submission envelopes that carry a recorded stream to the miniport are versioned wire structs in `src/common/abi/src/umd_submit.rs`, validated fail-closed by `src/nvidia/src/gpu/umd_submit_valid.rs`. See [UMD_KMD_SUBMIT_ABI.md](UMD_KMD_SUBMIT_ABI.md). That contract is **NOT-GPU-VERIFIED**.
