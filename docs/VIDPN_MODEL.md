# VidPN decision model (pure logic, no WDK FFI)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/vidpn_model.rs` (plus
`vidpn_model/tests.rs`), the pure heap-free extraction of the VidPN and
mode-set LOGIC currently buried in unsafe KMD code
(`kernel-wddm/src/dxgk/kmdod/vidpn.rs`, `dxgk.rs`). The KMD keeps every WDK
pointer, vtable slot, and status code; this module only decides the ordered
operations. Field names follow the WDK public-doc pages
("Enumerating child devices of a display adapter",
"D3DKMDT_VIDEO_SIGNAL_INFO", "DXGKARG_SETTIMINGSFROMVIDPN",
"IsSupportedVidPn", "EnumVidPnCofuncModality",
"DxgkDdiRecommendMonitorModes", "DxgkDdiUpdateMonitorLinkInfo",
"Monitor source mode set"). Every numeric WDK enum/status value is
UNVERIFIED and kept out of the plan encoding.

## What it models

**[A]** Source mode set: pixel formats A8R8G8B8 / X8R8G8B8 / R8G8B8A8 /
A2R10G10B10 / FP16 (the set the REA says dxgkrnl requires), rotation/pivot,
stride. Target mode set: derived from `mode_list.rs` EDID modes with pinning
rules, first-DTD preferred, scaling flags, content/colour basis carried from
the DTD. Monitor source-mode set (`D3DKMDT_MONITOR_SOURCE_MODE`): derived
from the same EDID list. Path/topology: single path, one source (0) to one
target (0x100), connector/TV type from DCB/EDID. **[A]**

**[A]** `recommend_functional_vidpn` is deterministic: same inputs yield a
byte-identical `VidPnPlan` (checked via `encode_plan`). The plan is an
ordered op list the KMD executes: create source set, add/pin source mode,
create target set, add/pin target mode, create monitor set, add monitor
modes, set path, set visibility — bracketed by the five fix rules below. No
WDK types appear; pixel formats and rotations are plain enums without
numeric codes. **[A]**

## The five stub fixes as rules

- **(4) `RecordChildPolicy{always_connected:true}`** — the serialized child
  descriptor is AlwaysConnected; the Polled comment was stale. `[A]`
- **(5) `RecordTimingRequest{target,input_flags}`** — timing inputs are
  decoded and echoed instead of ignored; WDK activity/update bit masks are
  UNVERIFIED so flags travel opaquely. `[A]`
- **(3) `RecordNoSupplemental`, supplemental count 0** — when the monitor
  set already has a cofunctional mode the driver adds zero supplemental
  modes; a synthetic 1280x800 preferred mode is only used for the
  firmware-head compat path or the EDID-less/corrupt fallback. `[A]`
- **(2) Strict enum** — null topology/interface, failed acquisition, or an
  empty filtered set returns `Err(NullTopology/NullInterface/...)`, never a
  success with masked zeros. `[A]`
- **(1) `CheckTopology`** — empty desired handle or empty path list means
  success+TRUE; exactly source 0 to target 0x100 means success+TRUE; a
  second path or wrong endpoints means `InvalidTopology`. The KMD maps the
  class to a status; the descriptor-exhaustion numeric code is explicitly
  UNVERIFIED and modeled only as `VidPnError::DescriptorExhausted`. `[A]`

## Error classes (not NTSTATUS)

`NullTopology`, `NullInterface`, `InvalidTopology`, `NoCofunctionalModes`,
`DescriptorExhausted`, `InvalidArgument`. The KMD owns the numeric mapping.
`DescriptorExhausted` doubles as the stub-allocator signal: tests pass a
small `ModeBudget` to prove the plan fails closed instead of truncating.
**[A]**

## Tests

**[A]** Hand-built `[A]` vectors: 1080p60 monitor plan (preferred 1920x1080,
child-policy first, timing echo present), 4K60 CTA + 1080p fallback (both
modes present, zero supplemental), EDID-less default set (5 modes,
preferred 1280x800 firmware compat), firmware-compat injection, corrupt EDID
to default set, stub-budget exhaustion plus null/wrong-endpoint errors,
byte-identical determinism via `encode_plan`, topology gate truth table. **[A]**

## Not verified

- Numeric `D3DDDIFORMAT`, rotation, scaling, and NTSTATUS values are
  UNVERIFIED and excluded from the plan by design.
- Complete `DXGK_CHILD_DESCRIPTOR`, pivot-union, and interface-slot ABIs
  remain UNVERIFIED beyond `vidpn.rs:3-9` (see `VIDPN_STUB_FIXES.md`).
- Multi-output routing (more than source 0 to target 0x100) is out of scope;
  the gate rejects it as `InvalidTopology` until a reviewed design lands.
- Scanout submission, link training, and pixels are separate work. **[A]**
