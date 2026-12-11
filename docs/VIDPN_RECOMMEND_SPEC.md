# VidPN recommendation implementation spec

This is an implementation guide for a one-source, one-target WDDM 2.x adapter. It is based on the checked-in implementation and Microsoft WDK documentation; it is not evidence of a successful VM modeset.

Evidence labels in this document:

- **[A]** static analysis of this repository or Microsoft WDK documentation.
- **UNVERIFIED** means the exact selected-WDK ABI, layout, or runtime behavior has not been proved here.

## 1. Scope and current state

The intended topology is source ID `0`, target ID `0x100` (the target UID supplied for this adapter), connected monitor, and the monitor's firmware-reported target-mode list. Do not assume a target is connected merely because this ID is expected; confirm it from child status and the VidPN input.

**[A]** `DxgkDdiRecommendFunctionalVidPn` currently returns `STATUS_GRAPHICS_NO_RECOMMENDED_FUNCTIONAL_VIDPN` unconditionally at [`vidpn.rs:177-181`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs). Microsoft documents that the callback receives an empty `hRecommendedFunctionalVidPn` and is responsible for making it functional: a topology with at least one path and pinned modes for every source and target in that topology. [Callback contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_recommendfunctionalvidpn)

**[A]** `DxgkDdiIsSupportedVidPn` currently sets `IsVidPnSupported=TRUE` for every non-null argument without checking its handle/topology at [`vidpn.rs:167-175`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs). **[A]** `DxgkDdiEnumVidPnCofuncModality` currently replaces unpinned source and target sets with a single-mode set, but does not inspect the pivot; see [`vidpn.rs:245-315`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs) and [`vidpn.rs:317-365`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs). **[A]** `DxgkDdiRecommendMonitorModes` currently creates only a synthetic fixed 1920x1080@60 mode at [`vidpn.rs:183-215`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs), instead of deriving target modes from the connected monitor's source-mode set.

## 2. `RecommendFunctionalVidPn` sequence

The WDK callback argument is `DXGKARG_RECOMMENDFUNCTIONALVIDPN`. Its `hRecommendedFunctionalVidPn` member is the empty VidPN to populate. Do not treat the user-story shorthand “desired VidPn” as an invitation to mutate some other handle. If a `hDesiredVidPn` is present in a related callback or newer structure, it is a constraint/input, not the output handle for this routine. The checked-in callback currently takes an opaque argument pointer and does not decode it, so the full argument layout used by this build must be verified before implementing field reads.

Microsoft's documented functional VidPN requirements and sequence are: add a path, create and assign a source mode set containing one mode, pin that mode, then create and assign a target mode set containing one mode and pin it. [RecommendFunctionalVidPn](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_recommendfunctionalvidpn), [VidPN objects and interfaces](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/vidpn-objects-and-interfaces).

For this single-path bring-up, implement that algorithm as follows:

1. At `PASSIVE_LEVEL`, validate the miniport context and `DXGKARG_RECOMMENDFUNCTIONALVIDPN` pointer. Read the exact WDK argument fields only after the offsets below are verified. Use the provided `hRecommendedFunctionalVidPn` as the output object. If the adapter cannot produce one valid path with compatible source/target modes, return `STATUS_GRAPHICS_NO_RECOMMENDED_FUNCTIONAL_VIDPN`.
2. Query the VidPN interface for that handle with `DxgkCbQueryVidPnInterface`; then call `pfnGetTopology`. **[A]** The current code requests interface version `1` in [`vidpn.rs:145-164`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs). Whether that version ID and every function-pointer slot used below match the selected WDK must be confirmed by the clang-cl probe.
3. Query the topology's path count and inspect existing paths before adding one. The normal recommendation output is documented as empty, but make the operation defensive: if a path already exists, inspect its source/target IDs and mode constraints, preserve a valid path, and do not add a duplicate source-target pair. If it is not the supported `0 -> 0x100` path, or it conflicts with the connected-state/mode constraints, report no recommendation instead of silently rewriting arbitrary topology. **UNVERIFIED:** whether this dxgkrnl caller can supply a nonempty recommendation object in this exact WDDM 2.x path must be confirmed in VM; the documented callback contract says empty.
4. If no path exists, obtain a path-info structure with `pfnCreateNewPathInfo`, initialize every documented required member for source `0`, target `0x100`, identity rotation, identity scaling, graphics content, and the supported target color basis. Call `pfnAddPath`. On successful add, the topology manager owns/releases the path-info structure; if add fails, call `pfnReleasePathInfo`. Do not keep using that pointer after add/release. [AddPath lifetime and errors](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_vidpntopology_addpath).
5. Build the source mode set. If an already-assigned source set has a pinned mode compatible with this path, retain it. Otherwise create a new source mode set, create one source mode, populate it, add it, and assign it to source `0`. For initial bring-up, use the preferred connected-monitor timing's active dimensions for the source surface dimensions, 32-bit stride `width * 4` with checked arithmetic, `D3DDDIFMT_X8R8G8B8` (`22`), graphics mode, sRGB basis, and direct pixel access. **[A]** The current source-mode writer uses these numeric values in [`vidpn.rs:221-233`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs); `22` is also listed for X8R8G8B8 in Microsoft's format table ([D3DFORMAT](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dformat)). It is not proof that all timing combinations or color bases work in this adapter.
6. Pin the source mode through the source mode-set interface's `pfnPinMode`, then release any acquired mode-info pointer with `pfnReleaseModeInfo`. A source mode set must not be modified in place by adding/removing modes; create a replacement set and assign it. [VidPN object update rules](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/vidpn-objects-and-interfaces).
7. Build the target mode set similarly. Prefer a mode copied from the connected monitor's `DXGK_MONITORSOURCEMODESET_INTERFACE` list (the monitor mode's signal timing and color basis), filtered to a mode the adapter can drive. Choose the monitor's preferred mode when marked preferred; otherwise select a deterministic valid mode from the reported list. Create/assign a target set with one corresponding target mode, then pin it with the target mode-set interface's `pfnPinMode`. Do not invent a mode when a connected monitor has supplied a mode list. If disconnected or no compatible modes exist, return no recommendation.
8. The selected path must be cofunctional with the pinned modes. Keep rotation and scaling identity for the minimal path; any unpinned support flags should advertise only transformations actually implemented. Keep the path's target color basis and dynamic range compatible with the chosen monitor mode. Do not mark HDR/WCG support for this SDR/sRGB path unless the adapter mode and output pipeline implement it.
9. Release all acquired mode-info records, path-info pointers that were not consumed by successful `pfnAddPath`, and topology/interface-owned handles in reverse acquisition order on every exit. Assigning a new set replaces the current set; **UNVERIFIED:** whether the assign operation consumes/references the caller's new-set handle and which release operation is required after successful assignment must be confirmed from the exact WDK header/docs and measured probe before cleanup code is finalized. Do not infer ownership from the current `populate_set` implementation.
10. Return `STATUS_SUCCESS` only after the output contains a path, assigned source and target sets, and pinned modes for both endpoints. Propagate the failing WDK operation's status when it is an operational/API error; return `STATUS_GRAPHICS_NO_RECOMMENDED_FUNCTIONAL_VIDPN` when the topology or capabilities simply cannot yield a functional recommendation. `STATUS_NO_MEMORY` is documented for allocation failure.

### Mode choice and numeric values

| Item | Recommendation | Evidence |
|---|---|---|
| Source ID | `0` for this adapter's single source | [A] ticket topology; confirm source count/ID from StartDevice and path |
| Target ID | `0x100` for the connected target UID | [A] ticket/klog context; confirm current child relation |
| Source pixel format | `D3DDDIFMT_X8R8G8B8`, numeric `22` | [A] repo writer and Microsoft format table |
| Color basis | sRGB (`D3DKMDT_CB_SRGB`) | [A] current repo numeric writer; WDK enum numeric/layout still must match selected header |
| Source size/stride | chosen timing active width/height; `width * 4` with overflow check | [A] format requirement/implementation plan; all timing compatibility is unverified |
| Rotation/scaling | Identity for the minimal supported path | [A] minimal feature set; ensure `EnumVidPnCofuncModality` support flags agree |
| Target timing | Copy from connected monitor mode set; preferred first | [A] WDK monitor-mode model; exact conversion should be checked field-by-field |

Do not assume that `DXGKARG_RECOMMENDFUNCTIONALVIDPN` contains a `pFunctionalVidPn` field; the Microsoft declaration currently documents the output handle as `hRecommendedFunctionalVidPn`, plus target-prioritization and reason/private-data fields. Layout offsets and total size are **UNVERIFIED** in this repository.

## 3. Matching VidPN callbacks

### `IsSupportedVidPn`

Inspect the requested VidPN topology and determine whether this adapter can support it or extend it into a functional configuration. Set the output Boolean according to the result. If the supplied VidPN handle is zero, Microsoft explicitly requires setting supported to `TRUE` because the adapter can always display nothing. Return `STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY` for an invalid topology and `STATUS_NO_MEMORY` only for allocation failure; otherwise return `STATUS_SUCCESS` with either Boolean value. [IsSupportedVidPn contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_issupportedvidpn).

**[A]** The current stub returns `TRUE` for every non-null argument and never checks the handle, topology, source/target IDs, connected child, path count, mode pins, or supported transformations ([`vidpn.rs:167-175`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs)). The null-argument error is reasonable, but a blanket affirmative can make dxgkrnl accept configurations that this driver cannot implement.

### `EnumVidPnCofuncModality` and pivot handling

The callback receives a constraining VidPN plus `EnumPivotType` and `EnumPivot`. Inspect every topology path and the already pinned modes, scaling/rotation constraints, target color basis/range, and content type. For each source or target **that is not the pivot and has no pinned mode**, replace its set with the largest set of modes cofunctional with the constraints. Never change the pivot's mode set; never discard an existing pinned mode. For each path without pinned scaling/rotation, update only support flags consistent with the constraints and implemented hardware. [Callback contract](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_enumvidpncofuncmodality), [cofunctional enumeration procedure](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/enumerating-cofunctional-vidpn-source-and-target-modes).

For this adapter, a pivot can be either source `0`, target `0x100`, or absent. Decode the pivot type before touching sets. If source is pivoted, preserve that source set byte-for-byte and constrain target modes against its pinned/unpinned modes; if target is pivoted, preserve the target set and constrain source modes; if there is no pivot, preserve all pinned sets and filter/replace only unpinned non-pivot sets. The valid numeric pivot enum values and union member offsets must be taken from the selected WDK header, not guessed.

**[A]** The current implementation reads source/target IDs from every acquired path, then calls `populate_set` for both endpoints, without reading the pivot fields ([`vidpn.rs:318-365`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs)). It leaves any set with a pinned mode alone, which is useful, but the source/target logic is not enough: it will still rewrite a pivot set when that set is unpinned. It also reduces unpinned sets to a single mode rather than the largest cofunctional supported set and does not update scaling/rotation support flags.

### `RecommendMonitorModes`

Populate the supplied monitor target-mode set from known monitor capabilities. For the connected monitor, enumerate the monitor source-mode set (firmware/EDID modes already represented by the monitor interface), copy supported timings and their color information into target-mode entries, mark preferred status consistently, and avoid duplicate timings. The callback should not substitute an unrelated synthetic preferred timing when monitor modes are available. The interface's `pfnCreateNewModeInfo` and `pfnAddMode` calls populate manager-owned entries; preserve the input set's ownership/lifetime rules and return errors from those calls.

**[A]** The current implementation emits one hard-coded 1920x1080@60 mode and does not query the monitor mode set ([`vidpn.rs:183-215`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs)). The same file's `populate_set` does query monitor modes for another path, so the fixed-only recommendation is inconsistent with that helper ([`vidpn.rs:283-305`](../kernel-wddm/src/dxgk/kmdod/vidpn.rs)).

## 4. IRQL, ABI, ownership, and stack checklist

- [A] Microsoft documents these callbacks at `PASSIVE_LEVEL`; keep them pageable only if all code/data they touch is pageable-safe. Do not invoke them at elevated IRQL or hold spin locks while calling VidPN-manager functions.
- Every successful `pfnAcquire*` has exactly one matching `pfnRelease*`, including error exits. Release mode-info pointers using the matching mode-set interface before releasing the containing set. A mode pointer becomes invalid after its release; a subobject interface/handle must not be used after its owner is released.
- A path obtained by `pfnCreateNewPathInfo` is released explicitly if not added. A successful `pfnAddPath` transfers/releases that manager-owned path descriptor per the WDK contract.
- New mode-info records are manager-allocated. If an add or assign operation fails, follow the exact WDK ownership contract for the created record/set; do not free manager objects with Rust allocators.
- Structure and vtable methods must be called using exact `extern "system"` signatures and selected-WDK order. Do not use an unverified slot index or read a field based on a guessed offset.
- **UNVERIFIED ABI items:** complete `DXGKARG_RECOMMENDFUNCTIONALVIDPN`, `DXGKARG_ENUMVIDPNCOFUNCMODALITY`, `DXGKARG_RECOMMENDMONITORMODES` sizes/offsets; `DXGK_ENUM_PIVOT` union offsets; `DXGK_VIDPN_INTERFACE`, topology, source/target mode-set, and monitor-mode-set vtable sizes/slots; function-pointer prototypes; and successful-assign handle ownership. Existing slot numbers in `vidpn.rs` are repository implementation facts, not proof against WDK 10.0.26100.
- Before implementing those ABI-dependent calls, use the existing clang-cl WDK probe on `vm-debugger` to print `sizeof`, `offsetof`, and vtable member offsets for WDK 10.0.26100.0. Compare every value with `d3dkmddi.h`; record the probe evidence and update Rust assertions before using the slots.
- Keep the no_std path allocation-free. Work one mode/path at a time using manager-provided descriptors; do not build large arrays or copy whole VidPN structures to the stack. The existing fixed `seen` array in the monitor helper is bounded, but any new local buffers must remain below the kernel's 1,024-byte per-function stack gate. Use checked dimensions/stride arithmetic and propagate errors rather than panic.
- Structure cleanup as explicit single-exit/error labels or small helpers that preserve the acquisition ledger. Do not hold locks across callbacks or call out to the VidPN manager while at DISPATCH_LEVEL.

## 5. VM trace plan (future authorized VM run)

No VM run was performed for this document. For the next authorized disposable-VM run, correlate these existing tags from [`KLOG_TAGS.md`](KLOG_TAGS.md): `RecVidPn`, `IsSupVPn`, `RecMonM`, `EnumCofn`, `CommitVP`, `SetTimng`, `SetVis`, `SetVisN`, `SetSrcMpo`, and `DdiPres0`–`DdiPres3`. They are all within the 16-character tag limit. Add concise bounded tags, also <=16 characters, around the new steps:

| Suggested tag | Record |
|---|---|
| `VidArg` | callback reason, target count, selected target, output handle validity (no pointers in logs) |
| `VidTopo` | topology acquire status and path count |
| `VidPath` | source/target pair, add/preserve decision, operation status |
| `VidSrcMd` | source set acquire/create/assign/pin statuses and selected dimensions/format |
| `VidTgtMd` | target set acquire/create/assign/pin statuses and chosen mode ID/timing |
| `VidRel` | outstanding acquisition counters at exit; must be zero |
| `VidPivot` | pivot type/ID and explicit “preserved” decision |

On `vm-debugger` with symbols and the exact build loaded, set breakpoints on the driver entry points `dxgk_ddi_recommend_functional_vid_pn`, `dxgk_ddi_is_supported_vid_pn`, `dxgk_ddi_enum_vid_pn_cofunc_modality`, `dxgk_ddi_recommend_monitor_modes`, `dxgk_ddi_commit_vidpn`, `dxgk_ddi_set_vidpn_source_visibility`, `dxgk_ddi_set_vidpn_source_address_mpo3`, and `dxgk_ddi_present`. Also break on failures returned from `DxgkCbQueryVidPnInterface` and each called VidPN-interface function, and on the first transition to a pinned source/target mode. Confirm one functional path, one pinned source and target mode, successful `CommitVidPn`, later visibility `TRUE`, then a real present/source-address sequence. A successful recommendation by itself does not prove pixels are scanning out.

## References

- Microsoft, [RecommendFunctionalVidPn callback](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_recommendfunctionalvidpn).
- Microsoft, [RecommendFunctionalVidPn arguments](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_recommendfunctionalvidpn).
- Microsoft, [IsSupportedVidPn callback](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_issupportedvidpn).
- Microsoft, [EnumVidPnCofuncModality callback](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_enumvidpncofuncmodality).
- Microsoft, [Cofunctional mode enumeration](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/enumerating-cofunctional-vidpn-source-and-target-modes).
- Microsoft, [VidPN objects and interfaces](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/vidpn-objects-and-interfaces).
- Microsoft, [VidPN topology AddPath](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_vidpntopology_addpath).
- Microsoft, [D3DFORMAT values](https://learn.microsoft.com/en-us/windows/win32/direct3d9/d3dformat).
