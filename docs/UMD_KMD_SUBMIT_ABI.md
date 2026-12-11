# UMD<->KMD Submission Contract

Hand-written. Not generated. Host tests in
[`umd_submit.rs`](../src/common/abi/src/umd_submit.rs) (wire codecs and
layouts) and [`umd_submit_valid.rs`](../src/nvidia/src/gpu/umd_submit_valid.rs)
(with [`tests.rs`](../src/nvidia/src/gpu/umd_submit_valid/tests.rs), KMD-side
validator) cover this contract. Nothing here was submitted to a GPU, and no
submission path is wired to `kernel-wddm`: this contract is
**NOT-GPU-VERIFIED**.

## Purpose

The pure-Rust UMD records NVCS command buffers (see
[UMD_CMDSTREAM.md](UMD_CMDSTREAM.md)), but a real D3D11 app also needs the
driver-data plumbing around them: creating a device/context, describing
allocations, quoting capabilities, and handing a command buffer plus its
patch list to the miniport. This document defines those wire structs and the
fail-closed validator the KMD runs before accepting them.

## Evidence tags

- **[D]** Public Microsoft Learn documentation, cited by structure name
  only. No Learn text, tables, or numeric layouts are copied: `D3DDDIARG_CREATEDEVICE`,
  `D3DDDIARG_CREATECONTEXT`, `D3DDDIARG_CREATEALLOCATION`,
  `D3DKMT_CREATEALLOCATION`, `D3DDDICB_RENDER`, `D3DDDICB_PRESENT`,
  `D3DKMT_SUBMITCOMMAND`, `D3DDDICB_QUERYADAPTERINFO`, `DXGI_FORMAT`,
  `D3D10_DDI_RESOURCE_BIND_FLAG`.
- **[A]** Static analysis: every struct below has an exact `size_of` /
  `offset_of` test and a `Wire` encode/decode round-trip in
  [`umd_submit.rs`](../src/common/abi/src/umd_submit.rs); every validator
  rule has a golden plus hostile test in
  [`tests.rs`](../src/nvidia/src/gpu/umd_submit_valid/tests.rs). **[A]**
- **[V]** Offline host verification only: `cargo test` (workspace),
  `fuzz_wire.rs` additions for all six wire types, and a deterministic
  PRNG fuzz over the validator byte entry points asserting no panic and no
  out-of-bounds write on arbitrary bytes. **[V]**

## UNVERIFIED items

- Numeric WDK discriminants transcribed here (`DXGI_FORMAT` values,
  `D3D10_DDI_RESOURCE_BIND_FLAG` bits, `DXGK_ENGINE_TYPE`-shaped engine
  values) follow the public docs named above and are **UNVERIFIED** against
  the WDK headers; the validator rejects anything outside the transcribed
  set.
- No VM (`[VM]`) or hardware (`[H]`) execution exists for this contract;
  the `kernel-wddm` submission wiring is future work.
- Magic collision (found P-GLM-14): dxgkrnl standard-allocation
  private data (`STD_ALLOC_MAGIC` in `kernel-wddm/src/dxgk.rs`) is
  the same "NVSA" dword as `UMD_ALLOC_PRIVATE_MAGIC`, at 0x20 bytes
  vs the envelope's 0x30. The kernel inspector therefore treats
  0x20-byte NVSA-magic blobs as std allocations (`NotEnvelope`)
  and only validates NVSA at envelope size; inspectors also read
  the 4-byte magic before any wider copy.
- Kernel wiring (P-GLM-13, `kernel-wddm/src/dxgk/umd_private.rs`):
  the validator state is adapter-scoped (`WddmAdapterContext`), not
  per-device/per-context as sketched above; registered handles are
  the low 32 bits of KMD allocation wrapper pointers (UMD handles
  are `u32` by contract); NVDU device envelopes enter via
  `CreateContext` private data and `Escape` (the measured
  `DXGKARG_CREATEDEVICE` layout has no private-data field); NVSB
  copies are capped at the 428-byte envelope maximum; valid
  envelopes change no execution path today (Escape still answers
  `NOT_SUPPORTED` for non-NVL payloads, SubmitCommand proceeds
  exactly as before). Per-context validator state, full-range
  handle registration, and any live submission remain UNVERIFIED.

## Envelopes (all `version == 1`, FNV-1a checksum over all preceding bytes)

**[A]** Custom envelopes; no one-to-one public struct exists, so each is
versioned and checksummed. Magic words are ASCII little-endian.

| Struct | Magic | Size | Fields |
|---|---|---|---|
| `UmdDevicePrivate` | `NVDU` (`0x5544564E`) | `0x18` | `magic` +0x00, `version` +0x04, `node_ordinal` +0x08 (WDDM node, `0..=7`), `engine_type` +0x0c (`1`=3D, `2`=VideoDecode, `3`=VideoEncode, `5`=Copy, `7`=Compute), `caps_flags` +0x10 (opaque UMD bits), `checksum` +0x14 |
| `UmdAllocPrivate` | `NVSA` (`0x4153564E`) | `0x30` | `magic` +0x00, `version` +0x04, `width` +0x08, `height` +0x0c, `depth` +0x10, `mip_levels` +0x14 (`1..=16`), `format` +0x18 (`0`=UNKNOWN, `28`=R8G8B8A8_UNORM, `87`=B8G8R8A8_UNORM), `bind_flags` +0x1c (`0x01` vertex, `0x02` index, `0x04` constant, `0x08` shader-resource, `0x10` stream-output, `0x20` render-target, `0x40` depth-stencil), `tiling` +0x20 (`0`=linear, `1`=tiled, `2`=swizzled), `size_bytes` u64 +0x24, `checksum` +0x2c |
| `UmdSubmitDesc` | `NVSB` (`0x4253564E`) | `0x2c` | `magic` +0x00, `version` +0x04, `cmd_gpu_va` u64 +0x08 (NVCS buffer GPU VA), `cmd_len` +0x10, `fence_value` +0x14 (strictly monotonic), `alloc_count` +0x18, `patch_count` +0x1c, `flags` +0x20 (bit 0 = present), `reserved` +0x24 (zero), `checksum` +0x28 |
| `UmdAllocHandle` | — | `8` | `handle` +0x00 (non-zero KMD handle), `flags` +0x04 (bit 0 = write access) |
| `UmdPatchEntry` | — | `8` | `patch_offset` +0x00 (4-aligned, +8 bytes inside `cmd_len`), `alloc_slot` +0x04 (index into the handle list) |
| `UmdCapsBlob` | `NVSC` (`0x4353564E`) | `0x20` | `magic` +0x00, `version` +0x04, `struct_size` +0x08 (must equal `0x20`), `caps_flags` +0x0c (bit 0 = present supported), `max_allocs` +0x10, `max_patches` +0x14, `max_cmd_bytes` +0x18 (multiple of 4), `checksum` +0x1c |

The UMD builds each header with `build` / `reference`, which stamp magic,
version, and checksum. The trailing handle/patch lists follow the
`UmdSubmitDesc` header as `alloc_count` x `UmdAllocHandle` then
`patch_count` x `UmdPatchEntry`.

## Validator rules (fail-closed, no state change on error)

**[A]** `SubmitValidator` (per context: owned-handle table up to 64,
last accepted fence, quoted caps) enforces, in order:

1. Magic, version (`== 1`), and checksum match on every header.
2. Device: known engine type; `node_ordinal <= 7` (mirrors
   `submit_model::MAX_NODES`).
3. Allocation: non-zero dims within `16384` per axis; `mips 1..=16`;
   known format and bind bits (non-zero subset of `0x7f`); known tiling;
   non-zero byte size; a `RENDER_TARGET` binding needs a real color format.
4. Caps: `struct_size == 0x20`; `max_allocs 1..=16`, `max_patches 1..=32`,
   `max_cmd_bytes` a multiple of 4 within `4..=4MiB`.
5. Submission: `reserved == 0`, `flags <= 1`; `cmd_len` non-zero, a
   multiple of 4, within quoted and absolute caps; `cmd_gpu_va` non-zero
   and 4-aligned; fence strictly greater than the last accepted fence
   (the first fence must be non-zero); counts within caps and exactly
   matching the trailing slices; every handle non-zero, flag-clean, and
   previously registered (ownership); every patch 4-aligned, slotted
   inside the handle list, and fully inside `cmd_len` (offset `+ 8`
   bytes, checked arithmetic). Byte-slice entry points
   (`validate_submit_bytes`, `validate_device_bytes`,
   `validate_alloc_bytes`) additionally reject short buffers and
   count/size mismatches before decoding.

The validator has no `submit_model` / `channel_alloc_model` dependency,
so both models can call it without a dependency cycle; it shares the
`checksum_of` function with the ABI crate. Its `no_std` code uses
checked arithmetic and `.get()` only: no indexing, no `unwrap`, no
panics. **[V]**
