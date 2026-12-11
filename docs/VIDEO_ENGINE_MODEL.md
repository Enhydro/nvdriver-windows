# NVENC / NVDEC / OFA Video Engine Session & Unlock-Parity Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`video_engine_model.rs`](../src/nvidia/src/gpu/video_engine_model.rs) (with [`video_engine_model/tests.rs`](../src/nvidia/src/gpu/video_engine_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of the NVENC, NVDEC, and OFA (Optical Flow) engine capability matrix across `ArchFamily`, the NV2080 engine-type mapping, and a fixed-capacity session allocator whose NVENC ceiling follows the unlock-parity rule in [`PARITY_AND_UNLOCKS.md`](PARITY_AND_UNLOCKS.md). **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every engine ordinal, control command, caps-table size, and class ID in `video_engine_model.rs` is derived from the read-only `open-gpu-kernel-modules` SDK headers and existing repo contracts:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:308` — `NV2080_ENGINE_TYPE_NVDEC0` is the `NV2080_ENGINE_TYPE_BSP` alias (`0x13`). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:317` — `NV2080_ENGINE_TYPE_NVENC0` is the `NV2080_ENGINE_TYPE_MSENC` alias (`0x1b`); `NVENC1=0x1c`, `NVENC2=0x1d` follow at lines 318-319. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:343,357` — `NV2080_ENGINE_TYPE_OFA0=0x33`, `NV2080_ENGINE_TYPE_NVENC3=0x3f`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:356` — `NV2080_ENGINE_TYPE_OFA1=0x3e`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:391-395` — enumeration maxima `NVENC_SIZE=4`, `NVDEC_SIZE=8`, `OFA_SIZE=2` (comment at line 388 pins `NVENC_SIZE=4` for GB20X-era chips). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl2080_notification.h:408` — `NV2080_ENGINE_TYPE_NVENC(i)` macro: instances 0-2 are contiguous from `NVENC0`, instance 3 is `NVENC3`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080nvenc.h:59,73,84` — `NV0080_CTRL_CMD_NVENC_GET_CAPS=0x801b01`, `NVENC_CAPS_TBL_SIZE=6`, V2 command `0x801b02`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080nvdec.h:62,80,106` — `NV0080_CTRL_CMD_NVDEC_GET_CAPS=0x801c01`, `NVDEC_CAPS_TBL_SIZE=8`, V2 command `0x801c02`. **[A]**
- Class headers in `inc/class/` (define at line 27-34 of each file): `clb0b0.h` Maxwell decoder `0xb0b0`; `clc0b7.h` Pascal encoder `0xc0b7`; `clc1b0.h`/`clc1b7.h` Volta `0xc1b0`/`0xc1b7`; `clc2b0.h`/`clc2b7.h` Turing `0xc2b0`/`0xc2b7`; `clc6b0.h` Ampere decoder `0xc6b0`; `clc6fa.h` Ampere OFA `0xc6fa`; `clc7b0.h`/`clc7b7.h`/`clc7fa.h` Ada `0xc7b0`/`0xc7b7`/`0xc7fa`; `clc9b0.h`/`clc9b7.h`/`clc9fa.h` Hopper `0xc9b0`/`0xc9b7`/`0xc9fa`; `clcdb0.h`/`clcdfa.h` GB100 decoder `0xcdb0` and OFA `0xcdfa`, pinned by the `__gb100_*` include guards in those two files. **[A]**
- Repo contracts: [`video_falcon.rs`](../src/nvidia/src/gpu/video_falcon.rs) (`NVENC_MAX_CONCURRENT_SESSIONS=0xFFFF`, class-id port including Maxwell encoder `0xb0b7`), [`ofa_nvjpg.rs`](../src/nvidia/src/gpu/ofa_nvjpg.rs) (Ampere/Ada/Hopper OFA classes `0xc6fa`/`0xc7fa`/`0xc9fa`), [`controls.rs`](../src/nvidia/src/rmapi/controls.rs) (`NVENC_SESSIONS_UNLIMITED=0xFFFF`), and [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) (`WddmEngineType` numeric codes 2 and 3 for VideoDecode/VideoEncode). **[A]**

## Engine Types and Capability Controls

**[A]** The model encodes the three indexed engine families with the header macros reproduced in Rust (`nvdec_engine_type`, `nvenc_engine_type`, `ofa_engine_type`): NVDEC instances are contiguous (`0x13..0x1a`), NVENC instance 3 jumps to `0x3f` (`NVENC3`) instead of continuing the `0x1b` run, and OFA instance 1 sits at `0x3e` instead of `0x34`. **[A]**

**[A]** Runtime codec/feature discovery uses the opaque GET_CAPS tables above (6 bytes for NVENC, 8 bytes for NVDEC); the open headers do not define the bit positions inside those tables, so no caps-bit semantics are encoded in this model. **[A]**

## Capability Matrix

**[A]** Generation rows below list engine presence and codec support at generation level. Codec rows are generation knowledge from the open headers' generation prefixes plus repo ports; the exact caps-bit mapping inside the GET_CAPS tables remains runtime discovery. Instance counts are generation maxima for the named generation: individual SKUs expose fewer instances, discovered at runtime through the `NV2080_CTRL_CMD_GPU_GET_ENGINES_V2` engine-caps bitmask already decoded by the GSP-RM core. **[A]**

| ArchFamily | NVENC | NVDEC | OFA | Encode codecs | Decode codecs | NVENC session ceiling | Evidence |
|---|---|---|---|---|---|---|---|
| Maxwell1 | 1 | 1 | 0 | H.264 | H.264 | `0xFFFF` | [A] |
| Maxwell2 | 1 | 1 | 0 | H.264 | H.264, HEVC, VP9 | `0xFFFF` | [A] |
| Pascal | 1 | 1 | 0 | H.264, HEVC | H.264, HEVC, VP9 | `0xFFFF` | [A] |
| Volta | 1 | 1 | 0 | H.264, HEVC | H.264, HEVC, VP9 | `0xFFFF` | [A] |
| Turing | 1 | 1 | 1 | H.264, HEVC, VP9 | H.264, HEVC, VP9 | `0xFFFF` | [A] |
| Ampere | 2 | 1 | 1 | H.264, HEVC, AV1, VP9 | H.264, HEVC, AV1, VP9 | `0xFFFF` | [A] |
| Hopper | 1 | 1 | 1 | H.264, HEVC, VP9 | H.264, HEVC, AV1, VP9 | `0xFFFF` | [A] |
| Ada | 2 | 1 | 1 | H.264, HEVC, AV1, VP9 | H.264, HEVC, AV1, VP9 | `0xFFFF` | [A] |
| Blackwell1 | 1 | 1 | 1 | H.264, HEVC, AV1, VP9 | H.264, HEVC, AV1, VP9 | `0xFFFF` | [A] |
| Blackwell2 | 2 | 1 | 1 | H.264, HEVC, AV1, VP9 | H.264, HEVC, AV1, VP9 | `0xFFFF` | [A] |
| Rubin | 0 | 0 | 0 | — | — | 0 | [A] |

**[A]** The Rubin row is intentionally zeroed: no Rubin generation data is established in the open headers or repo contracts read for this model. **[A]**

## Session Allocator and Unlock-Parity Invariant

**[A]** `VideoSessionTable` is a fixed `[Option<VideoSession>; 64]` heap-free table (`MAX_VIDEO_SESSION_SLOTS`). `allocate` checks the caller's `VideoEngineCaps` row (engine presence, instance bound, codec in the generation mask; OFA requires `codec: None`), `submit` records in-order completion tokens with push/semaphore-style sequencing, `complete` enforces oldest-first completion, `destroy` refuses busy sessions, and `reset` frees every slot while keeping IDs monotonic so stale IDs fail closed. **[A]**

**[A]** Unlock parity: `max_sessions(arch, Encode)` returns `NVENC_SESSIONS_UNLIMITED` (`0xFFFF`, identical to `rmapi::controls::NVENC_SESSIONS_UNLIMITED`) for every architecture with an encoder. No 3/5/8 consumer session cap exists in this model; the only Encode bound is the 64-slot model table itself, which is storage, not an advertised driver-stack limit. Decode and OFA report the table capacity as their model bound. **[A]**

**[A]** Submission seam: `SubmitReceipt` carries the `NV2080_ENGINE_TYPE_*` ordinal and the `submit_model::WddmEngineType` classification (`VideoEncode` code 3, `VideoDecode` code 2 via `verified_wdk_code`); OFA receipts carry `wddm_engine_type: None` because no numeric WDDM code for OFA is established in the repo contracts. **[A]**

## RM/GSP-RM Class IDs

**[A]** `class_id(arch, kind, instance)` returns `Some` only where an open class header (or, for the Maxwell encoder, the repo `video_falcon` port) pins the value; instance bounds always come from the capability row. **[A]**

| ArchFamily | NVENC class | NVDEC class | OFA class | Evidence |
|---|---|---|---|---|
| Maxwell1/Maxwell2 | `0xb0b7` | `0xb0b0` | — | [A] |
| Pascal | `0xc0b7` | UNVERIFIED | — | [A] |
| Volta | `0xc1b7` | `0xc1b0` | — | [A] |
| Turing | `0xc2b7` | `0xc2b0` | — | [A] |
| Ampere | `0xc7b7` | `0xc6b0` | `0xc6fa` | [A] |
| Ada | `0xc7b7` | `0xc7b0` | `0xc7fa` | [A] |
| Hopper | `0xc9b7` | `0xc9b0` | `0xc9fa` | [A] |
| Blackwell1 (GB100) | UNVERIFIED | `0xcdb0` | `0xcdfa` | [A] |
| Blackwell2 | UNVERIFIED | UNVERIFIED | UNVERIFIED | [A] |
| Rubin | UNVERIFIED | UNVERIFIED | UNVERIFIED | [A] |

## UNVERIFIED Items

- Pascal NVDEC class ID: no `clc0b0.h`-style decoder header exists in the open export read for this model, so `class_id(Pascal, Decode, _)` returns `None`. UNVERIFIED.
- Blackwell encoder class ID: no `clcdb7.h` exists in the open export (GB100 decoder/OFA are pinned by `__gb100_` guards, the encoder is not), so `class_id(Blackwell1, Encode, _)` returns `None`. UNVERIFIED.
- Blackwell2 (consumer GB20x) and Rubin class IDs: candidate prefixes (`0xce**`, `0xcf**`, `0xd0**`-`0xd2**`) exist in the export without a generation mapping in the sources read, so all rows return `None`. UNVERIFIED.
- Maxwell encoder class `0xb0b7`: no `clb0b7.h` exists in the open export; the value comes from the repo `video_falcon.rs` port of the Linux driver. UNVERIFIED against the open headers alone.
- NVENC/NVDEC GET_CAPS table bit semantics (which bit means which codec/feature): the open headers define only command IDs and table sizes, so the codec matrix above is generation knowledge until a caps-table REA or a runtime table capture pins the bits. UNVERIFIED.
- Per-SKU instance counts (e.g. dual-NVDEC Pascal/Turing SKUs, single-NVENC Ampere SKUs): rows encode generation maxima; the runtime authority is the GET_ENGINES_V2 engine-caps bitmask. UNVERIFIED per SKU.
- Falcon method encodings for NVENC/NVDEC/OFA session submission (method offsets, semaphore payload formats inside engine pushbuffers): not present in the open SDK class headers read here beyond the caps controls, so `submit` models sequencing/state only. UNVERIFIED.
- Live GSP-RM execution on Windows WDDM (`[VM]`/`[H]`) remains UNVERIFIED.

## Verification (`[V]`)

**[V]** Host unit tests in [`video_engine_model/tests.rs`](../src/nvidia/src/gpu/video_engine_model/tests.rs) cover: the full 11-row capability matrix against the header enumeration bounds, NVENC session ceilings equal to `rmapi::controls::NVENC_SESSIONS_UNLIMITED` on every encoder architecture plus allocation of 16 concurrent encode sessions (beyond any consumer cap), the non-contiguous NVENC3 engine-type mapping, class-ID `Some`/`None` rows including the GB100 decoder/OFA pins, allocator validation (unsupported engine/codec/instance, OFA codec rejection), the submit/complete/destroy lifecycle with in-order completion, busy-destroy refusal, stale-ID rejection, `submit_model` WDDM codes 2/3 on receipts, table-full at 64 slots, reset freeing, and byte-identical determinism of IDs and receipts across runs. **[V]**
