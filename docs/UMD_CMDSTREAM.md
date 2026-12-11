# UMD command stream

Hand-written. Not generated. Host tests in `umd/nvdriver-umd/src/cmdstream.rs` encode and decode this format. Nothing here was submitted to a GPU. Draw and Present records are **NOT-GPU-VERIFIED**.

The buffer is fixed-capacity and does not allocate. The bytes are little-endian.

## Versions

Version 1 is types 1 through 12. Version 2 adds types 13 through 17. A stream stays version 1 until it contains one of those records; the encoder then stores version 2 in the header.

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
| 14 | clear DSV (v2) | `i32` x, `i32` y, `u32` width, `u32` height, `u8` depth byte, 3 bytes unused |
| 15 | copy subresource (v2) | `i32` src x, `i32` src y, `u32` width, `u32` height, `i32` dst x, `i32` dst y. Skeleton: same-surface copy only. Full typed-subresource copy is **UNVERIFIED**. |
| 16 | update subresource (v2) | Same header as clear RTV. Skeleton: solid fill, not a sysmem upload. **UNVERIFIED** against the DDI. |
| 17 | fixed-function vertices (v2) | 4-byte RGBA, `u16` count (0, 3, or 6), then count XY pairs in NDC. `Draw` rasterizes them. |

`umd/nvdriver-umd/src/refexec.rs` replays a stream into a caller-owned framebuffer. Clear and a flat screen-space triangle list produce pixels in host tests. That rasterizer is **NOT-GPU-VERIFIED**. Vertex scratch is a caller-provided float slice, not a heap allocation.

Stages are VS 0, HS 1, DS 2, GS 3, PS 4, CS 5. Replay applies these records to a fresh pipeline tracker. Draw and present increment counters only. They do not submit work.

`CreateBlendState`, `CreateDepthStencilState`, `CreateRasterizerState`, `CreateSampler`, `CreateElementLayout`, and `CreateQuery` stay `E_NOTIMPL`. Their argument structs are not in the measured create-resource probe. See [UMD_STATE_TRACKER.md](UMD_STATE_TRACKER.md). `Present1` stays `E_NOTIMPL` as well. `DXGI_DDI_ARG_PRESENT` is the measured 0x38-byte record from [UMD_D3D11_CONTRACT.md](UMD_D3D11_CONTRACT.md) section 11.
