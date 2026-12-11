# WDDM DDI Argument Layouts (public Microsoft Learn documentation) [D]

**[D]** Every layout in [`wddm_args.rs`](../src/common/abi/src/wddm_args.rs) is transcribed from the cited Microsoft Learn reference page for that structure (public documentation only; no proprietary material of any kind was used). x64 sizes assume pointer = 8 bytes and natural alignment. Anything the pages do not pin down is listed under OPEN below and is never guessed in code. **[D]**

## Pinned layouts

**[D]** Each row names the struct mirrored in `wddm_args.rs`, its field order from the Learn syntax block, and the resulting x64 size with the offsets asserted by compile-time layout proofs in that module. **[D]**

| Struct | Source page | Fields in order | x64 size | Evidence |
|---|---|---|---|---|
| `DXGKARG_SETPALETTE` | d3dkmdt `ns-d3dkmdt-_dxgkarg_setpalette` | VidPnSourceId, FirstEntry, NumEntries, pLookupTable | 24 | [D] |
| `DXGKARG_SETPOINTERPOSITION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_setpointerposition` | VidPnSourceId, X, Y, Flags | 16 | [D] |
| `DXGKARG_SETPOINTERSHAPE` | d3dkmddi `ns-d3dkmddi-_dxgkarg_setpointershape` | Flags, Width, Height, Pitch, VidPnSourceId, pPixels, XHot, YHot | 40 | [D] |
| `DXGKARG_QUERYVIDPNHWCAPABILITY` | d3dkmddi `ns-d3dkmddi-_dxgkarg_queryvidpnhwcapability` | hFunctionalVidPn, SourceId, TargetId, VidPnHWCaps | 24 | [D] |
| `D3DKMDT_VIDPN_HW_CAPABILITY` | d3dkmdt `ns-d3dkmdt-_d3dkmdt_vidpn_hw_capability` | bitfield word: DriverRotation, DriverScaling, DriverCloning, DriverColorConvert, DriverLinkedAdapaterOutput, DriverRemoteDisplay, Reserved | 4 | [D] |
| `DXGKARG_RECOMMENDFUNCTIONALVIDPN` | d3dkmddi `ns-d3dkmddi-_dxgkarg_recommendfunctionalvidpn` | NumberOfVidPnTargets, pVidPnTargetPrioritizationVector, hRecommendedFunctionalVidPn, RequestReason, pPrivateDriverData, PrivateDriverDataSize | 48 | [D] |
| `DXGKARG_COMMITVIDPN` | d3dkmddi `ns-d3dkmddi-_dxgkarg_commitvidpn` | hFunctionalVidPn, AffectedVidPnSourceId, MonitorConnectivityChecks, hPrimaryAllocation, Flags | 32 | [D] |
| `DXGK_CHILD_STATUS` | dispmprt `ns-dispmprt-_dxgk_child_status` | Type, ChildUid, union{HotPlug.Connected, Rotation.Angle, Miracast.Connected+MiracastMonitorType} at +8 | 12 | [D] |
| `DXGK_ADAPTER_PERFDATA` | d3dkmdt `ns-d3dkmdt-_dxgk_adapter_perfdata` | MemoryFrequency, MaxMemoryFrequency, MaxMemoryFrequencyOC, MemoryBandwidth, PCIEBandwidth, FanRPM, Power, Temperature, PowerStateOverride | 56 natural (see OPEN) | [D] |
| `DXGKARG_CREATEALLOCATION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_createallocation` | pPrivateDriverData, PrivateDriverDataSize, NumAllocations, pAllocationInfo, hResource, Flags | 40 | [D] |
| `DXGKARG_DESTROYALLOCATION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_destroyallocation` | NumAllocations, pAllocationList, hResource, Flags | 32 | [D] |
| `DXGKARG_BUILDPAGINGBUFFER` (header) | d3dkmddi `ns-d3dkmddi-_dxgkarg_buildpagingbuffer` | pDmaBuffer, DmaSize, pDmaBufferPrivateData, DmaBufferPrivateDataSize, Operation, MultipassOffset, operation union (256 B), hSystemContext, DmaBufferGpuVirtualAddress, DmaBufferWriteOffset | 320 | [D] |
| `DXGKARG_SUBMITCOMMAND` | d3dkmddi `ns-d3dkmddi-_dxgkarg_submitcommand` | hDevice/hContext union, DmaBufferSegmentId, DmaBufferPhysicalAddress, DmaBufferSize, submission offsets, private-data fields, SubmissionFenceId, VidPnSourceId, FlipInterval, Flags, EngineOrdinal, DmaBufferVirtualAddress, NodeOrdinal | 96 | [D] |
| `DXGKARG_CREATECONTEXT` | d3dkmddi `ns-d3dkmddi-_dxgkarg_createcontext` | hContext, NodeOrdinal, EngineAffinity, Flags, pPrivateDriverData, PrivateDriverDataSize, ContextInfo | 72 | [D] |
| `DXGKARG_CREATEDEVICE` | d3dkmddi `ns-d3dkmddi-_dxgkarg_createdevice` | hDevice, Flags/pInfo union, Pasid, hKmdProcess | 32 | [D] |
| `DXGKARG_DESCRIBEALLOCATION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_describeallocation` | hAllocation, Width, Height, Format, MultisampleMethod, RefreshRate, PrivateDriverFormatAttribute, Flags, Rotation | 48 | [D] |
| `DXGKARG_OPENALLOCATION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_openallocation` | NumAllocations, pOpenAllocation, pPrivateDriverData, PrivateDriverSize, Flags, SubresourceIndex, SubresourceOffset, Pitch | 56 | [D] |
| `DXGKARG_RECOMMENDVIDPNTOPOLOGY` | d3dkmddi `ns-d3dkmddi-_dxgkarg_recommendvidpntopology` | hVidPn, VidPnSourceId, RequestReason, hFallbackTopology | 24 | [D] |
| `DXGKARG_COLLECTDBGINFO` | d3dkmddi `ns-d3dkmddi-_dxgkarg_collectdbginfo` | Reason, pBuffer, BufferSize, pExtension | 32 | [D] |
| `DXGKARG_QUERYENGINESTATUS` | d3dkmddi `ns-d3dkmddi-_dxgkarg_queryenginestatus` | NodeOrdinal, EngineOrdinal, EngineStatus | 12 | [D] |
| `DXGKARG_GETROOTPAGETABLESIZE` | d3dkmddi `ns-d3dkmddi-_dxgkarg_getrootpagetablesize` | NumberOfPte (in/out), PhysicalAdapterIndex | 8 | [D] |
| `DXGKARG_CLOSEALLOCATION` | d3dkmddi `ns-d3dkmddi-_dxgkarg_closeallocation` | NumAllocations, pOpenHandleList | 16 | [D] |
| `DXGK_PRE_START_INFO` | dispmprt `ns-dispmprt-_dxgk_pre_start_info` | Input union word, Output union word | 8 | [D] |
| `DXGKARG_UPDATEMONITORLINKINFO` | d3dkmddi `ns-d3dkmddi-_dxgkarg_updatemonitorlinkinfo` | VideoPresentTargetId, MonitorLinkInfo | 16 | [D] |
| `DXGK_MONITORLINKINFO` | d3dkmddi `ns-d3dkmddi-_dxgk_monitorlinkinfo` (+ d3dkmdt member pages) | UsageHints (in), Capabilities (out), DitheringSupport (out) | 12 | [D] |
| `DXGKARG_RENDER` | d3dkmddi `ns-d3dkmddi-_dxgkarg_render` | pCommand, CommandLength, pDmaBuffer, DmaSize, pDmaBufferPrivateData, DmaBufferPrivateDataSize, pAllocationList, AllocationListSize, pPatchLocationListIn/InSize, pPatchLocationListOut/OutSize, MultipassOffset, DmaBufferSegmentId, DmaBufferPhysicalAddress | 112 | [D] |

**[D]** Flag and enum values pinned by their pages: `DXGK_SETPOINTERPOSITIONFLAGS` Visible=bit0, Procedural=bit1; `DXGK_POINTERFLAGS` Monochrome=bit0, Color=bit1, MaskedColor=bit2; `D3DKMDT_VIDPN_HW_CAPABILITY` bits 0..5 in member order (bit set = driver-software emulation, clear = hardware direct); `DXGK_RECOMMENDFUNCTIONALVIDPN_REASON` UNINITIALIZED=0, HOTKEY=1, USERMODE=2, FIRMWARE=3; `DXGKARG_COMMITVIDPN_FLAGS` PathPowerTransition=bit0, PathPoweredOff=bit1; `DXGK_CHILD_STATUS_TYPE` StatusUninitialized=0, StatusConnection=1, StatusRotation=2, StatusMiracastConnection=3; `DXGK_ENGINESTATUS` Responsive=bit0 with Reserved bits zero. **[D]** `DXGKARG_CANCELCOMMAND` is deliberately NOT mirrored in full: the Learn syntax block omits a `Flags` member that the `hContext` member text references, so the trailing layout/size is ambiguous; the kernel handler reads only the documented prefix offsets (+0/+16/+20/+24/+40). OPEN. **[D]**

**[D]** `DXGK_QUERYADAPTERINFOTYPE` (d3dkmddi `ne-d3dkmddi-_dxgk_queryadapterinfotype`) enumerates values 0..48 with no MPO-specific member: the closest documented entries are `DXGKQAITYPE_SCANOUT_CAPS=33` and the perf-data family (NODEPERFDATA=24, ADAPTERPERFDATA=25, ADAPTERPERFDATA_CAPS=26). MPO capability answers therefore stay on the `QueryVidPnHWCapability` path (present_model caps), not on a QueryAdapterInfo type. **[D]**

## Kernel wiring enabled by these layouts

**[A]** Only handlers whose layouts are pinned above read real arguments now: `SetPalette` (bounds-checks FirstEntry+NumEntries ≤ 256 and a non-null table, logs change-only), `SetPointerPosition` (real X/Y/source classified by `color_cursor_model::clip_cursor`, change-only; clip size assumption documented in code), `SetPointerShape` (real size/hotspot/flags/pixels validated by `color_cursor_model::validate_pointer`, change-only), `QueryVidPnHWCapability` (real SourceId/TargetId logged change-only; caps word explicitly written 0), `RecommendFunctionalVidPn` (real target-count/reason/private-size logged change-only; no handle written), `CommitVidPn` (real affected-source/flags/connectivity-checks logged change-only), and `QueryChildStatus` (union member written per pinned Type). Nothing is programmed to hardware by any of these paths. **[A]**

**[A]** Memory/submission decision logs (P-GLM-12) read only fields the handlers already parsed from their repo-measured arg structs: `CreateAllocation` segment preference + alignment class via `vram_vaspace_model::alignment_for_size` (change-only key excludes the varying size), `DestroyAllocation`/`OpenAllocation` counts+flags, `DescribeAllocation` handle/geometry, `BuildPagingBuffer` operation word, and node-ordinal validation via `submit_model::lookup_ampere_node` in `SubmitCommand`/`PreemptCommand`/`CreateContext` (keys exclude fence ids). Statuses and execution paths are unchanged; these are decision logs, not new submission behavior. **[A]**

## OPEN

- `DXGK_ADAPTER_PERFDATA` total size: the Learn page lists fields without a packing pragma or total size. Natural x64 layout is 0x38 (asserted in `wddm_args.rs`); the repo handler's earlier WDK-header measurement claimed `#pragma pack(1)` (0x35, gate `< 0x35`). Field offsets through PowerStateOverride at 0x34 are identical under both; the tail-padding question is OPEN and the handler's existing `< 0x35` gate is unchanged. OPEN.
- MPO `DXGK_QUERYADAPTERINFOTYPE` values: none exist in the documented enumeration (0..48 checked). Any future MPO caps query type would need a documented value first. OPEN.
- `D3DKMDT_MONITOR_CONNECTIVITY_CHECKS` numeric values (IGNORE/ENFORCE ordinals): the commit struct carries the field as `u32`; exact enum ordinals were not fetched for this slice. OPEN.
- `DXGK_POINTERFLAGS` semantics beyond the three documented bits, and `DXGK_SETPOINTERPOSITIONFLAGS` Reserved-bit behavior: documented as must-be-zero; nothing further pinned. OPEN.
- Whether dxgkrnl zero-initializes the `VidPnHWCaps` word before `QueryVidPnHWCapability`: not stated on the pages read; the handler now writes 0 explicitly so the result no longer depends on it. OPEN (behavioral).
- `DXGKARG_BUILDPAGINGBUFFER` per-operation union members (Transfer/Fill/MapApertureSegment/... and the newer `*Virtual`/`UpdatePageTable`/`MmapMmu` structs): the Learn page pins the header fields and the 256-byte reserved union extent, but each member struct is on its own referenced page; member internals are OPEN here (opaque payload in the abi mirror). The kernel handler's existing measured `UpdatePageTable` decode is unchanged. OPEN.
- `DXGK_CONTEXTINFO` internals beyond the repo-measured 0x20-byte layout in `kernel-wddm/src/dxgk.rs`: the abi mirror carries it as opaque words; field semantics beyond offsets already used by the handler are OPEN. OPEN.
- `DXGKARG_DESCRIBEALLOCATION` nested `MultisampleMethod`/`RefreshRate` internals: carried as opaque word pairs in the abi mirror. OPEN.
- `DXGK_ALLOCATIONINFO` / `DXGK_OPENALLOCATIONINFO` element layouts: already mirrored measured in `kernel-wddm/src/dxgk.rs`; abi mirrors for the element structs are OPEN (not duplicated here).
- Live execution of any wired handler on Windows (`[VM]`/`[H]`) remains UNVERIFIED. UNVERIFIED.
