# MPO3, colorimetry, HDR, and VRR model [A]

This document describes the offline policy model in `src/nvidia/src/gpu/display/mpo_model.rs`.
It does not claim that the adapter currently supports multiple hardware planes, HDR, or VRR. It
does not encode WDK wire structures, D3DDDIFORMAT values, or NTSTATUS values. The KMD must translate
typed inputs/results through WDK layouts measured for its target kit.

## Contract boundary [A]

Microsoft WDK public contract names relevant to the integration are:

- `DXGKDDI_CHECKMULTIPLANEOVERLAYSUPPORT3` / `CheckMultiPlaneOverlaySupport3` and its
  `DXGKARG_CHECKMULTIPLANEOVERLAYSUPPORT3` arguments.
- `DXGK_MULTIPLANE_OVERLAY_PLANE` and the multipane overlay plane update structures.
- `DXGKDDI_SETVIDPNSOURCEADDRESS` and `DXGKARG_SETVIDPNSOURCEADDRESS` for source-address flips.
- `DXGK_MULTIPLANE_OVERLAY_POST_COMPOSITION` and dirty-rectangle data for overlay updates.
- `DXGK_COLORSPACE_TYPE` and `DXGK_HDR_METADATA` for color/HDR data, plus the
  `SetTargetAdjustedColorimetry` contract. The exact DDI symbol, argument type, and version-specific
  association are **UNVERIFIED** here and must be matched to the selected WDK headers.
- `DXGKARG_SETVIDPNSOURCEADDRESS` flip flags and the WDK MPO3 flip synchronization contract.

Those names identify the public integration surface; no binary layout is asserted here. Numeric
`D3DDDIFORMAT`, color-space, EOTF, rotation/scaling, flip-flag, and NTSTATUS mappings are
**UNVERIFIED** by this model and intentionally absent. The enums in Rust are logical names only.

**[A]** Cursor-plane boundary (T-e): `PlaneKind::Cursor` in `mpo_model` is a logical plane
classification only — the hardware cursor is a per-head cursor channel, not an MPO window
plane, and its planning (sizes 64/128/256, formats, pitch, hotspot positioning, clipping)
lives in `color_cursor_model` (see `docs/COLOR_CURSOR_MODEL.md`). MPO plane/format checks
must not be applied to cursor surfaces, and cursor plans must not be encoded as window
flips. **[A]**

## Model behavior [A]

`check_mpo3_support(planes, timing, caps)` validates a nonempty fixed-size plane list against
caller-supplied measured capabilities. It checks the model's plane bound, nonzero timing and pixel
clock limits, format and rotation masks, nonzero rectangles, nonnegative/in-bounds source rectangles,
scale ratios, destination clipping to the mode bounds, z-order uniqueness, overlap policy, color
state, and an aggregate scanout bandwidth estimate. A fully clipped destination is rejected.

Clipping currently clips only the destination rectangle. It does **not** derive a proportionally
cropped source rectangle or perform chroma-alignment checks for NV12/P010. Those details must be
implemented from the exact KMD/DDI contract before using the model to program hardware. The source
rectangle bound uses the mode dimensions as a conservative logical surface bound; a caller with
explicit allocation dimensions should validate those separately.

Overlap is accepted only when `allow_ordered_overlap` is set and z-order values are unique. The
model does not claim that a specific GPU blend mode, alpha format, or ordering is supported; the
capability provider must set that policy from measured hardware support.

The bandwidth estimate uses clipped destination pixels × refresh in millihertz × logical bits per
pixel. It is a conservative screening estimate, not a memory-controller or display-link timing
model. Compression, tiling, chroma subsampling, scaling taps, cursor traffic, blanking, and link
encoding overhead are not modeled. The KMD must supply a measured budget and apply a lower-level
link/engine calculation before advertising a configuration.

`build_mpo_flip_plan` packages validated plane state, bounded dirty rectangles, VSync/immediate
intent, a transition classification, and an optional VRR-clamped frame time. A change in timing,
colorimetry, or VRR enablement is classified as `ModesetRequired`; immediate flips are rejected for
that transition. This is a logical guard, not an assertion that a same-timing update is hardware
seamless.

## HDR, colorimetry, and VRR [A]

The typed model supports BT.709 and BT.2020 names, SDR/PQ/HLG EOTF names, SDR white level, and
mastering/content-light metadata fields. HDR is accepted only when caps enable it, BT.2020 is
selected, a model-supported high-bit-depth format is chosen, and metadata passes [A] basic consistency
checks. SDR rejects HDR metadata. `validate_target_adjusted_colorimetry` validates the same color
rules plus a logical component-depth choice. Component depth values are policy inputs, not copied
WDK constants. Exact `SetTargetAdjustedColorimetry` structure association and field semantics still
need verification against the selected WDK headers.

VRR ranges are represented in millihertz. The validator rejects zero/inverted ranges and values
above the model's 540 Hz policy ceiling. Frame time is clamped between the reciprocal of maximum
and minimum refresh rates, using integer ceiling division. The ceiling and conversion are model
policy; they do not establish hardware VRR limits or a WDK numeric encoding. Caps should be
populated from validated sink DPCD/EDID and display-engine limits.

## WDK translation checklist [A]

Before connecting this model to a DDI:

1. Measure the exact target WDK structure sizes, offsets, union arms, and enum values with the
   project's WDK probe. Keep those codecs at the thin KMD boundary.
2. Derive `MpoCaps` from implemented planes/formats/rotations, scaling limits, target timing,
   memory bandwidth, HDR support, dirty-rectangle count, and validated VRR range. Do not infer
   support from this model's compile-time bounds.
3. Map each support result to the DDI's documented per-plane support fields and documented failure
   result. The numeric NTSTATUS mapping is **UNVERIFIED** here.
4. Validate target-adjusted colorimetry on the passive/required DDI path using the measured WDK
   definition; do not write the model enums directly into a WDK buffer.
5. Preserve allocation lifetime, synchronization, and VSync rules in the KMD flip path. This model
   generates no command stream, MMIO writes, allocations, or interrupt callbacks.

## Offline tests [V]

`mpo_model/tests.rs` covers valid primary clipping, plane and capability limits, pixel-clock and
bandwidth rejection, unsupported formats/rotations, scale bounds, source/destination rectangle
errors, overlap/z-order policy, SDR/HDR and target-adjusted colorimetry validation, VRR bounds and
frame-time clamping, dirty-rectangle limits, immediate-vs-modeset rejection, and transition
classification. These are pure host tests and do not show that Windows accepts a configuration or
that any physical overlay engine is programmed.
