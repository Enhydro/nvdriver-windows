# MPO3 / HDR / VRR kernel wiring spec [A]

**[A]** Offline design spec only. No code change in this document's commit, no VM run, no
GPU touch, no Windows acceptance claimed. Base: `main` `53cb4966cf569c9173dca5abbd30985dfa64c406`
("docs: G5-7 design rulings … [A]"). Roadmap rank **28** (`mpo_model`, UNWIRED) in
[`docs/WIRING_ROADMAP.md`](WIRING_ROADMAP.md); prerequisites rank **21** (`evo_window`, window
planes) and rank **6** (present/flip path). Companion decisions:
[`docs/MPO_MODEL.md`](MPO_MODEL.md), [`docs/COLOR_CURSOR_MODEL.md`](COLOR_CURSOR_MODEL.md).

Evidence tags: **[A]** static analysis of this repo at `53cb4966` plus public Microsoft Learn
WDK pages fetched 2026-12-14; **[D]** documented Microsoft contract; **[V]** offline host test
(only where a test already exists). Clean-room: public WDK documentation and open sources in
this repo only. No proprietary binary, decompiled output, or stock-driver artefact was read.

## 1. Current behaviour on `53cb4966` (re-grepped file:line) [A]

| Surface | Slot / registration | Handler body today | Verdict |
| --- | --- | --- | --- |
| `DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3` (MPO3 setter) | Slot `+0x348` typed at [`kernel-wddm/src/dxgk.rs:1112`](../kernel-wddm/src/dxgk.rs#L1112); registered at `dxgk.rs:1458` | Header-only arg struct at `dxgk.rs:580` (`vid_pn_source_id`, `input_flags`, `output_flags`, `plane_count` — 4×`u32`, explicitly a "header subset"). Handler at `dxgk.rs:3074`: `plane_count != 1` → `STATUS_INVALID_PARAMETER` (`dxgk.rs:3100`); `plane_count == 1` → `flip_primary(source, segment=2, address=0, plane_count, bar0)` at `dxgk.rs:3103`, then a present-gate consult that only logs (`dxgk.rs:3112`). Plane array, post-composition, `Duration`, `TargetFlipTime`, `pHDRMetaData` are **never read**. | Honest bound, synthetic payload |
| `DxgkDdiCheckMultiPlaneOverlaySupport3` | Slot `+0x340` is inside the reserved pair at `dxgk.rs:1110` (`_reserved_338_348`); slots `+0x2b0` (v1) at `dxgk.rs:1073` and `+0x2f8` (v2) at `dxgk.rs:1099` are also reserved. **Never registered** in `init_in_place` (`dxgk.rs:1376` ff.). | No handler exists. | Absent — see §4 |
| `DxgkDdiSetTargetGamma` | Slot `+0x3c0` at `dxgk.rs:1145`, offset-asserted at `dxgk.rs:1322`, registered at `dxgk.rs:1468` | No-op SUCCESS at `dxgk.rs:8002` (`_adapter`, `_args` unused). | Benign-lying SUCCESS, dormant (§4) |
| `DxgkDdiSetTargetAdjustedColorimetry` | Slot `+0x3d8` at `dxgk.rs:1153`, registered at `dxgk.rs:1472`; local signature is `(Pvoid, u32, Pvoid)` at `dxgk.rs:1154` | No-op SUCCESS at `dxgk.rs:8020`; the colorimetry argument is never read. | Benign-lying SUCCESS; ABI suspect (§3.4) |
| `DxgkDdiSetVidPnSourceColorSpace` | **No such slot, handler, or symbol anywhere in the tree** (grep, `53cb4966`). Public search 2026-12-14 found no Microsoft Learn DDI page for this name **[A]**. | — | Do not invent a slot; see §3.5 and OQ-1 |
| Base `DxgkDdiSetVidPnSourceAddress` (context for the flip path) | Slot `+0x140`; handler `dxgk_ddi_set_vid_pn_source_address` in `dxgk.rs` (flag refusal at `dxgk.rs:2912` region, `flip_primary` with the real `primary_segment`/`primary_address`, then `present_gate.consult_kick`) | Records metadata via `DisplayEngine::flip_primary` ([`src/nvidia/src/gpu/display/mod.rs:219`](../src/nvidia/src/gpu/display/mod.rs#L219)): stores segment/address/`mpo_planes`, bumps `flip_count`, and calls the VRR release **only if** `h.vrr.enabled` (`mod.rs:236`). Programs no scanout register itself. | Metadata-only; rank-6 seat owns the latch |

`flip_primary` is the shared sink for both setters. It takes planes as a bare `u32` count and
stores `planes.max(1)` (`mod.rs:234`). There is no per-plane state, no allocation handle, no
rectangle, format, rotation, blend, colour-space, or HDR field anywhere on the KMD path today.

### Query-side caps today [A]

- `DXGK_DRIVERCAPS` baseline ([`src/nvidia/src/rmapi/mod.rs:1862`](../src/nvidia/src/rmapi/mod.rs#L1862),
  `fill_driver_caps_baseline`): the buffer is zero-filled first, then only selected fields are
  written (incl. `WDDMVersion = 0x2600` at `+0x150`, `FlipCaps = 0x2` at `+0x03c`,
  `MaxQueuedFlipOnVSync = 1`). Every MPO/gamma/HDR/VRR-adjacent field therefore reads **zero**:
  `GammaRampCaps`/`ColorTransformCaps` union, `SupportMultiPlaneOverlay`, `MaxOverlayPlanes`,
  `SupportMultiPlaneOverlayImmediateFlip`, `MaxQueuedMultiPlaneOverlayFlipVSync`,
  `SupportDirectFlip`. `SupportNonVGA`/`SupportSurpriseRemoval` are the only booleans set.
- `DXGKQAITYPE_DisplayDriverCapsExt` (`dxgk.rs:4082`): writes a single zeroed `u32`, SUCCESS.
- `DXGKQAITYPE_QueryColorimetryOverrides` (`dxgk.rs:4091`): zero-fills the output with the
  comment "Zeroed DXGK_COLORIMETRY signals no EDID colorimetry overrides" — the documented
  all-zero-or-all-filled rule **[D]** (§3.4), so this is honest today.
- `QueryVidPnHWCapability` path (`dxgk.rs:7684`): logs `present_model::query_hw_caps()` =
  `max_planes: 1, supports_overlay: false, supports_mpo3: false, max_queued_flips: 1`
  ([`src/nvidia/src/gpu/display/present_model.rs:185`](../src/nvidia/src/gpu/display/present_model.rs#L185)).
  This is the KMD's own honest statement that MPO3 is **not** supported.

## 2. What the pure models already decide [A]

### 2.1 `mpo_model` — the validation policy the KMD must reuse

[`src/nvidia/src/gpu/display/mpo_model.rs`](../src/nvidia/src/gpu/display/mpo_model.rs)
(`#![no_std]`, `#![forbid(unsafe_code)]`; decision record in
[`docs/MPO_MODEL.md`](MPO_MODEL.md)):

- `check_mpo3_support(planes, timing, caps)` at `mpo_model.rs:226`: nonempty list, model bound
  `MAX_MPO_PLANES = 4` (`mpo_model.rs:7`) **and** `caps.max_planes`, exactly one primary,
  per-plane format/rotation masks (`mpo_model.rs:162`), source-rect bounds against mode
  dimensions, scale ratios, destination clipping (fully-clipped → reject; **no** proportional
  source crop and **no** NV12/P010 chroma-alignment check — explicitly deferred, MPO_MODEL.md:41),
  z-order uniqueness, overlap only if `caps.allow_ordered_overlap`, and an aggregate scanout
  bandwidth screen (clipped pixels × refresh × logical bpp; compression/tiling/link overhead
  **not** modelled, MPO_MODEL.md:51).
- `validate_colorimetry` at `mpo_model.rs:448`: SDR EOTF rejects HDR metadata; PQ/HLG requires
  `caps.hdr_supported`, BT.2020, a 10-bit/float/P010 format, and metadata that passes basic
  consistency (nonzero mastering/content maxima, min < max, frame-average ≤ content max);
  SDR white level must be nonzero and ≤ `caps.max_sdr_white_level_nits`.
- `validate_target_adjusted_colorimetry` at `mpo_model.rs:490`: bits-per-component ∈ {8,10,12,16}
  plus the same colour rules. **These are logical policy values, not WDK constants**; the
  540 Hz VRR ceiling (`mpo_model.rs:115`) and millihertz `VrrRange` (`mpo_model.rs:106`) are
  likewise model policy, not hardware limits (MPO_MODEL.md:73).
- `build_mpo_flip_plan` (`mpo_model.rs:592`), classifying via `classify_transition`
  (`mpo_model.rs:558`): a timing, colourimetry, or VRR-enable change
  classifies as `ModesetRequired` and rejects immediate flips for that transition. The KMD flip
  path must honour this classification — a modeset-classified MPO/HDR/VRR change must **fail the
  flip**, never be silently applied as a seamless flip.
- Cursor boundary (MPO_MODEL.md:26): `PlaneKind::Cursor` is a logical classification only. The
  hardware cursor is a per-head cursor channel planned in `color_cursor_model`; MPO plane checks
  must not be applied to cursor surfaces and cursor plans must not be encoded as window flips.

### 2.2 `color_cursor_model` — gamma/CSC/cursor decisions the KMD must reuse

[`docs/COLOR_CURSOR_MODEL.md`](COLOR_CURSOR_MODEL.md) (model:
`src/nvidia/src/gpu/display/color_cursor_model.rs`):

- 1D LUT descriptors are interleaved 16-bit ramps validated for channel count (1..=4), entry
  bounds (2..=1024), exact fit, and per-channel monotonicity; HW surface packing is
  `{R,G,B,Unused}` u16 quads, 1025 entries + 4-entry VSS header per stage, UNORM16/FP16/
  UNORM14_WAR_813188 formats with the exact conversion `((v >> 2) & ~7) + 0x6000`.
- CSC is a fixed-point 3×4 planner (S5.16 coefficients, `[Cr,Y,Cb,1]` column order resolved
  from open OGM headers); RGB input is always identity; coefficients outside
  `[-0x200000, 0x1FFFFF]` reject.
- **Kernel-use constraint:** the sRGB builder uses SSE2 f32 arithmetic, so LUT builds belong at
  `PASSIVE_LEVEL` with extended processor state saved, or precomputed offline — UNVERIFIED on
  hardware (COLOR_CURSOR_MODEL.md:11). This directly constrains `SetTargetGamma` wiring (§5).
- Fail-closed cursor rule: do not encode/show/move the cursor via the EVO hotspot method until
  point semantics are established by permitted open evidence. The same fail-closed shape is
  required for MPO/HDR/VRR (§5).

### 2.3 VRR head state — exists in the core, never enabled by the KMD [A]

[`src/nvidia/src/gpu/display/vrr_gsync.rs`](../src/nvidia/src/gpu/display/vrr_gsync.rs):
`VrrHeadState::configure(min_hz, max_hz, …)` at `vrr_gsync.rs:40` (rejects 0, inverted, and
>540 Hz; sets `enabled = true`) and `release_frame` at `vrr_gsync.rs:56`, which writes the
`NV_PDISP_RG_VRR_RELEASE_BASE` (`0x00616340`) trigger bit per head. The only caller in the tree
is `flip_primary` (`mod.rs:236`, gated on `vrr.enabled`) and one core unit test
(`mod.rs:382`). **No KMD path calls `configure`.** There is no VRR capability advertisement, no
sink-derived VRR range (EDID CTA-VRR / DPCD Adaptive-Sync), and no flip-timing consumer.
`gate5_rm_sequence_model.rs:917` carries a `bVrrState` byte in an offline RM packet layout —
planning data only, not a live programming path.

## 3. Public WDK contracts [D]

All pages accessed 2026-12-14. Paraphrases are [D]; anything not on these pages is marked OPEN.

### 3.1 `DxgkDdiCheckMultiPlaneOverlaySupport3` — PASSIVE, advisory

[DXGKDDI_CHECKMULTIPLANEOVERLAYSUPPORT3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_checkmultiplaneoverlaysupport3):
called by dxgkrnl (WDDM 2.1+) to determine whether a specific overlay configuration is
supported; "must be implemented by WDDM 2.1 and later version drivers that support multi-plane
overlays"; **always called at PASSIVE_LEVEL**; returns `STATUS_SUCCESS`; the driver reports
support in the argument struct and "should not raise or lower the available bandwidth in
anticipation to this configuration getting set".

[DXGKARG_CHECKMULTIPLANEOVERLAYSUPPORT3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_checkmultiplaneoverlaysupport3):
`PlaneCount`, `ppPlanes` (array of pointers to
[DXGK_MULTIPLANE_OVERLAY_PLANE_WITH_SOURCE2](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_multiplane_overlay_plane_with_source2)
= `hAllocation`, `VidPnSourceId`, `LayerIndex`, `PlaneAttributes`),
`PostCompositionCount`/`ppPostComposition`, out-field `Supported` (BOOL), `ReturnInfo`.

[DXGK_MULTIPLANE_OVERLAY_ATTRIBUTES3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_multiplane_overlay_attributes3)
(WDDM 2.3+, Windows 10 1803): `Flags, SrcRect, DstRect, ClipRect, Rotation, Blend,
ColorSpaceType (D3DDDI_COLOR_SPACE_TYPE), StretchQuality, SDRWhiteLevel (nits; 0 = default
80 nits for SDR, always 0 for HDR), DirtyRectCnt, pDirtyRects`. WDDM 2.3 drivers **need to
check `SDRWhiteLevel`** in this callback and return unsupported if hardware cannot adjust SDR
brightness; the boost scaling must occur in linear space **[D]**.

### 3.2 `DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3` — interrupt-level, RETRY to PASSIVE

[DXGKDDI_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvidpnsourceaddresswithmultiplaneoverlay3):
"typically called at interrupt level"; returns `STATUS_SUCCESS`,
`STATUS_INVALID_PARAMETER` ("in the hardware flip queue model, the driver was unable to process
a flip request"), or `STATUS_RETRY` (pending flips, or the driver needs a PASSIVE_LEVEL recall;
then it must also set `OutputFlags.PrePresentNeeded`). Even at PASSIVE_LEVEL the call blocks the
main GPU scheduler thread — time-intensive work must be queued, not done inline **[D]**.

[DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_setvidpnsourceaddresswithmultiplaneoverlay3):
`VidPnSourceId, InputFlags, OutputFlags, PlaneCount, ppPlanes (**DXGK_MULTIPLANE_OVERLAY_PLANE3),
pPostComposition, Duration (100-ns units between this flip and the next vblank; 0 = default mode
rate), pHDRMetaData (DXGK_HDR_METADATA*; NULL = no new metadata), TargetFlipTime (QPC; hardware
flip queue)`. The local 4×`u32` header (`dxgk.rs:580`) covers only the first four members; every
later member is beyond the modelled prefix and **must not be read** until the layout is measured
against the target WDK headers (size/offset asserts, as done for the slot table at `dxgk.rs:1182`).

[DXGK_HDR_METADATA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_hdr_metadata):
`Type (D3DDDI_HDR_METADATA_TYPE), Size, pMetaData (VOID*)` — a typed, sized blob. The blob's
per-type layout is a separate structure; no field semantics are asserted in this spec (OQ-5).

[MPO Support](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/multiplane-overlay-support)
and [Hardware Flip Queue](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/hardware-flip-queue):
MPO since WDDM 1.3; the hardware-flip-queue extension (WDDM 3.0, `TargetFlipTime` /
`HwFlipQueueDrainNeeded` output flags, `STATUS_RETRY` on pending flips) is a later addition —
claiming it requires implementing the queue drain contract, not just accepting the field (OQ-7).

Two consequences the same page states, which bound every rejection prescribed below **[D]**:
(1) `Duration` is the **general** flip-timing member — it takes effect when the flip is
displayed and specifies the new desired refresh behaviour for the output; the page maps
ordinary present intervals to `Duration`/`TargetFlipTime` combinations for fixed-refresh
flips as well. It is **not** a VRR-only signal, and no cited page gives it VRR semantics
(§3.6). (2) In the hardware-flip-queue model, `STATUS_INVALID_PARAMETER` from this DDI means
the driver could not process the flip, and the OS responds with a kernel-debugger break +
bugcheck (development/prerelease settings) or a live kernel dump followed by TDR (retail).
Prescribing `INVALID_PARAMETER` for unsupported setter fields is therefore safe **only while
the hardware flip queue is not enabled** (`MaxHwQueuedFlips` in `DXGK_DRIVERCAPS` stays 0);
that precondition is stated in §4 and must be re-checked before any C3/C8 return change.

### 3.3 `DxgkDdiSetTargetGamma` — PASSIVE, caps-gated by the OS

[DXGKDDI_SETTARGETGAMMA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_settargetgamma):
sets the gamma LUT on the path identified by target id; equivalent to the gamma-ramp field of
`UpdateActiveVidPnPresentPath` in earlier WDDM; **always PASSIVE_LEVEL**, supporting code should
be made pageable; "WDDM 2.2 has cap bits for each type of supported gamma ramp so unsupported
types will be skipped by the OS. Therefore, if the type is supported there should be no reason
to fail the call other than unavoidable failures like monitor unplug" **[D]**.
[DXGKARG_SETTARGETGAMMA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_settargetgamma):
`TargetId`, `GammaRamp` (a `D3DKMDT_GAMMA_RAMP`: type + ramp buffer). The caps side has two
distinct surfaces: the `GammaRampCaps`/`ColorTransformCaps` **union inside**
[DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)
(verified: the union has exactly those two arms), and — separately —
[DXGK_TARGET_GAMMA_CAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_target_gamma_caps),
a standalone structure (Windows 10 1903+) returned for
`DXGKQAITYPE_QUERYTARGETGAMMACAPS` (**31**) per
[DXGK_QUERYADAPTERINFOTYPE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype).
`DXGK_TARGET_GAMMA_CAPS` is **not** a DriverCaps union arm. (The local
`QueryAdapterInfoType` enum in `src/common/abi/src/wddm.rs` currently stops at 29 —
`WddmDeviceCaps` — so query 31 is unmodelled; see OQ-13.)
which also carries `SupportMultiPlaneOverlay`, `MaxOverlayPlanes`,
`SupportMultiPlaneOverlayImmediateFlip`, `MaxQueuedMultiPlaneOverlayFlipVSync`,
`SupportDirectFlip`, `CursorScaledWithMultiPlaneOverlayPlane0`, and the `MiscCaps` bitfield.

### 3.4 `DxgkDdiSetTargetAdjustedColorimetry` — PASSIVE, OS-selected values, "should never fail"

[DXGKDDI_SETTARGETADJUSTEDCOLORIMETRY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_settargetadjustedcolorimetry):
reports the colourimetry the OS selected for a target after processing the descriptor, driver
overrides, and OS overrides. Syntax takes **`DXGK_COLORIMETRY` by value** as the third parameter.
Returns `STATUS_SUCCESS` **only if it has updated its colourimetry values based on the
supplied data**; on driver failure "the OS will revert to standard SDR values … (709
primaries, 2.2 gamma, 8-bit per component) but it will not call the driver as this should
never fail. Instead, the driver should also update its internal representation … to be
standard SDR." (The v1 page prints "8-nit"; the v2 page prints "8-bit" — the v1 spelling is
an MS-page typo, recorded here once.) Recording substituted SDR values while returning
SUCCESS therefore misreports that the supplied values were applied: the documented shape is
**failure return + internal SDR mirror** (§4, §7-C4). Typically called once after the overrides query
and before activation; late changes must be applied to the pipeline "within two frames" (glitching
the output is acceptable). **Always PASSIVE_LEVEL**, pageable where possible **[D]**.

[DXGK_COLORIMETRY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_colorimetry):
`RedPoint/GreenPoint/BluePoint/WhitePoint` (10-bit values, 0 = no override),
`MinLuminance/MaxLuminance/MaxFullFrameLuminance` (1/10 000 nit; Max=0 means no override;
Min valid only if Max≠0; FullFrame=0 invalid when Max≠0), `FormatBitDepths`,
`StandardColorimetryFlags`. Query rule: either **all fields filled or the buffer left zeroed**;
capability fields are zeroed in the Set call. A newer
[DXGKDDI_SETTARGETADJUSTEDCOLORIMETRY2](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_settargetadjustedcolorimetry2)
(`DXGKARG_SETTARGETADJUSTEDCOLORIMETRY2` = `DXGK_COLORIMETRY` + `SdrWhiteLevel`) "replaces"
the first **[D]** — which slot the target OS uses is OQ-3.

**ABI suspect [A]:** the local slot type at `dxgk.rs:1154` is
`fn(Pvoid, u32, Pvoid) -> NtStatusRaw` (pointer), while the public prototype passes the struct
**by value**. On x64 a small struct may be passed in registers, so pointer-vs-value is not a
cosmetic difference. No commit may touch this handler's argument until the target-kit
`dispmprt.h` prototype is measured (OQ-2). The same caution applies to every MPO3 argument
layout in §3.1–3.2.

### 3.5 Output colour space / HDR metadata — there is no separate "SetVidPnSourceColorSpace" DDI [A]

No public DDI page for `DxgkDdiSetVidPnSourceColorSpace` was found (search 2026-12-14), and no
slot exists in the local table. Colour/HDR selection reaches a WDDM KMD through the documented
carriers instead **[D]**:

1. per-plane `ColorSpaceType` (`D3DDDI_COLOR_SPACE_TYPE`) + `SDRWhiteLevel` in
   `DXGK_MULTIPLANE_OVERLAY_ATTRIBUTES3` (Check3 and the MPO3 setter's plane array);
2. `pHDRMetaData` (`DXGK_HDR_METADATA*`) on the MPO3 setter argument;
3. `DxgkDdiSetTargetAdjustedColorimetry{,2}` (target colourimetry after OS override resolution);
4. `DXGK_SET_TIMING_PATH_INFO.OutputColorSpace` (`D3DDDI_COLOR_SPACE_TYPE`, e.g. the HDR10
   `RGB_FULL_G2084_NONE_P2020` value) delivered via `DxgkDdiSetTimingsFromVidPn` — the slot
   before gamma at `dxgk.rs:1142`, already registered at `dxgk.rs:1467`;
5. `DXGKQUERYCOLORIMETRYOVERRIDES` query (driver → OS overrides), already answered zeroed.

Wiring must use these carriers. Inventing a "source colour space" DDI or slot is forbidden by
this spec (OQ-1 asks the KMD lead to confirm against the target `dispmprt.h`).

### 3.6 VRR — no DriverCaps VRR bit; range comes from the sink, timing from the flip

Microsoft's VRR surface for drivers is the OS-level feature (Windows 10 1903+, WDDM 2.6+ driver,
G-SYNC/FreeSync/Adaptive-Sync monitor; [OS Variable Refresh Rate](https://devblogs.microsoft.com/directx/os-variable-refresh-rate/),
[WDDM 2.6 VRR HLK test](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/3a6aac93-619b-4d57-b695-b9b97c1b35b0)).
No VRR boolean exists in `DXGK_DRIVERCAPS` **[D]** (§3.3 lists the full struct): the driver must
not invent a caps bit. The wire-relevant inputs are (a) the sink's advertised range
(EDID/CTA-VRR block, DisplayPort DPCD Adaptive-Sync fields — parsed in-repo by the EDID/DP
models, values UNVERIFIED per sink until read) and (b) the modeset timing itself
(`SetTimingsFromVidPn` / `CommitVidPn`). The model-side clamp is
`VrrRange::clamp_frame_time_us` (`mpo_model.rs:123`); the head-side release is
`VrrHeadState::release_frame` (`vrr_gsync.rs:56`). Neither is wired.

**`Duration` is not a VRR input [D].** The MPO3 setter's `Duration` member (§3.2) is the
general flip-timing field: the interval from this flip to the next vblank in 100-ns units,
0 meaning the default mode rate, used by the OS for ordinary fixed-refresh flips too
(present intervals are mapped to `Duration`/`TargetFlipTime` combinations; §3.2). No cited
page assigns it VRR semantics, and the OS-VRR blog defines no KMD `Duration` contract.
A nonzero `Duration` is therefore **not** evidence of VRR intent, must not be blanket-
rejected as such, and today is simply never read by the handler (§1) on accepted
single-plane flips. Any future timing consumer of `Duration` belongs to the rank-6 flip
seat; the VRR clamp applies only when a sink-derived range exists **and** VRR is enabled
(OQ-10, §7-C7).

## 4. Caps that must not overclaim [A] — the honesty contract

Rule: **unsupported must be reported as unsupported through the documented carrier, never as
SUCCESS-with-no-effect and never by advertising a capability the hardware path cannot honour.**
Concretely, until the §7 commits land:

| Claim surface | Required value today | Why |
| --- | --- | --- |
| `DXGK_DRIVERCAPS.SupportMultiPlaneOverlay`, `.MaxOverlayPlanes`, `.SupportMultiPlaneOverlayImmediateFlip`, `.MaxQueuedMultiPlaneOverlayFlipVSync` | 0 (already zero via `fill_driver_caps_baseline`) | No multi-plane programming exists; Check3 is unregistered |
| `DXGK_DRIVERCAPS.GammaRampCaps` / `ColorTransformCaps` union (zero); `DXGK_TARGET_GAMMA_CAPS` query 31 (unmodelled locally, never answered with claims) | 0 / absent (already) | OS then skips unsupported gamma types **[D]** (§3.3) — this is what makes the dormant SUCCESS no-op at `dxgk.rs:8002` unreachable-by-caps. The two surfaces are distinct (§3.3); neither may claim a gamma type until §7-C9 |
| `DisplayDriverCapsExt` | 0 (already, `dxgk.rs:4082`) | No extended display caps are implemented |
| `QueryColorimetryOverrides` | all-zero (already, `dxgk.rs:4091`) | The documented "no overrides" form **[D]** (§3.4); partial fill would be validated and could fail the query |
| `present_model::query_hw_caps()` | `max_planes=1, supports_mpo3=false` (already, `present_model.rs:185`) | KMD-internal truth (_QueryVidPnHWCapability_ log at `dxgk.rs:7684`) |
| `FlipCaps` | `FlipOnVSyncMmIo` only (kept per the repo-record VM #153 claim in the base comment at `rmapi/mod.rs:1877` — a repo record **not re-verified by this `[A]` spec**) | Load-bearing for adapter start per that record; **must not** gain `FlipImmediateMmIo` while MPO immediate flip is unimplemented (documented carrier: `SupportMultiPlaneOverlayImmediateFlip` stays 0) |
| CheckMPO3 `Supported` out-field | FALSE for every configuration until §7-C8 | "Should not raise or lower bandwidth in anticipation" **[D]** — no probing side-effects |
| MPO3 setter with `plane_count != 1`, or `pHDRMetaData != NULL`, or `TargetFlipTime != 0` | `STATUS_INVALID_PARAMETER` (or documented `STATUS_RETRY`+`PrePresentNeeded` for the PASSIVE-recall case) **only while the hardware flip queue is not enabled** (`MaxHwQueuedFlips` stays 0) — in the flip-queue model this return can bugcheck/LKD+TDR **[D]** (§3.2) | Accepting and ignoring `pHDRMetaData` would silently drop HDR intent. **`Duration` is deliberately excluded**: it is general flip timing sent for ordinary flips (§3.6), and today accepted single-plane flips carry it unread; rejecting nonzero values would change accepted behaviour for a routine field (behaviour-change risk recorded in OQ-10) |
| Gamma / adjusted-colourimetry handlers | SUCCESS only for input actually recorded (§7-C4/C5); otherwise the documented failure path | `SetTargetAdjustedColorimetry` failure → OS reverts to SDR and the driver must mirror SDR internally **[D]**; a SUCCESS that records nothing breaks that contract |

Two pre-existing deviations this spec records but does not fix:

- **D-1 [A]:** `dxgk.rs:8020`/`dxgk.rs:8002` return SUCCESS with no effect. Dormant only because
  caps are zero; if any future caps change claims gamma types or colourimetry formats, these
  handlers become live lies. §7-C1 pins the caps-zero invariant with a test so the dormancy
  cannot rot silently.
- **D-2 [A]:** the MPO3 setter consults `present_gate` **after** `flip_primary` has mutated
  metadata (`dxgk.rs:3103` then `dxgk.rs:3112`), i.e. the deny-by-default gate cannot prevent
  the (metadata) mutation — it only logs. Any future programming seat must consult **before**
  mutation (§5). The base setter has the same shape; rank-6 owns fixing both.

## 5. IRQL, gating, and rollback design [A]/[D]

**IRQL split (documented):**

- PASSIVE_LEVEL: CheckMPO3 **[D]**, `SetTargetGamma` **[D]**,
  `SetTargetAdjustedColorimetry` **[D]**. All validation that needs the full `mpo_model` /
  `color_cursor_model` (including any f32 LUT build, COLOR_CURSOR_MODEL.md:11) happens here,
  pageable where the handlers allow.
- Interrupt level: MPO3 setter "typically called at interrupt level" **[D]**; base
  `SetVidPnSourceAddress` at DIRQL when `FlipOnVSyncMmIo` is advertised **[D]** (§1). At this
  level the handler may only: null/bound-check the header prefix, run the already-validated
  plan, consult the gate (plain-memory decision), and record. No allocation, no RPC, no LUT
  build, no `mpo_model` re-validation with heap/stride surprises ("heap-free" is satisfied by
  the model, but the *parse* of `ppPlanes` pointers is PASSIVE work — see RETRY below).
- `STATUS_RETRY` + `PrePresentNeeded` is the documented escape when PASSIVE work is genuinely
  needed before programming **[D]**. A RETRY return must have mutated **nothing**.

**Deny-by-default:** programming (window planes, gamma LUT upload, CSC writes, HDR output,
VRR release enable) requires an `Allow` from the existing gate machinery
(`present_gate::consult_kick` at `kernel-wddm/src/dxgk/kmdod/present_gate.rs:109` / `hw_gate` Gate6 stages)
**consulted before mutation**, with the deny decision logged change-only (the `GateKick` /
`KdFlipFl` pattern at `dxgk.rs:3061`). On deny: return the documented failure for that DDI and
change no state. Silent SUCCESS on deny is forbidden — that is exactly deviation D-1's shape.

**Rollback / atomicity:**

1. Validate completely (model + caps + sink range) before any state write. `check_mpo3_support`
   and `validate_colorimetry` are pure and already have this shape.
2. A `ModesetRequired` classification (`classify_transition`, `mpo_model.rs:558`:
   timing/colour/VRR change) rejects the flip outright; it is never downgraded to a partial flip.
3. The single-plane legacy path stays byte-identical until rank 6 + rank 21 land: MPO3 with
   `plane_count == 1` and no HDR extras keeps today's metadata behaviour (including carrying
   an unread nonzero `Duration`, §3.6), so rollback of any MPO commit is "return to
   plane-count==1 acceptance" with no persistent state to undo.
4. Colourimetry record-then-apply: on `SetTargetAdjustedColorimetry`, first record the new
   internal representation (or the SDR fallback on failure **[D]**), then apply to the pipeline
   within the documented two-frame window via the rank-6 modeset/flip seat — never half-apply
   one field (primaries without luminance, white level without EOTF).
5. No klog records in hot paths beyond the existing bounded/change-only pattern
   (`docs/KLOG_BUDGET.md`); new counters must be change-only or capped.

## 6. Prerequisites

| Rank | Item | Blocks | State at `53cb4966` [A] |
| --- | --- | --- | --- |
| 21 | `evo_window` window-plane packet encoding for the kick window stage; needs rank 14 (Window channel) | Any real multi-plane programming (§7-C8) | UNWIRED (WIRING_ROADMAP rank 21). [`evo_window.rs`](../src/nvidia/src/gpu/display/evo_window.rs) encodes XRGB8888 packets only, allocates/submits nothing |
| 6 | Present/flip path: hardware-sourced vblank latch, flip-chain submit/retire (`flip_chain_model`, `vblank_chain`) | MPO3 flip programming, general flip timing (`Duration`, §3.6), two-frame colourimetry application | PARTIAL (caps only, WIRING_ROADMAP rank 6); base setter records metadata, no hardware latch on the full-WDDM path (see `docs/ACTIVATION_FAILURE_AUDIT.md` R1) |
| 14 | Window channel allocation (EVO channel model) | Rank 21 packets reaching hardware | `evo_channel_model` exists in core; KMD allocation seat is gate-5 work |
| — | Measured target-WDK layouts (`dispmprt.h`/`d3dkmddi.h` size+offset asserts) for `DXGKARG_CHECKMULTIPLANEOVERLAYSUPPORT3`, `…WITHMULTIPLANEOVERLAY3`, plane structs, `DXGK_COLORIMETRY`, `DXGKARG_SETTARGETGAMMA` | §7-C2 onward (any argument read beyond the 4×`u32` header) | Slot table measured to WDDM 3.3 (`dxgk.rs:1182`); argument structs are not |
| — | Sink VRR/HDR facts (EDID CTA-VRR/HDR-static-metadata blocks, DPCD Adaptive-Sync) | Populating `MpoCaps.vrr` / `hdr_supported` from evidence instead of `None`/`false` | EDID parser exists (`docs/EDID_PARSER.md`); no KMD consumption on this path |

Nothing in §7-C1…C7 requires rank 21 or rank 6. §7-C8 is the first commit that does.

## 7. Ranked smallest honest wiring commits [A]

Each commit is independently landable, offline-provable, and leaves the driver **more** honest
than before it. No commit below programs hardware beyond what its prerequisite ranks provide.

- **C1 — Pin the caps-zero invariant (test-only).** Host test asserting
  `fill_driver_caps_baseline` leaves every §4 field zero, `DisplayDriverCapsExt` writes 0, and
  `query_hw_caps()` stays `(1, false)`. *Proof:* `cargo test -p nv-win-core rmapi` caps tests +
  `present_model` tests green; fails loudly if a future caps edit overclaims. Fixes the
  silent-rot mode of deviation D-1 without changing behaviour.
- **C2 — Register CheckMPO3 as deny-all.** Measure the §3.1 layouts against the target WDK
  headers (asserts beside the slot table), type the `+0x340` slot, register a PASSIVE handler
  that writes `Supported = FALSE` (and zeroed `ReturnInfo`) for every input, including
  malformed ones. No `mpo_model` call needed yet — there is nothing to support. *Proof:*
  layout asserts compile; host harness feeds fabricated arg blocks (null `ppPlanes`, huge
  `PlaneCount`, overlapping planes) and asserts FALSE + no read past measured bounds.
- **C3 — Harden the MPO3 setter.** After measuring the §3.2 layout: reject
  `pHDRMetaData != NULL`, `TargetFlipTime != 0`, or `pPostComposition != NULL`
  with `STATUS_INVALID_PARAMETER` until their commits land — **only while the hardware flip
  queue is not enabled** (`MaxHwQueuedFlips` stays 0; §3.2/§4 flip-queue consequence);
  keep `plane_count != 1` refusal; consult the gate **before** `flip_primary` (fixes D-2's
  ordering for this handler); keep the synthetic segment/address behaviour for the accepted
  single-plane case unchanged. **`Duration` is not rejected** (§3.6): nonzero values arrive
  on ordinary flips and are accepted today; leave them unread (or record-only) exactly as
  today until the rank-6 timing seat consumes them — blanket rejection would be a behaviour
  change on a routine field (OQ-10). *Proof:* host harness over the decision table
  (each reject field × plane counts 0/1/2/4, plus nonzero-`Duration` accept cases) + core tests.
- **C4 — `SetTargetAdjustedColorimetry` record-and-validate (SDR-only).** Resolve OQ-2/OQ-3
  (by-value vs pointer; v1 vs v2 slot) by measurement first. Decode into a typed record, run
  `validate_target_adjusted_colorimetry` with `hdr_supported = false` caps. Return semantics
  follow the DDI page exactly **[D]** (§3.4): `STATUS_SUCCESS` **only** when the supplied
  values were actually recorded into the internal representation. Anything HDR-shaped or
  otherwise unrecordable takes the documented failure path: **return failure** (exact
  `NTSTATUS` per the target-kit return table — measure it, do not invent it; the OS then
  reverts to standard SDR and does not recall) **plus** mirror standard SDR internally and
  log change-only. Returning SUCCESS for a substituted SDR record would tell the OS the
  supplied HDR values were applied — the §4 table already forbids this; C4 must not
  contradict it. Until the two-frame pipeline application exists (rank 6), the record (or
  the SDR mirror) is the deliverable; no register writes. *Proof:* `mpo_model` tests (SDR
  accept→SUCCESS, HDR→failure+SDR-mirror, bad white level, bad bit depth) + KMD decode unit
  tests on fabricated structs asserting the return/record pairing.
- **C5 — `SetTargetGamma` honest refusal.** Parse only the measured
  `DXGKARG_SETTARGETGAMMA` header (target id + ramp type/count); validate ramp shape with
  `color_cursor_model` validators; return `STATUS_NOT_SUPPORTED` for every type while caps
  claim none — replacing today's unconditional SUCCESS. (If the KMD lead rules SUCCESS-with-
  record is safer for adapter start, record the ramp descriptor and return SUCCESS **without**
  claiming programming occurred — decision OQ-4; either way the no-read/no-record shape ends.)
  *Proof:* harness over ramp types (identity/sRGB/custom/unknown) × counts (0/2/1024/1025);
  `color_cursor_model` tests unchanged.
- **C6 — HDR metadata intake on the MPO3 setter.** Accept `pHDRMetaData` only to **validate
  and record**: decode `DXGK_HDR_METADATA` header (type + size bounds), then the typed blob
  per measured layout (OQ-5), run `validate_colorimetry` with `hdr_supported = false` → today
  every HDR plane still rejects at the setter per C3's rule, but the validator path is proven
  offline `[V]` (tests cited below). Flipping `hdr_supported` waits for C8 + sink facts (§6). *Proof:* `mpo_model`
  HDR tests (metadata consistency matrix at
  `src/nvidia/src/gpu/display/mpo_model/tests.rs:248` ff.) + blob-size fuzz
  (truncated/oversized `Size` rejects without reads past the buffer).
- **C7 — Flip-timing (`Duration`) handling; VRR clamp only under VRR (no enable).**
  `Duration` is general flip timing, **not** a VRR signal (§3.6): C3 leaves nonzero values
  accepted and unread, exactly as today. This commit adds only the overflow-safe 100-ns→µs
  conversion and records the value for the rank-6 flip seat; it does not reject, clamp, or
  reinterpret it as VRR. The `VrrRange::clamp_frame_time_us` check applies **only** when a
  sink-derived range exists **and** VRR is enabled for the target (neither holds today) —
  a nonzero `Duration` alone never triggers it. Do **not** call
  `VrrHeadState::configure` from any DDI. *Proof:* `mpo_model` VRR tests
  (`src/nvidia/src/gpu/display/mpo_model/tests.rs:375` bounds/clamp) + Duration edge harness
  (0, 1, max, overflow-safe conversion; nonzero accepted with no VRR side-effect).
- **C8 — First real multi-plane allowlist (needs ranks 21 + 6 + 14).** Derive `MpoCaps` from
  measured implemented planes/formats/rotations/scale limits/bandwidth (MPO_MODEL.md:85 —
  never from model bounds). CheckMPO3 runs `check_mpo3_support` at PASSIVE and fills
  `Supported` + per-plane `ReturnInfo`. The setter consults the gate, re-validates the exact
  plane set, programs window planes via `evo_window` packets through the rank-6 flip chain,
  and completes only on the hardware vblank latch. `SDRWhiteLevel` handling per §3.1 [D]
  (reject in Check3 if unadjustable; linear-space boost). *Proof:* `check_mpo3_support` core
  tests + golden-word diff of window packets vs the kick stream (rank-21 proof shape) +
  fused host harness simulating Check→Set→vblank. Still no `[VM]`/`[H]` claim.
- **C9 — Gamma LUT upload (needs C5 + rank 6 modeset seat).** At PASSIVE, build/pack ramps
  with `color_cursor_model` (precomputed or extended-state-saved per §2.2), upload through the
  gate-5/6 display executor, and only then set the matching `GammaRampCaps` bits — caps last,
  never first. *Proof:* HW-packing tests (`pack_lut_hw_entries`, UNORM14 conversion) +
  caps-bitflip test from C1 updated in the same commit.
- **C10 — HDR output + VRR enable (needs C6 + C8 + sink facts).** Programme output colour
  space (`SetTimingsFromVidPn` path, §3.5-4) and HDR InfoFrame/metadata from the recorded
  blob; enable `VrrHeadState` from the sink-derived range and honour `Duration` in the flip
  chain. Each sub-feature flips its own caps field in its own commit. *Proof:* per-feature
  core tests + EDID/DPCD decode tests pinning the exact sink fields used; no live claim.

## 8. OPEN questions (never guess answers in code) [A]

- **OQ-1** Does the target WDK (`dispmprt.h`, kit used for the slot table at `dxgk.rs:1182`)
  define any `…SetVidPnSourceColorSpace…` DDI/slot? Public search found none (§3.5). Confirm
  by header grep before C4; if absent, close as "carriers per §3.5 only".
- **OQ-2** `DXGK_COLORIMETRY` by value vs pointer for
  `DxgkDdiSetTargetAdjustedColorimetry` on x64 in the target kit (public prototype: by value,
  §3.4; local slot: pointer, `dxgk.rs:1154`). Measure the exact prototype; the handler must not
  read the argument until resolved.
- **OQ-3** Which colourimetry DDI does the OS actually call for this adapter — v1
  (`SetTargetAdjustedColorimetry`, `DXGK_COLORIMETRY`) or v2 (`…2`,
  `DXGKARG_SETTARGETADJUSTEDCOLORIMETRY2` with `SdrWhiteLevel`)? Both slots' presence in the
  WDDM 3.3 table must be mapped before C4.
- **OQ-4** For C5: is `STATUS_NOT_SUPPORTED` safe for an OS that (caps permitting) should never
  call `SetTargetGamma` with an unsupported type **[D]**, or does adapter-start safety require
  record-and-SUCCESS? Needs a KMD-lead ruling; the current unconditional SUCCESS is not an
  acceptable end state either way.
- **OQ-5** `DXGK_HDR_METADATA` blob layouts per `D3DDDI_HDR_METADATA_TYPE` (HDR10 static
  mastering/CEA-861 values, HDR10+ dynamic, …): which types will be accepted, what `Size`
  bound validates the blob, and how the model fields (`mpo_model.rs:70`) map field-by-field?
  Requires the target headers; do not infer from the model struct.
- **OQ-6** Annex: `DXGK_MULTIPLANE_OVERLAY_PLANE3` field layout in the target kit (vs the
  Check-side `…_WITH_SOURCE2`/`PlaneAttributes3` in §3.1), incl. allocation handle, z-order/
  layer index, per-plane fault/blend flags, and how `LayerIndex` maps to `mpo_model` z-order
  uniqueness. Source-rectangle-vs-allocation-dims validation (model uses mode dims as a
  conservative bound, MPO_MODEL.md:44) needs the allocation-size source.
- **OQ-7** Scope of the hardware flip queue: is `TargetFlipTime != 0` ever expected from this
  OS build, and does answering `STATUS_RETRY` for pending flips require the WDDM 3.0 queue
  contract (drain flags, `MaxHwQueuedFlips` caps)? Until decided, C3 rejects nonzero.
- **OQ-8** `ReturnInfo` contents for CheckMPO3 rejections (which plane, which attribute) —
  the per-plane support-return structure must be measured; C2 writes FALSE with zeroed info,
  C8 must populate it from `MpoError` mapping. The `MpoError`→return-info mapping is UNVERIFIED.
- **OQ-9** Post-composition (`pPostComposition`): supported transforms, and does a non-NULL
  pointer on an otherwise single-plane flip mean "reject" (C3) or "ignore"? Public page says
  NULL = no transforms **[D]**; semantics of non-NULL for a non-MPO driver are OPEN.
- **OQ-10** Flip timing and VRR sink truth (promoted — `Duration` semantics were mis-framed
  in the first revision of this spec): (a) `Duration` is general flip timing sent for ordinary
  fixed-refresh flips (§3.6) — what values does the OS actually send on accepted single-plane
  flips today, and does the rank-6 flip chain need them recorded (C7) before it can honour
  present intervals? Rejecting nonzero `Duration` is a known behaviour-change risk until
  this is answered. (b) Which exact EDID/CTA or DPCD fields (and revisions) source
  `VrrRange`, and does the OS VRR toggle (WDDM 2.6+, §3.6) affect flip timing independently
  of the MPO3 setter? The VRR clamp must key on sink range + enablement, never on
  `Duration` alone.
- **OQ-11** Cursor interaction caps: `CursorScaledWithMultiPlaneOverlayPlane0` and
  `CursorDoesNotSupportXorBlendWithMultiPlaneOverlay` stay 0 until C8 measures cursor-under-
  overlay behaviour (cursor model fail-closed rule, COLOR_CURSOR_MODEL.md:39). Confirm no
  other surface reads these bits today.
- **OQ-12** `SDRWhiteLevel` on the **setter** plane (not just Check3): if Check3 accepts a
  white level the setter then receives changed, is that `INVALID_PARAMETER`, RETRY, or ignored?
  The attributes page ties the check to Check3 only **[D]**; setter behaviour is OPEN.
- **OQ-13** Gamma-caps surfaces and versioning: `DXGK_TARGET_GAMMA_CAPS` is **not** a
  DriverCaps union arm (§3.3) — it is returned for `DXGKQAITYPE_QUERYTARGETGAMMACAPS` (31),
  a query type the local `QueryAdapterInfoType` enum does not yet model (stops at 29). Which
  WDDMVersion gates query 31 (and `DisplayDriverCapsExt`), and does the installed `0x2600`
  version expose either? Caps writes must match the version actually reported
  (`rmapi/mod.rs:1862`); model query 31 only with measured layout + version gating.

## Sources [A]

Repo (at `53cb4966`): `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/gpu/display/mpo_model.rs`,
`src/nvidia/src/gpu/display/vrr_gsync.rs`, `src/nvidia/src/gpu/display/present_model.rs`,
`src/nvidia/src/gpu/display/mod.rs`, `src/nvidia/src/rmapi/mod.rs`,
[`docs/MPO_MODEL.md`](MPO_MODEL.md), [`docs/COLOR_CURSOR_MODEL.md`](COLOR_CURSOR_MODEL.md),
[`docs/WIRING_ROADMAP.md`](WIRING_ROADMAP.md), [`docs/ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md),
[`docs/KLOG_BUDGET.md`](KLOG_BUDGET.md), [`docs/EDID_PARSER.md`](EDID_PARSER.md).

Public Microsoft Learn (fetched 2026-12-14):
[CheckMultiPlaneOverlaySupport3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_checkmultiplaneoverlaysupport3) ·
[DXGKARG_CHECKMULTIPLANEOVERLAYSUPPORT3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_checkmultiplaneoverlaysupport3) ·
[PLANE_WITH_SOURCE2](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_multiplane_overlay_plane_with_source2) ·
[ATTRIBUTES3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_multiplane_overlay_attributes3) ·
[SetVidPnSourceAddressWithMultiPlaneOverlay3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvidpnsourceaddresswithmultiplaneoverlay3) ·
[DXGKARG_…_WITHMULTIPLANEOVERLAY3](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_setvidpnsourceaddresswithmultiplaneoverlay3) ·
[DXGK_HDR_METADATA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_hdr_metadata) ·
[SetTargetGamma](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_settargetgamma) ·
[DXGKARG_SETTARGETGAMMA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_settargetgamma) ·
[DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps) ·
[DXGK_TARGET_GAMMA_CAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_target_gamma_caps) ·
[DXGK_QUERYADAPTERINFOTYPE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype) ·
[SetTargetAdjustedColorimetry](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_settargetadjustedcolorimetry) ·
[SetTargetAdjustedColorimetry2](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_settargetadjustedcolorimetry2) ·
[DXGK_COLORIMETRY](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_colorimetry) ·
[SetVidPnSourceAddress](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvidpnsourceaddress) ·
[MPO Support](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/multiplane-overlay-support) ·
[Hardware Flip Queue](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/hardware-flip-queue) ·
[OS Variable Refresh Rate](https://devblogs.microsoft.com/directx/os-variable-refresh-rate/)
