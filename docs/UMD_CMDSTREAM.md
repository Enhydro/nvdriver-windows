# UMD command stream

Hand-written. Not generated. Host tests in `umd/nvdriver-umd/src/cmdstream.rs` encode and decode this format. Nothing here was submitted to a GPU. Draw and Present records are **NOT-GPU-VERIFIED**.

The buffer is fixed-capacity and does not allocate. Version 1 is little-endian.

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

Stages are VS 0, HS 1, DS 2, GS 3, PS 4, CS 5. Replay applies these records to a fresh pipeline tracker. Draw and present increment counters only. They do not submit work.

`CreateBlendState`, `CreateDepthStencilState`, `CreateRasterizerState`, `CreateSampler`, `CreateElementLayout`, and `CreateQuery` stay `E_NOTIMPL`. Their argument structs are not in the measured create-resource probe. See [UMD_STATE_TRACKER.md](UMD_STATE_TRACKER.md). `Present1` stays `E_NOTIMPL` as well. `DXGI_DDI_ARG_PRESENT` is the measured 0x38-byte record from [UMD_D3D11_CONTRACT.md](UMD_D3D11_CONTRACT.md) section 11.
