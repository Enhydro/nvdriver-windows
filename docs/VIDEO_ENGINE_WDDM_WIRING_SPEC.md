# Video Engine (NVDEC / NVENC / OFA) WDDM Wiring Spec

**[A]** Design only, clean-room. No VM execution (`[VM]`), no hardware
execution (`[H]`), no code change in this spec. Base: `53cb4966`.
Inputs: the pure models in
[`VIDEO_ENGINE_MODEL.md`](VIDEO_ENGINE_MODEL.md) and
[`PRE_GSP_EXEC_MODEL.md`](PRE_GSP_EXEC_MODEL.md), the public Microsoft
contracts cited inline, and repo seats re-grepped at base (every
`file:line` below was re-read at `53cb4966`). Nothing here advertises a
video capability: §9 states the honest-caps rules that must hold before
any surface may do so.

## 0. Verdict in one paragraph

**[A]** Today the KMD enumerates video nodes but no caller can use them.
Node metadata for VideoDecode/VideoEncode exists
(`src/nvidia/src/rmapi/mod.rs:1836-1844`, `src/nvidia/src/gpu/submit_model.rs:1699-1716`),
yet the UMD has no video DDI at all
(`umd/nvdriver-umd/src/adapter.rs:8-14` installs only the five
D3D10/11 adapter functions, and `get_caps` at
`umd/nvdriver-umd/src/adapter.rs:73-92` returns
`DXGI_ERROR_UNSUPPORTED` for every caps type except threading, shader,
and 3D pipeline), the INF delegates the UMD to the stock
`nvwgf2umx.dll` (`packaging/inf/nvdriver_wddm.inf:155-156`), and the
pure `video_engine_model` is UNWIRED
(`docs/MODEL_WIRING_AUDIT.md:973-978`; roadmap row 36 at
`docs/WIRING_ROADMAP.md:76`). So enumeration currently runs ahead of
reachability. The sections below map each Windows surface to its owner,
state what the models already decide, and rank the steps that close the
gap without over-claiming.

## 1. Surface map: who owns what

**[A]** Four distinct Windows surfaces can reach the same three engines.
They must not be conflated, because each has a different caps gate and a
different owner in this repo.

| Surface | App-facing contract | Driver-side owner | Caps gate |
|---|---|---|---|
| D3D11 video (decode + process) | `ID3D11VideoDevice` profile/config enumeration, `CreateVideoDecoder` | UMD video DDI, then UMD-private escapes to KMD | `GetVideoDecoderProfileCount`/`GetVideoDecoderProfile`, `CheckVideoDecoderFormat` |
| DXVA2 (legacy decode) | `IDirectXVideoDecoderService::GetDecoderDeviceGuids` | Same UMD video DDI, GUID-translated | Decoder-device GUID list |
| D3D12 video (decode, encode, process) | `ID3D12VideoDevice::CheckFeatureSupport` with `D3D12_FEATURE_VIDEO` | UMD D3D12 video DDI, then escapes to KMD | Per-feature support structs, incl. encoder-codec query |
| Media Foundation | MFT `IMFTransform` pipelines; D3D-aware MFTs receive a device manager | Inbox/vendor MFT in user mode; KMD sees nothing directly | `MF_SA_D3D11_AWARE`, `MFT_MESSAGE_SET_D3D_MANAGER` |
| KMD node enumeration | `DxgkDdiGetNodeMetadata` per node ordinal | KMD only | `DXGK_NODEMETADATA` per node; `NbAsymetricProcessingNodes` count |

**[A]** The Microsoft source for the D3D11 row is
`ID3D11VideoDevice`, which exposes `GetVideoDecoderProfileCount`,
`GetVideoDecoderProfile`, `GetVideoDecoderConfigCount`,
`GetVideoDecoderConfig`, `CheckVideoDecoderFormat`, and
`CreateVideoDecoder`:
<https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nn-d3d11-id3d11videodevice>.
The decoder creation parameters are the GUID profile in
`D3D11_VIDEO_DECODER_DESC`:
<https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_video_decoder_desc>.
The UMD-side DDI for that device is the D3D11 video device function
table (`pfnCreateVideoDecoder` and siblings), summarised at
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/d3d11-video-playback-improvements>.

**[A]** The DXVA2 GUID list is the legacy spelling of the same decoder
profiles. The public table lists `DXVA2_ModeH264_*` (MoComp, IDCT, and
VLD, each with and without film-grain technology),
`DXVA2_ModeHEVC_VLD_Main`, `DXVA2_ModeHEVC_VLD_Main10`, MPEG-2 and
VC-1 modes, and WMV modes; it does not list VP9 or AV1 GUIDs:
<https://learn.microsoft.com/en-us/windows/win32/api/dxva2api/nf-dxva2api-idirectxvideodecoderservice-getdecoderdeviceguids>.
D3D11 profiles are the superset path; DXVA2 GUID advertisement must be
derived from the D3D11 profile set the UMD actually implements, never
copied from the generation matrix.

**[A]** D3D12 video is a separate device model: query with
`ID3D12VideoDevice::CheckFeatureSupport` passing a `D3D12_FEATURE_VIDEO`
value, create a decoder with `CreateVideoDecoder`, and submit
`DecodeFrame` on a video decode command queue; encode has its own
command list and encoder-codec feature query:
<https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview>.
(The "Direct3D 12 Video Enumerations" index page was fetched as a
near-empty stub during review and is not relied on for any claim here;
encode-feature detail below is sourced from the public DirectX
encoding spec instead.)
This repo's UMD is D3D11-only at base (supported versions
`D3D11_0`/`D3D10_1`/`D3D10_0` at `umd/nvdriver-umd/src/adapter.rs:50-54`),
so D3D12 video ranks after the D3D11 path (§10, S8).

**[A]** Media Foundation never talks to the KMD. A D3D-aware decode MFT
sets `MF_SA_D3D11_AWARE`, receives `MFT_MESSAGE_SET_D3D_MANAGER`, and
calls `IMFDXGIDeviceManager::GetVideoService` for
`IDirectXVideoDecoderService`; format negotiation must then return
DXVA-compatible media types or `MF_E_UNSUPPORTED_D3D_TYPE`:
<https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts>,
and the D3D11-in-MF decoding contract is at
<https://docs.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation>.
Consequence: once the D3D11 video path works, **inbox** MF decode MFTs
work with no new code in this repo. MF *encode* is different: D3D11
video has no encode device, so a hardware encode MFT is a separately
shipped user-mode DLL (or the D3D12 Video Encode API). §5 and OPEN Q5
treat that as its own deliverable, not a KMD feature.

## 2. Node and engine enumeration (the one surface that exists today)

**[A]** `DxgkDdiGetNodeMetadata` is implemented at
`kernel-wddm/src/dxgk.rs:7797-7833` (slot asserted in the init table at
`kernel-wddm/src/dxgk.rs:1065`). It looks the ordinal up in the pure
Ampere table (`src/nvidia/src/gpu/submit_model.rs:1752-1756`), encodes
via `encode_node_metadata_payload`
(`src/nvidia/src/gpu/submit_model.rs:1761-1789`), and on encoder error
falls back to the legacy byte filler `fill_node_metadata`
(`src/nvidia/src/rmapi/mod.rs:1830-1858`). Out-of-range ordinals are
rejected (`kernel-wddm/src/dxgk.rs:7823`), which is correct.

**[A]** The current Ampere node table is eight rows
(`src/nvidia/src/gpu/submit_model.rs:1662-1735`): 0=3D, 1=Copy,
2=Paging (Copy engine, dedicated-paging flag), 3=Compute, 4=Video
Decode (`NvDec(0)`, code 2), 5=Video Encode (`NvEnc(0)`, code 3),
6=Copy 1 (`Copy(2)`), 7=Optical Flow (`Ofa`, `VideoProcessing`).
Multi-instance engines (the model matrix allows 2x NVENC on Ampere/Ada/
Blackwell2 and up to 8 NVDEC instances by `NV2080_ENGINE_TYPE` bounds)
have no node rows beyond instance 0; instance>=1 nodes are a later
enumeration step, gated per §9 rule 2.

**[A]** Three enumeration defects must be fixed before any video node
is treated as proven:

1. **OFA is mislabelled Compute on the wire.** Node 7's
   `WddmEngineType::VideoProcessing` has no verified code
   (`src/nvidia/src/gpu/submit_model.rs:1641`), so
   `encode_node_metadata_payload` errors (pinned by
   `src/nvidia/src/gpu/submit_model/tests.rs:388-395`), and the KMD fallback then hits
   the default arm `(7, b"Compute")` at
   `src/nvidia/src/rmapi/mod.rs:1843`. The handler comment at
   `kernel-wddm/src/dxgk.rs:7809-7812` says OFA keeps "the legacy rmapi
   bytes" — those bytes say Compute. Silent relabelling is exactly the
   dishonest-caps failure this spec forbids (§9 rule 5).
2. **The node count disagrees with the table.**
   `fill_driver_caps_baseline` writes
   `NbAsymetricProcessingNodes = 6` (3D, Copy, Paging, Compute,
   VideoDecode, VideoEncode) at `src/nvidia/src/rmapi/mod.rs:1890-1891`,
   while `DxgkDdiGetNodeMetadata` happily answers ordinals 6 and 7 from
   the 8-row table. Microsoft defines the count as "the number of
   parallel engines that the GPU supports"
   (<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpuenginetopology>).
   Equating that count with the `GetNodeMetadata` ordinal range is
   this spec's inference **[A]** (the topology page does not itself
   state the equivalence, and notes the count is ignored when the
   `MultiEngineAware` SchedulingCaps bit is clear — this repo sets it,
   `0x1d` at `src/nvidia/src/rmapi/mod.rs:1884-1885`). The inference is
   adopted as the design rule: count and enumerable set are the same
   number, derived from one source table, not two constants.
3. **`FriendlyName` is written for every node.**
   `encode_node_metadata_payload` always copies the name
   (`src/nvidia/src/gpu/submit_model.rs:1775-1781`), and the legacy
   filler does the same (`src/nvidia/src/rmapi/mod.rs:1846-1852`).
   Microsoft's contract is the opposite: the KMD *must* provide a name
   when `EngineType` is `DXGK_ENGINE_TYPE_OTHER` and *should* otherwise
   set an empty NULL-terminated string
   (<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata>).
   Task Manager counter naming may be why names are populated today;
   that is a deviation to record and decide (OPEN Q1), not to silently
   extend to new nodes.

**[A]** Public-enum correction for the OFA question. Microsoft's
`DXGK_ENGINE_TYPE` order is `OTHER=0, 3D=1, VIDEO_DECODE=2,
VIDEO_ENCODE=3, VIDEO_PROCESSING=4, SCENE_ASSEMBLY=5, COPY=6, OVERLAY,
CRYPTO, VIDEO_CODEC, MAX`:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-dxgk_engine_type>.
Two consequences. First, the repo's verified codes for the video
engines (Decode=2, Encode=3 at `src/nvidia/src/gpu/submit_model.rs:1637-1638`)
agree with the public enum, so the video rows are safe. Second,
`VIDEO_PROCESSING=4` exists publicly but means *post-decode* processing
("RGB surface conversion, filtering, stretching, color correction,
deinterlacing") per the same page — that is the video-processor engine,
not optical-flow motion estimation. Microsoft's selection rules on the
same page say: pick the dominant describe-able type, and use `OTHER`
only when nothing fits, with `OTHER` being "for proprietary or unique
functionality". Optical flow fits neither VIDEO_PROCESSING nor any
other listed value, so the honest enumeration for OFA, *if* it is ever
enumerated, is `OTHER` (0) plus the mandatory `FriendlyName`
"Optical Flow" — subject to pinning the numeric values against the
target WDK `d3dkmdt.h` and a `[VM]` acceptance check (OPEN Q1). Until
then the safe state is: do not enumerate node 7 at all (and do not
count it), rather than enumerate it as Compute.

**[A]** Related pre-existing discrepancy, recorded not fixed here: the
repo asserts Copy=5 and Compute=7
(`src/nvidia/src/rmapi/mod.rs:1835`, `src/nvidia/src/gpu/submit_model.rs:1639-1640`),
while the public Microsoft enum above places COPY at position 7 in
declaration order (value 6) and lists no COMPUTE member. The numeric
pin must be re-checked against the exact WDK header the KMD builds
with before anyone touches non-video nodes; video codes 2/3 are
unaffected because both orders agree there. This is OPEN Q2.

**[A]** Node *presence* truth is per-SKU, not per-generation. The pure
model's instance counts are generation maxima
(`src/nvidia/src/gpu/video_engine_model.rs:170-172`); runtime presence
comes from `NV2080_CTRL_CMD_GPU_GET_ENGINES_V2` (`0x20800170`). The
reply is a **count-plus-list**, not a bitmask:
`decode_subdevice_engines_v2_reply`
(`src/nvidia/src/gpu/channel_alloc_model.rs:2611-2632`) reads a `u32`
count at `+0x00` then that many `u32` engine-type entries
(`src/nvidia/src/gpu/channel_alloc_model.rs:2618-2630`); the params
size `0x154` is pinned at `src/nvidia/src/gpu/channel_alloc_model.rs:163`.
(The inherited "bitmask" wording in `docs/VIDEO_ENGINE_MODEL.md:28,78`
and `src/nvidia/src/gpu/video_engine_model.rs:172` is wrong and is
superseded by this paragraph.) Worse, the two engine-ID spaces in-tree
are **unreconciled**: the existing handler's fixed reply list uses
`NVDEC0=0x0d, NVENC0..2=0x0e..0x10`
(`src/nvidia/src/rmapi/controls.rs:520-521`), while the
`NV2080_ENGINE_TYPE_*` numbering used by both
`src/nvidia/src/gpu/video_engine_model.rs:45-49` (`NVDEC0=0x13`,
`NVENC0=0x1b`) and `src/nvidia/src/gpu/channel_alloc_model.rs:95-96`
is a different space. S2 (§10) cannot intersect the reply list with
the model matrix until the space `GET_ENGINES_V2` actually returns is
pinned against `ctrl2080gpu.h:766-769` and `controls.rs:520-521` is
reconciled against those constants — that reconciliation is a stated
S2 precondition, not an assumption. Node rows 4/5 (and any future
instance rows) must be built from that list intersected with the model
matrix, never from `caps_for(arch)` alone (§9 rule 2).

## 3. D3D11 video and DXVA2 decode wiring

**[A]** Call chain, from the public contracts: the app (or an inbox MF
decoder MFT) calls `ID3D11VideoDevice::GetVideoDecoderProfileCount` /
`GetVideoDecoderProfile` to enumerate GUIDs,
`CheckVideoDecoderFormat` for output formats, and `CreateVideoDecoder`
with a `D3D11_VIDEO_DECODER_DESC` GUID plus a `D3D11_VIDEO_DECODER_CONFIG`
(decoder config: profile guidance, bitstream/entropy mode, and related config bits). The runtime
forwards each call into the UMD's D3D11 video device function table
(`pfnCreateVideoDecoder` etc.,<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/d3d11-video-playback-improvements>).
The UMD then turns a create into (a) private allocation/context data
on the decode node and (b) bitstream/DPB buffers. That flow is **not
escape-only**: it also takes the D3D11 video private-size seat
(`CalcPrivateVideoDecoderSize` family), `CreateAllocation` private
driver data, `CreateContext` private driver data, and decoder-buffer
queries — all listed on the playback-improvements page cited above,
and the validating-private-data page in §6 expressly covers
`DxgkDdiCreateAllocation` `pPrivateDriverData` as well as escapes.
The repo seats already exist in skeleton form: allocation private-data
inspection at `kernel-wddm/src/dxgk.rs:4432` (handler) with the
envelope check at `kernel-wddm/src/dxgk.rs:4463-4466`, and context
private-data inspection at `kernel-wddm/src/dxgk.rs:5890-5931`. S3
(§10) is scoped to escapes **plus** these allocation/context seats. GUID semantics never reach the KMD:
GUID-to-(codec, profile, level, chroma, bit depth) translation is a
UMD/runtime property, and the KMD receives only validated private
envelopes. That keeps the KMD surface small and matches this repo's
existing fail-closed envelope discipline (§6).

**[A]** Repo state at base: *none of this exists.* The UMD device
function table (`D3D11DdiDeviceFuncs` at
`umd/nvdriver-umd/src/abi.rs:187`) contains render-state/
bilt/present slots and no `pfn*Video*` slot; a repo-wide grep for
`pfn.*Video`, `ID3D11Video`, `D3D11_VIDEO`, `D3D12_VIDEO`, `DXVA`, and
`MediaFoundation` over `umd/`, `src/`, `kernel-wddm/`, and `packaging/`
returns **zero** hits for those patterns (re-run at base; the §2
node-type names do not match them). `get_caps`
answers only THREADING/SHADER/3DPIPELINESUPPORT
(`umd/nvdriver-umd/src/adapter.rs:81-87`), and the INF points
`UserModeDriverName` at the stock UMD (`packaging/inf/nvdriver_wddm.inf:156`).
Two consequences follow. First, on any system where the stock UMD is
present, *stock* code would answer video-profile queries and then
drive escapes/contexts our KMD does not implement for video — today
that fails closed only by accident (foreign escapes return
`STATUS_NOT_SUPPORTED`, `kernel-wddm/src/dxgk.rs:6798`). Second, until
our own UMD grows video device functions, the only honest D3D11 video
answers are "no profiles" / unsupported, per §9 rule 4.

**[A]** Profile advertisement rule for this surface (to be encoded in
the §10-S3 pure caps model, not in ad-hoc UMD match arms): a decoder
GUID may be enumerated only when *all* of the following hold for the
probed adapter — (i) the generation row supports the codec
(`docs/VIDEO_ENGINE_MODEL.md:30-42`); (ii) `GET_ENGINES_V2` reports the
instance present; (iii) the runtime `NVDEC_GET_CAPS` table (once its
bit semantics are pinned, §8) confirms the profile family; (iv)
`class_id(arch, Decode, instance)` is `Some`; and (v) the UMD
create/decode path for that GUID is implemented and host-tested. The
first GUID to target is the H.264 VLD no-FGT mode
(`DXVA2_ModeH264_E` on the DXVA2 page above; the D3D11 profile constant
name must be pinned from the public `d3d11.h` documentation before
coding — this spec deliberately does not guess the GUID bytes).

## 4. D3D12 video wiring

**[A]** D3D12 video splits caps from submission: capabilities are
queried feature-by-feature (`D3D12_FEATURE_VIDEO` values for decode
profile/format/range/bit-depth and the encode codec/rate-control/
frame-size-limit families; motion-estimation capability is reported
as a precision field (`MaxMotionEstimationPrecision`) inside the
encoder-support structs in the encoding spec, not as a separate
`D3D12_FEATURE_VIDEO` value),
and work is submitted on dedicated command queues
(`D3D12_COMMAND_LIST_TYPE_VIDEO_DECODE`, `..._VIDEO_PROCESS`,
`..._VIDEO_ENCODE`). The overview and migration guidance are at
<https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview>
and <https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-migration>;
the encoder-codec feature (`D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC`)
is described in the public DirectX spec at
<https://microsoft.github.io/DirectX-Specs/d3d/D3D12_Video_Encoding_H264_HEVC.html>.

**[A]** Repo state at base: there is no D3D12 UMD in this tree (the UMD
advertises D3D11.0/10.1/10.0 DDIs only,
`umd/nvdriver-umd/src/adapter.rs:50-54`), so D3D12 video is *gated on a
future D3D12 UMD*, not a video-only increment. When that UMD exists,
the video design should reuse, not duplicate, the §3 caps model: the
same per-adapter decision (generation row ∩ `GET_ENGINES_V2` ∩
`GET_CAPS` ∩ `class_id == Some`) feeds both the D3D11 GUID list and
the D3D12 feature structs, with the D3D12 encoder query additionally
restricted to generations whose encode row and class are both proven.
D3D12 encode also gives OFA its only *public-API-adjacent* role:
hardware motion estimation is an encode input feature, consumed inside
the encoder session, not a standalone app-facing caps surface
(OPEN Q4).

## 5. Media Foundation encode path

**[A]** Decode via MF needs no new deliverable: the inbox decoder MFT
is D3D-aware (contract in §1), so it binds to our D3D11 video device
the moment §3 works, and falls back to software decoding when the
runtime reports no decoder — that fallback is inbox behaviour, not
something this repo controls or should fake.

**[A]** Encode via MF needs a *hardware encoder MFT*: a user-mode DLL
registering an `IMFTransform` that accepts D3D11 surfaces
(`MF_SA_D3D11_AWARE` + `MFT_MESSAGE_SET_D3D_MANAGER` flow, same public
page as §1) and drives NVENC through the UMD/KMD path. This repo ships
no MFT, no MFT registration, and (per the grep in §3) no media code at
all. Shipping one is a product decision with its own signing/packaging
surface (OPEN Q5), distinct from the kernel work. The alternative
public encode path is D3D12 Video Encode (§4), which needs no MFT but
does need the future D3D12 UMD. Recommendation [A]: sequence D3D12
Video Encode evaluation *before* committing to an MF encode MFT, and
advertise neither until its §9 gate is met. Note also the non-Windows-
API encode routes that already exist in-repo conceptually — RM-level
NVENC sessions via escapes for our own UMD/private clients — are
internal plumbing (§6), not an MF substitute, and must not be
documented as app-facing encode support.

## 6. KMD escapes vs UMD: the kernel seat

**[A]** Public contract: `D3DKMTEscape` carries a vendor-defined
`pPrivateDriverData` buffer to the KMD (`D3DKMT_ESCAPE_DRIVERPRIVATE`),
dxgkrnl delivers it as `DXGKARG_ESCAPE`
(<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_escape>),
and the buffer is untrusted input that the KMD must validate before
use
(<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/validating-private-data-sent-from-user-mode-to-kernel-mode>).
Microsoft's own guidance is to expect malformed sizes, counts, and
pointers. That is already this repo's discipline: the escape handler
(`kernel-wddm/src/dxgk.rs:6711-6799`) validates the UMD-private NVDU/
NVSA/NVSB envelopes fail-closed before any state change
(seat at `kernel-wddm/src/dxgk.rs:6745-6773`, handler
entry checks at `kernel-wddm/src/dxgk.rs:6716-6723`), answers foreign
escapes with a defined `STATUS_NOT_SUPPORTED`
(`kernel-wddm/src/dxgk.rs:6798`), and only then dispatches
NVIDIA-signature packets to `dispatch_escape`
(`src/nvidia/src/rmapi/mod.rs:2148-2155`). Video work rides this escape
path **plus** the allocation/context private-data seats of §3 — the
validating-private-data contract covers all three, and an escape-only
design would miss where decoder buffers and contexts are actually
created: new versioned, checksummed UMD-private envelopes (same
pattern as `UmdDevicePrivate.engine_type` at
`docs/UMD_KMD_SUBMIT_ABI.md:74`, whose `2`=VideoDecode / `3`=VideoEncode
values already match §2), validated before the pure caps/session model
is consulted. IRQL: caps queries and session create/destroy are
PASSIVE_LEVEL work (allocation, control round-trips); nothing in the
video path may block, allocate paged pool, or touch pageable state at
raised IRQL — the same constraint the roadmap records for this model
(`docs/WIRING_ROADMAP.md:76`).

**[A]** Caps truth stays kernel-side. The runtime codec/feature source
is the open RM controls `NV0080_CTRL_CMD_NVENC_GET_CAPS` (`0x801b01`,
6-byte table, V2 `0x801b02`) and `NV0080_CTRL_CMD_NVDEC_GET_CAPS`
(`0x801c01`, 8-byte table, V2 `0x801c02`), mirrored at
`src/nvidia/src/gpu/video_engine_model.rs:89-100`. Two routing facts
matter. First, the **V1** IDs of both controls are listed in
`POINTER_CONTROLS` (`src/nvidia/src/gpu/gsp_pointer_controls.rs:131`
for NVENC `0x0080_1b01`, `:139` for BSP/NVDEC `0x0080_1c01`). The list's
rationale — "controls that stock CPU-RM never sends flat to GSP-RM"
(`src/nvidia/src/gpu/gsp_pointer_controls.rs:128-129`) — is an
**unsourced in-tree assertion**, repeated here only as a hypothesis to
pin, not as established fact. The **V2** IDs (`0x801b02`/`0x801c02`,
`src/nvidia/src/gpu/video_engine_model.rs:96,99`) are *not* in the
list, and their forwarding status is unpinned; V2 must not be assumed
to share V1's routing. Until the handling is pinned from open sources,
forwarding either verbatim down the GSP-RM control path is unjustified;
they are answered on the CPU-RM side from probed engine state (the
`GET_ENGINES_V2` handler above) plus the generation matrix. Second,
controls demonstrably reach the session layer through the general
`dispatch_escape` path (call sites `kernel-wddm/src/dxgk.rs:7045` and
`:7103`, definition `src/nvidia/src/rmapi/mod.rs:2148-2155`) — the
`RM_CONTROL_INLINE` PASSIVE_LEVEL pre-handling at
`kernel-wddm/src/dxgk.rs:6800-6804` is only the pointer-bearing
`GR_GET_INFO` special case and does not by itself prove general
forwarding. But dispatching a *user-supplied* NVENC/NVDEC caps
control as if it were a query result would invert the trust direction:
the KMD issues these controls itself; the UMD receives the *answer*
through its own caps envelope. Context creation already accepts any
known node ordinal (`lookup_ampere_node(...).is_some()` is only logged
at `kernel-wddm/src/dxgk.rs:5911-5924`); a video context must instead
be refused unless the §3 gate for that engine kind holds.

**[A]** Pre-GSP architectures (Maxwell..Turing,
[`PRE_GSP_EXEC_MODEL.md`](PRE_GSP_EXEC_MODEL.md)) have no GSP-RM control
transport: the model there is a zero-I/O bring-up planner producing
INST_MEM/RAMFC/runlist register writes
(`docs/PRE_GSP_EXEC_MODEL.md:14-18`), with live channel submission
explicitly UNVERIFIED (`docs/PRE_GSP_EXEC_MODEL.md:24-28`). So for
Maxwell..Turing the caps source cannot be a GSP-RM control round-trip;
it must be composed from (a) the probed `BootId`/chip identity, (b) the
generation matrix, and (c) whatever BAR0/Falcon readout the pre-GSP
bring-up establishes — currently none. That is OPEN Q3, and it is why
§7 ranks Maxwell..Turing exposure below the GSP-RM generations even
where their codec rows are complete.

## 7. What the pure models already decide vs what is missing

**[A]** Decided (host-tested, `[V]` per `docs/VIDEO_ENGINE_MODEL.md:82-84`):

- Engine ordinals per family, including the non-contiguous NVENC3
  (`0x3f`) and OFA1 (`0x3e`) mappings
  (`src/nvidia/src/gpu/video_engine_model.rs:45-87`).
- Generation capability matrix Maxwell1..Blackwell2, Rubin zeroed
  (`src/nvidia/src/gpu/video_engine_model.rs:224-299`); per-arch codec
  masks.
- Session allocator semantics: fixed 64-slot table, monotonic IDs,
  in-order completion, busy-destroy refusal, stale-ID rejection
  (`src/nvidia/src/gpu/video_engine_model.rs:395-457` and the
  submit/complete/destroy methods that follow).
- Unlock-parity *internal* policy: encode ceiling
  `NVENC_SESSIONS_UNLIMITED = 0xFFFF`
  (`src/nvidia/src/gpu/video_engine_model.rs:105`,
  `src/nvidia/src/gpu/video_engine_model.rs:305-314`). This is model
  policy, explicitly not a live RM measurement
  (`docs/CONTROL_PANEL_SPEC.md:249` records the same caveat).
- WDDM codes 2/3 for decode/encode and `None` for OFA
  (`src/nvidia/src/gpu/video_engine_model.rs:149-155`).
- Class IDs where open headers pin them, `None` where they do not
  (`src/nvidia/src/gpu/video_engine_model.rs:320-353`).

**[A]** Missing (each item blocks a specific §9 gate):

- `GET_CAPS` table bit semantics for both NVENC (6 B) and NVDEC (8 B):
  the open headers define command IDs and sizes only, so no
  bit-to-codec/profile mapping can be encoded yet
  (`docs/VIDEO_ENGINE_MODEL.md:71-80`, UNVERIFIED list).
- Falcon method encodings for session submission (method offsets,
  semaphore payloads): `submit` currently models sequencing only
  (`docs/VIDEO_ENGINE_MODEL.md:79`).
- Pascal NVDEC class ID and all Blackwell encoder / Blackwell2 / Rubin
  class IDs (`src/nvidia/src/gpu/video_engine_model.rs:332-343` return
  `None`); Maxwell encoder `0xb0b7` rests on the repo Falcon port, not
  an open header (`docs/VIDEO_ENGINE_MODEL.md:76`).
- Per-SKU instance discovery wiring into nodes (§2, last paragraph):
  the decoder exists; no KMD seat consumes it to build node rows.
- Engine-ID space reconciliation for `GET_ENGINES_V2` (§2): the
  handler's reply IDs (`src/nvidia/src/rmapi/controls.rs:520-521`) and
  the `NV2080_ENGINE_TYPE_*` constants
  (`src/nvidia/src/gpu/video_engine_model.rs:45-49`,
  `src/nvidia/src/gpu/channel_alloc_model.rs:95-96`) disagree; which
  space the reply carries must be pinned before S2 intersects it with
  the model matrix.
- Any UMD video DDI, MF encode MFT, or D3D12 UMD (§§3-5).
- Video-node power/TDR/reset semantics beyond the self-bit mask
  (`src/nvidia/src/gpu/submit_model.rs:1744-1750`); a hung NVDEC wedges
  its decode session, and no reset/restart design for video nodes
  exists yet (folds into OPEN Q6).

## 8. Per-architecture exposure matrix (Maxwell..Blackwell)

**[A]** The matrix below restates the model matrix
(`docs/VIDEO_ENGINE_MODEL.md:30-42`) with the Windows-exposure deltas
this spec adds. "May advertise" means *after* the §9 gate for that cell
is met and proven; today the honest advertisement for every row is
"nothing" (§3). Rubin stays zeroed: no generation data is established
(`docs/VIDEO_ENGINE_MODEL.md:44`).

| Arch | Enc | Dec | OFA | Enc codecs | Dec codecs | Class gaps blocking exposure |
|---|---|---|---|---|---|---|
| Maxwell1 | 1 | 1 | 0 | H.264 | H.264 | Enc class `0xb0b7` repo-port only |
| Maxwell2 | 1 | 1 | 0 | H.264 | H.264/HEVC/VP9 | Enc class `0xb0b7` repo-port only |
| Pascal | 1 | 1 | 0 | H.264/HEVC | H.264/HEVC/VP9 | **Dec class UNVERIFIED** |
| Volta | 1 | 1 | 0 | H.264/HEVC | H.264/HEVC/VP9 | — |
| Turing | 1 | 1 | 1 | H.264/HEVC/VP9 | H.264/HEVC/VP9 | Pre-GSP caps transport (Q3) |
| Ampere | 2 | 1 | 1 | H.264/HEVC/AV1/VP9 | H.264/HEVC/AV1/VP9 | Host SKU is the bring-up target; node table exists (§2) |
| Hopper | 1 | 1 | 1 | H.264/HEVC/VP9 | H.264/HEVC/AV1/VP9 | — |
| Ada | 2 | 1 | 1 | H.264/HEVC/AV1/VP9 | H.264/HEVC/AV1/VP9 | — |
| Blackwell1 | 1 | 1 | 1 | H.264/HEVC/AV1/VP9 | H.264/HEVC/AV1/VP9 | **Enc class UNVERIFIED** |
| Blackwell2 | 2 | 1 | 1 | H.264/HEVC/AV1/VP9 | H.264/HEVC/AV1/VP9 | **All classes UNVERIFIED** |
| Rubin | 0 | 0 | 0 | — | — | No data; advertise nothing |

**[A]** Codec-row caveats that the matrix inherits and the wiring must
not paper over: AV1/VP9 *decode* GUIDs are not on the public DXVA2 page
in §1, so their D3D11 profile constants need a public-source pin before
any enumeration (OPEN Q7); VP9 *encode* on Ampere/Ada appears in the
model row (`docs/VIDEO_ENGINE_MODEL.md:37-39`) but no public D3D12
encoder-codec value for VP9 was verified in the sources read here, so
the D3D12 encoder query must answer "unsupported" for VP9 until pinned.
Generation rows are maxima: a single-NVENC Ampere SKU must advertise
one encode node/session space, from `GET_ENGINES_V2`, not two
(`docs/VIDEO_ENGINE_MODEL.md:78`).

## 9. Honest caps rules (normative for any future implementation)

1. **Advertise nothing until proven, per cell.** A profile GUID,
   feature-struct bit, node row, or session ceiling may be exposed
   only when every conjunct in §3's rule holds for that exact
   (arch, instance, codec/profile) cell. "The generation has AV1" is
   never sufficient.
2. **One source of truth for enumeration.** Node count in
   `DXGK_DRIVERCAPS`, node rows from `DxgkDdiGetNodeMetadata`, and
   profile lists must all be derived from the same per-adapter
   decision value (generation ∩ `GET_ENGINES_V2` ∩ `GET_CAPS` ∩
   `class_id`). The §2 defects (count 6 vs 8 rows) are the cautionary
   example.
3. **Internal policy is not an advertisement.** The unlock-parity
   ceiling `0xFFFF` (`src/nvidia/src/gpu/video_engine_model.rs:105`)
   governs the internal allocator only. No public surface may promise
   `0xFFFF` concurrent sessions; any advertised ceiling is the proven
   implemented bound (currently: none, because no session path is
   reachable from a Windows video API).
4. **Fail closed with the surface's own error.** Unsupported profile:
   do not list it (D3D11/DXVA2 enumeration), `E_INVALIDARG`/
   `DXGI_ERROR_UNSUPPORTED` on create (D3D11 UMD), a **successful**
   `CheckFeatureSupport` returning `IsSupported = FALSE` (D3D12: the
   encoding spec's codec query is the out-parameter struct
   `D3D12_FEATURE_DATA_VIDEO_ENCODER_CODEC { NodeIndex, Codec,
   IsSupported }`, DirectX encoding spec §3.1.3 — an unsupported codec
   is a successful query with `IsSupported=FALSE`, never a failing
   query with a zeroed struct; query failure is reserved for
   malformed or unknown feature enums), `MF_E_UNSUPPORTED_D3D_TYPE`
   on incompatible MF media types (MF), `STATUS_NOT_SUPPORTED` on
   unhandled escapes and `STATUS_INVALID_PARAMETER` on malformed
   envelopes (KMD). Never `S_OK`/`STATUS_SUCCESS` with zeroed caps.
5. **Never relabel.** An engine whose type has no verified code is not
   enumerated (or enumerated as `OTHER` with its mandatory name per
   §2), never silently mapped to a neighbour type. The OFA-as-Compute
   fallback (`src/nvidia/src/rmapi/mod.rs:1843`) is the anti-pattern.
6. **Caps answers are kernel-issued, never user-supplied.** The UMD
   may *request* caps through its validated envelope; it may not
   assert them. Any envelope field claiming a codec/profile the KMD
   decision does not confirm is an invalid-envelope reject (§6).
7. **SKU beats generation.** Instance counts, and therefore node rows
   and session spaces, come from runtime discovery (§2). A generation
   maximum in `caps_for` is an upper bound for validation, never an
   advertisement.

## 10. Ranked implementation steps, each with its offline proof

**[A]** Ranked by "unblocks the most honesty per unit risk". Every
step is host-testable offline; `[VM]`/`[H]` confirmation is a later,
separately approved stage and is *not* claimed by any step here.

- **S1. Fix node-enumeration honesty (§2 defects 1-2).** Remove the
  Compute default arm for unlisted ordinals (reject instead, as
  out-of-range already is), stop enumerating node 7 until OPEN Q1 is
  ruled, and derive `NbAsymetricProcessingNodes` from the same table
  the metadata handler serves. *Offline proof:* host tests pinning
  `encode_node_metadata_payload` failure for OFA, `fill_node_metadata`
  rejection for ordinals >= row count, and count == enumerable rows
  for every arch table; existing `submit_model` tests updated, not
  weakened.
- **S2. Pure caps-decision model.** *Precondition (V1):* reconcile the
  `GET_ENGINES_V2` engine-ID space first — pin against
  `ctrl2080gpu.h:766-769` which numbering the reply list carries and
  fix `src/nvidia/src/rmapi/controls.rs:520-521` or the consumers so
  exactly one space survives; S2 does not start until the reply list
  (`decode_subdevice_engines_v2_reply`,
  `src/nvidia/src/gpu/channel_alloc_model.rs:2611-2632`: count at
  `+0x00` plus `u32` entries, **not** a bitmask) can be intersected
  with the model matrix in one space. New pure function
  `(caps_for(arch), engines_v2_list, get_caps_bytes, class_id) ->
  AdvertisedVideoCaps { decode_profiles, encode_profiles, nodes }`
  returning empty whenever any input is missing/unpinned. Until the
  `GET_CAPS` bit semantics are pinned (§7), the model treats the
  tables as opaque presence-unknown and advertises only from
  generation ∩ engine-list ∩ class, with the bit check as an explicit
  `UnverifiedBits` deny. *Offline proof:* property tests — advertised
  ⊆ model row; empty when `class_id` is `None`, when the instance is
  absent from the engine list, when arch is Rubin; determinism.
- **S3. KMD caps/session seats (escapes + allocation/context).**
  Versioned UMD-private envelopes (NVDU-pattern, §6) for "query video
  caps" and "create/destroy video session" on the escape path, **and**
  the matching private-data validation on the allocation/context seats
  (§3: `CalcPrivateVideoDecoderSize` family in the UMD,
  `kernel-wddm/src/dxgk.rs:4432` allocation handler with envelope check
  at `:4463-4466`, context private data at `:5890-5931`) so decoder
  buffers and contexts cannot be created for unadvertised profiles.
  All seats validated fail-closed, mapping `VideoSessionTable`
  allocate/submit/complete onto the answering path with the §3 gate
  enforced in the KMD, not trusted from the UMD. *Offline proof:*
  envelope fuzz + validator tests mirroring the existing
  `umd_private` suite; session-lifecycle tests against `SimGpu` fakes.
- **S4. UMD D3D11 video skeleton, honest-empty.** Add the video
  device function table with `CreateVideoDecoder` etc. returning
  `DXGI_ERROR_UNSUPPORTED`, and profile enumeration returning count 0,
  behind the S2 decision (which currently decides empty). *Offline
  proof:* UMD slot-table tests (cf. `docs/UMD_SLOT_AUDIT.md`) asserting
  no profile GUID is ever returned while S2 is empty.
- **S5. First real profile: H.264 VLD decode (Ampere-class GSP-RM
  SKUs).** Flip exactly one cell of S2 (H.264 decode, instance 0,
  classes pinned) once Falcon method encodings are pinned from open
  headers; wire UMD create -> KMD session -> engine submission.
  *Offline proof:* golden method-stream bytes, session lifecycle,
  in-order completion under the fake-GPU oracle. Hardware proof is a
  separate `[VM]` stage.
- **S6. MF decode confirmation.** No code: verify the inbox D3D-aware
  decoder MFT binds to S5 and falls back cleanly for unlisted
  profiles. *Offline proof:* none possible host-side beyond S4/S5
  contracts; recorded as a `[VM]` checklist item for the bring-up
  stage, not a code step.
- **S7. Additional decode profiles/codecs** (HEVC Main/Main10 first —
  GUIDs are on the public DXVA2 page in §1 — then AV1/VP9 once OPEN
  Q7 is pinned). Each is one S2 cell flip plus UMD config handling.
  *Offline proof:* per-profile config/DPB sizing tests.
- **S8. Encode: evaluate D3D12 Video Encode before an MF encode MFT.**
  D3D12 encode needs the future D3D12 UMD (§4); an MF encode MFT is a
  separate user-mode deliverable (§5). Whichever is chosen, the first
  advertised encode codec is H.264, gated by the §3 rule with
  `class_id(Encode)` required — which today excludes Blackwell1
  (§8). *Offline proof:* encoder-codec query answers
  `IsSupported=FALSE` for every codec until the chosen surface exists
  (§9 rule 4).
- **S9. OFA internal-only.** OFA is used, if at all, as an internal
  motion-estimation resource of encode sessions (and the D3D12 encode
  motion-estimation features, §4). It gets no node row, no profile, and
  no caps bit unless OPEN Q4 produces a public-contract consumer.
  *Offline proof:* session tests asserting OFA allocation requires an
  owning encode session (model already requires `codec: None` for OFA,
  `src/nvidia/src/gpu/video_engine_model.rs:424-428`).

## 11. OPEN questions

- **Q1 (node naming/OFA type).** Pin `DXGK_ENGINE_TYPE` numerics
  against the exact target WDK `d3dkmdt.h`; rule whether
  `FriendlyName` stays populated for non-`OTHER` nodes (deviation from
  Microsoft's "should be empty" guidance, §2 defect 3) and whether OFA
  is enumerated as `OTHER`+name or not enumerated. Needs a `[VM]`
  acceptance check of dxgkrnl behaviour for `OTHER` nodes.
- **Q2 (Copy/Compute numerics).** Reconcile repo Copy=5/Compute=7
  (`src/nvidia/src/rmapi/mod.rs:1835`) with the public Microsoft enum
  order (COPY=6 by position, no COMPUTE member,
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-dxgk_engine_type>).
  Non-video, but it touches the same encoder S1 edits, so it must be
  settled by header pin, not by guessing either way.
- **Q3 (pre-GSP caps/submission transport).** For Maxwell..Turing, what
  is the caps source and the submission transport without GSP-RM
  (§6)? Options to evaluate from open sources only: BAR0 register
  readout in the pre-GSP planner
  (`docs/PRE_GSP_EXEC_MODEL.md:14-18`), or CPU-RM-style control
  handling over the pre-GSP channel. Until answered, Maxwell..Turing
  rows advertise nothing.
- **Q4 (OFA public consumer).** Is there any public Windows contract
  under which optical flow is directly cappable, or is it only ever an
  internal encode resource (§4, S9)? No such consumer was found in the
  public sources read for this spec; the burden of proof is on
  proposing one.
- **Q5 (MF encode MFT).** Ship a hardware encoder MFT, or wait for
  D3D12 Video Encode (S8)? Includes registration/discoverability
  mechanics, which this spec has not verified from public sources and
  must not guess.
- **Q6 (video-node reset/TDR/power).** Reset semantics for a wedged
  NVDEC/NVENC node: does dependent-node masking stay self-bit only
  (`src/nvidia/src/gpu/submit_model.rs:1744-1750`), and how do video
  sessions drain on power state change? No design exists yet.
- **Q7 (AV1/VP9 profile constants).** Pin D3D11/DXVA2 AV1 and VP9
  decoder profile GUIDs and any D3D12 VP9 encoder-codec value from
  public Microsoft sources before S7/S8 touch those codecs (§8
  caveats). This spec verified only the H.264/HEVC GUID names on the
  fetched DXVA2 page.
- **Q8 (`GET_CAPS` bit semantics).** The 6-byte NVENC and 8-byte NVDEC
  tables need a clean-room pinning (open-source REA or runtime capture
  on hardware the owner controls) before S2 can use the bit check;
  until then it stays an explicit deny (§7).

## 12. References

**[A]** Public Microsoft / DirectX sources actually read for this spec:

- DXGK_ENGINE_TYPE enum and selection rules:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-dxgk_engine_type>
- DXGK_NODEMETADATA and FriendlyName contract:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata>
- DXGK_GPUENGINETOPOLOGY / NbAsymetricProcessingNodes:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpuenginetopology>
- DXGKARG_ESCAPE (pPrivateDriverData):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_escape>
- Validating private data sent from user mode to kernel mode:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/validating-private-data-sent-from-user-mode-to-kernel-mode>
- ID3D11VideoDevice:
  <https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nn-d3d11-id3d11videodevice>
- D3D11_VIDEO_DECODER_DESC:
  <https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_video_decoder_desc>
- D3D11 video playback improvements / DDI list:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/d3d11-video-playback-improvements>
- DXVA2 decoder device GUIDs:
  <https://learn.microsoft.com/en-us/windows/win32/api/dxva2api/nf-dxva2api-idirectxvideodecoderservice-getdecoderdeviceguids>
- Direct3D 12 Video Overview:
  <https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-overview>
- Migrating to Direct3D 12 video:
  <https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-12-video-migration>
- D3D12 Video Encoding H264/HEVC (DirectX spec):
  <https://microsoft.github.io/DirectX-Specs/d3d/D3D12_Video_Encoding_H264_HEVC.html>
- Direct3D-aware MFTs:
  <https://learn.microsoft.com/en-us/windows/win32/medfound/direct3d-aware-mfts>
- Supporting Direct3D 11 video decoding in Media Foundation:
  <https://docs.microsoft.com/en-us/windows/win32/medfound/supporting-direct3d-11-video-decoding-in-media-foundation>

**[A]** Repo provenance is cited inline at every claim (§0-§11); the
load-bearing ones are `docs/VIDEO_ENGINE_MODEL.md`,
`docs/PRE_GSP_EXEC_MODEL.md`, `src/nvidia/src/gpu/video_engine_model.rs`,
`src/nvidia/src/gpu/submit_model.rs`, `src/nvidia/src/rmapi/mod.rs`,
`src/nvidia/src/gpu/gsp_pointer_controls.rs`, `kernel-wddm/src/dxgk.rs`,
and `umd/nvdriver-umd/src/adapter.rs`, all at base `53cb4966`.




