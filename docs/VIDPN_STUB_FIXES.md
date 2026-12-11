# VidPN stub fixes for the next reviewed full WDDM build

[A] Source anchors taken at `1e83d71` (after `d62f6a9`). Apply after the current CCD experiment has a baseline. Keep each hunk independently reviewable and revertible. Run the offline driver gate before a VM load. The first two hunks observe or clarify existing behavior. The next three change policy and need explicit baseline comparison. None implements GA104 scanout. [CCD analysis](VIDPN_COMMIT_SKIP_ANALYSIS.md), [scanout contract](DISPLAY_SCANOUT_CONTRACT.md).

| Apply order | Defect | Risk | New tag |
|---|---|---|---|
| 1 | (4) Stale HPD comment | Low. Descriptor bytes stay identical. | `KdHpd` |
| 2 | (5) Timing input ignored | Low for the gated trace. Real output policy has hardware and ABI prerequisites. | `KdTmReq` |
| 3 | (3) Synthetic preferred monitor mode | Medium. Removing it can expose an empty usable mode intersection. | `KdNoMon` |
| 4 | (2) Enumeration masks errors | Medium to high. Real failures will reach CCD and may terminate Extend. | `KdEnRet` |
| 5 | (1) Support always TRUE | High. Wrong topology assumptions can reject a usable desktop path. | `KdSupChk` |

[A] The proposed tags are absent from the source and tag catalog and each fits within eight bytes, including when decoded by the truncating tools. Keep failure-only and first-N traces bounded. Snippets use scalar locals, no Rust heap, and the existing call level. `IsSupportedVidPn`, enumeration and timing run at PASSIVE_LEVEL. The monitor recommendation reference specifies below DISPATCH_LEVEL. [Klog catalog](KLOG_TAGS.md), [monitor recommendation DDI](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_recommendmonitormodes).

## 1. Correct the HPD descriptor comment (defect 4)

[A] At `dxgk.rs:2150–2181` the serialized video-output descriptor says AlwaysConnected. The comment at line 2172 says Polled. AlwaysConnected implies assumed connectivity in the documented child enumeration sequence. Absence of a legacy status poll is therefore unsurprising. A real external DP hotplug design requires a separate reviewed connector reporting change. Keep the existing one-shot indication for the CCD comparison. **VERIFIED-in-repo** for the serialized values and their existing offsets as used by the code. The complete `DXGK_CHILD_DESCRIPTOR` ABI is **UNVERIFIED** beyond that evidence. This hunk introduces no new layout accesses. [dxgk.rs](../kernel-wddm/src/dxgk.rs), [child enumeration](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/enumerating-child-devices-of-a-display-adapter).

```diff
--- a/kernel-wddm/src/dxgk.rs
+++ b/kernel-wddm/src/dxgk.rs
@@
-    // HpdAwarenessPolled (3), AcpiUid = 0, ChildUid = 0x100.
+    // HpdAwarenessAlwaysConnected (1), AcpiUid = 0, ChildUid = 0x100.
@@
     klog::record(b"ChildRel", u64::from(child_relations_size), 0, 0, 0);
+    klog::record(b"KdHpd", 0x100, 1, 10, 0); // child UID, HPD policy, DP technology
```

[A] Compare `ChildRel` and `KdHpd` at startup with `IndChild`, `QDevDesc` and `UpdMonLI`. A changed monitor identity after this hunk would require investigation outside this comment and log change.

## 2. Decode timing requests before changing their results (defect 5)

[A] At `dxgk.rs:5503–5558` the driver clears global and per-path results, ignores activity/update inputs and emits link success each time. The WDK treats activity and update kind independently. An unmodified path can transition into or out of active state. An added or modified active path needs the requested timing and black scanout until planes are attached. A removed path can be torn down without querying its new VidPN timing. Preserve inherited timing only when requested and actually supported. [dxgk.rs](../kernel-wddm/src/dxgk.rs), [path update](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_path_update), [path flags](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_set_timing_path_info).

[A] **UNVERIFIED** for the complete `DXGKARG_SETTIMINGSFROMVIDPN`, `DXGK_SET_TIMING_PATH_INFO`, `DXGK_SET_TIMING_FLAGS`, `DXGK_SET_TIMING_RESULTS` and `DXGK_CONNECTION_CHANGE` ABI. The existing offsets and validator notes are repo evidence of the accesses in use. Before applying this hunk, probe WDK 10.0.26100 x64 for input flags offset and byte masks, argument offsets, array indirection and element stride. The snippet uses candidate bit masks from the published member order. The link status value `0xE` in the repo and the public enum declaration need reconciliation against the selected header and loaded kernel. Probe bitfields by initializing one field at a time and dumping the bytes. [dxgk.rs](../kernel-wddm/src/dxgk.rs), [timing arguments](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_settimingsfromvidpn), [connection status](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_connection_status).

```diff
--- a/kernel-wddm/src/dxgk.rs
+++ b/kernel-wddm/src/dxgk.rs
@@
 unsafe extern "system" fn dxgk_ddi_set_timings_from_vid_pn(
@@
 ) -> NtStatusRaw {
+    static TIMING_TRACE: core::sync::atomic::AtomicU32 =
+        core::sync::atomic::AtomicU32::new(0);
@@
             let target = unsafe { p.cast::<u32>().read_unaligned() };
+            // Enable only after the probe confirms offset and masks.
+            let input = unsafe { p.add(0x0c).cast::<u32>().read_unaligned() };
+            if TIMING_TRACE.fetch_add(1, Ordering::Relaxed) < 16 {
+                klog::record(
+                    b"KdTmReq", u64::from(target), u64::from(input & 3),
+                    u64::from((input >> 2) & 1), u64::from(input),
+                );
+            }
```

[A] For the behavior patch, separate actual hardware apply from feedback. Apply or preserve the requested timing for active paths, blank or disable for inactive/removed paths, and retain the preceding target report with the same ID when its connection state is unchanged. A genuine change must use the queued record with its new ID. Set connector-change results only when there is a record `QueryConnectionChange` can drain. Set per-path `RecheckMPO` only when required. Zero result bits can legitimately describe no extra work. Use the documented per-path outcome for an unapplied path and reserve a failing DDI status for invalid parameters or inability to process the request. Never use a fabricated disconnect to represent blanking. There is no existing KMD helper that applies VidPN timing, handles disable/inherited state and returns truthful link feedback. `DisplayEngine::commit_mode` records metadata, and the EVO encoders do not submit methods. The trace hunk is ready after measurement. The hardware/result change is blocked on that helper and a per-adapter target-state/queue implementation. [SetTimingsFromVidPn](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_settimingsfromvidpn), [QueryConnectionChange](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_queryconnectionchange), [display core](../src/nvidia/src/gpu/display/mod.rs).

[A] Compare `KdTmReq` with `SetTimng`, the per-path apply result and actual CCD readback. `Active=0` alone gives no authorization to mark the monitor disconnected. Changing state bytes prematurely risks repeating the prior per-path rejection or provoking retries.

## 3. Stop adding a synthetic preferred monitor mode in full WDDM (defect 3)

[A] `vidpn.rs:21–23,51–68,183–215` emits 1280×800 at 60 Hz with 1440×823 totals and marks it preferred. The comment says 1920×1080 at 60 Hz. `QueryDeviceDescriptor` at `dxgk.rs:2208–2256` reads the valid GSP base block first, and otherwise serves `ctx.display.read_edid`. Ampere checks the EDID header and checksum and caches 128 bytes, even when its RPC reports more data. Descriptor offset is bounded by the 128-byte fallback array before source selection. The historical ASUS EDID decode in HANDOFF run #42 reports preferred 1920×1080 at 60 Hz and a 148.50 MHz pixel clock. The fallback is a synthetic NVD/5090 descriptor with a nominal 3840×2160 preferred DTD. The stored monitor identity and EDID path in the next capture are **UNVERIFIED**. Check `AmpEdOk`, `AmpEdRaw`, `QDevDesc` and monitor mode enumeration together. Extension-derived modes may be missing. [vidpn.rs](../kernel-wddm/src/dxgk/kmdod/vidpn.rs), [dxgk.rs](../kernel-wddm/src/dxgk.rs), [Ampere EDID capture](../kernel-wddm/src/gsp_session/ampere.rs), [fallback EDID](../src/nvidia/src/gpu/display/dcb.rs), [HANDOFF](../HANDOFF.md).

[A] WDK permits adding zero modes. Use the OS-provided monitor mode set unchanged in the full WDDM wrapper once the baseline proves it contains at least one cofunctional mode. No helper exists to establish a new monitor-specific timing and its hardware compatibility during this DDI. The existing `add_monitor_target_modes` consumes the monitor list for VidPN target/source enumeration. Calling it from the monitor recommendation to populate the same list would be the wrong operation. Leave the shared display-only entry and timing values intact. **VERIFIED-in-repo** for the signal and monitor-mode offsets listed in `vidpn.rs:3–9`. The complete monitor callback argument and monitor interface layout are **UNVERIFIED**, and this wrapper does not dereference them. [RecommendMonitorModes](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_recommendmonitormodes).

```diff
--- a/kernel-wddm/src/dxgk.rs
+++ b/kernel-wddm/src/dxgk.rs
@@
 unsafe extern "system" fn dxgk_ddi_recommend_monitor_modes(
@@
     klog::record(b"RecMonM", 0, 0, 0, 0);
-    unsafe { kmdod::vidpn::recommend_monitor_modes(miniport_device_context, args) }
+    if miniport_device_context.is_null() || args.is_null() {
+        return NtStatus::INVALID_PARAMETER.raw();
+    }
+    klog::record(b"KdNoMon", 0, 0, 0, 0); // zero supplemental modes
+    NtStatus::SUCCESS.raw()
--- a/kernel-wddm/src/dxgk/kmdod/vidpn.rs
+++ b/kernel-wddm/src/dxgk/kmdod/vidpn.rs
@@
-/// Fills a `D3DKMDT_VIDEO_SIGNAL_INFO` with CEA-861 1920x1080p60 (VIC 16). `[A]` The EDID of the target monitor
-/// (run #55 dump) has exactly this detailed timing (148.5 MHz). `D3DKMDT_FREQUENCY_NOTSPECIFIED` is rejected by
-/// dxgkrnl with `STATUS_GRAPHICS_INVALID_FREQUENCY` (run #60).
+/// Fills the synthetic fallback signal at 1280x800@60, with 1440x823 totals.
@@
-/// `DxgkDdiRecommendMonitorModes`: offers 1920x1080@60 as the preferred (driver-originated) monitor mode.
+/// Display-only supplemental monitor mode: synthetic 1280x800@60, marked preferred.
```

[A] Risk is highest with an empty or fallback-only list. The #163 source/target enumeration filters widths above 1920. A synthetic 4K preferred EDID does not prove a mode survives that filter. If the baseline lacks a suitable EDID-derived mode, apply only the comment correction and keep the behavior hunk pending. Expect `KdNoMon`, stable monitor identity and nonzero monitor-derived `KdSet` counts after the change. Keep extension delivery as a separate change.

## 4. Return the first enumeration failure after releasing the path (defect 2)

[A] `vidpn.rs:318–365` forwards interface errors but can return success for a null topology interface, negative first/next results or failed mode-set population. The WDK expects updated cofunctional sets on success and an error status on failure. It also requires preserving the pivot set and pinned sets. This hunk addresses status propagation. It does not implement pivot filtering or change ownership in `populate_set`. **VERIFIED-in-repo** for the two path ID offsets from the measured path prefix. **UNVERIFIED** for the enum argument, pivot union and all interface slots/prototypes used here or in `populate_set`. Probe the constraining handle and topology, source/target and monitor interfaces before treating the traces as proof of a mode-solver failure. [vidpn.rs](../kernel-wddm/src/dxgk/kmdod/vidpn.rs), [enum callback](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_enumvidpncofuncmodality), [cofunctional enumeration](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/enumerating-cofunctional-vidpn-source-and-target-modes).

```diff
--- a/kernel-wddm/src/dxgk/kmdod/vidpn.rs
+++ b/kernel-wddm/src/dxgk/kmdod/vidpn.rs
@@
-    if st < 0 || topo_if.is_null() {
+    if st < 0 {
         return st;
     }
+    if h_topo.is_null() || topo_if.is_null() {
+        return NtStatus::INVALID_PARAMETER.raw();
+    }
@@
-    let mut n = 0u64;
     while st >= 0 && !path.is_null() {
@@
-        let t = unsafe { populate_set(ctx, h_vidpn, vp_if, tgt, true) };
+        let t = if s < 0 {
+            NtStatus::SUCCESS.raw() // target not attempted
+        } else {
+            unsafe { populate_set(ctx, h_vidpn, vp_if, tgt, true) }
+        };
@@
-        n += 1;
+        if s < 0 || t < 0 {
+            let status = if s < 0 { s } else { t };
+            let stage = if s < 0 { 1 } else { 2 };
+            unsafe { release(h_topo, path) };
+            klog::record(b"KdEnRet", stage, status as u32 as u64,
+                         u64::from(src), u64::from(tgt));
+            unsafe { klog::flush_to_file() };
+            return status;
+        }
@@
-    unsafe { klog::flush_to_file() };
-    let _ = n;
-    NtStatus::SUCCESS.raw()
+    if st < 0 {
+        klog::record(b"KdEnRet", 3, st as u32 as u64, 0, 0);
+    }
+    unsafe { klog::flush_to_file() };
+    if st < 0 { st } else { NtStatus::SUCCESS.raw() }
```

[A] Acquire next while the current path is live, then release current as in the existing loop. Nonnegative empty/end statuses with no pointer terminate normally. If target population fails after source assignment, leave the manager-owned candidate to the caller and return the failure. No existing rollback helper is available. A successful replacement transfers the set. Failed assignment ownership depends on the WDK status, so avoid adding an unconditional release. A separate cleanup audit must distinguish failed creation/add/assignment from empty monitor lists inside the helpers. [Acquire first path](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_vidpntopology_acquirefirstpathinfo), [Acquire next path](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_vidpntopology_acquirenextpathinfo), [AssignSourceModeSet](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_vidpn_assignsourcemodeset).

[A] Review the baseline `KdEnum` c/d and pivot before enabling the hunk. A wrong slot, a rewrite of an unpinned pivot set, or an incompatible fallback may become a visible failure. That is a signal to fix the cause, with measured pivot fields, rather than remap the failure to success. This function is shared by display-only as well as full WDDM. Include empty topology, acquire/release, source failure, target failure, and normal termination in offline checks.

## 5. Reject only topology proven invalid for the full WDDM adapter (defect 1)

[A] `vidpn.rs:168–175` writes TRUE for every non-null args buffer. `dxgk.rs:2267–2273` is the full WDDM wrapper. The WDK requires TRUE for a zero desired handle and accepts empty topology. For a nonempty candidate, evaluate structural routing and whether existing pins can be extended to compatible modes without replacing them. Return invalid-topology status for invalid routing, or success with FALSE when a valid topology cannot be implemented under its constraints. Monitor disconnection alone is not a topology veto. The minimal hunk enforces only the static routing rule for the current single-source, single-target full miniport. An exact pinned-mode feasibility check needs measured pivot/transform fields and a reusable cofunctional feasibility routine. No such helper exists. Keep unknown mode constraints provisional so a valid Extend path can still reach enum. [vidpn.rs](../kernel-wddm/src/dxgk/kmdod/vidpn.rs), [dxgk.rs](../kernel-wddm/src/dxgk.rs), [IsSupportedVidPn](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_issupportedvidpn), [VidPN support criteria](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/determining-whether-a-vidpn-is-supported-on-a-display-adapter).

[A] **VERIFIED-in-repo** for the typed support argument prefix at `dxgk.rs:487–493` and the measured path IDs at `vidpn.rs:7`. **UNVERIFIED** for the callback/interface slot ABI, including query version, GetTopology and topology slots 5/6/8. Probe these with clang-cl. The invalid-topology status is documented as `0xC01E0300`. Expose the existing helper/types only to the parent KMD module and keep the display-only callback unchanged. [NTSTATUS values](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-erref/596a1078-e883-4972-9bbc-49e60bebca55).

```diff
--- a/kernel-wddm/src/dxgk/kmdod/vidpn.rs
+++ b/kernel-wddm/src/dxgk/kmdod/vidpn.rs
@@
-type GetTopologyFn = unsafe extern "system" fn(Pvoid, *mut Pvoid, *mut Pvoid) -> Status;
+pub(in crate::dxgk) type GetTopologyFn = unsafe extern "system" fn(Pvoid, *mut Pvoid, *mut Pvoid) -> Status;
@@
-type FirstPathFn = unsafe extern "system" fn(Pvoid, *mut *const u8) -> Status;
-type NextPathFn = unsafe extern "system" fn(Pvoid, *const u8, *mut *const u8) -> Status;
-type RelPathFn = unsafe extern "system" fn(Pvoid, *const u8) -> Status;
+pub(in crate::dxgk) type FirstPathFn = unsafe extern "system" fn(Pvoid, *mut *const u8) -> Status;
+pub(in crate::dxgk) type NextPathFn = unsafe extern "system" fn(Pvoid, *const u8, *mut *const u8) -> Status;
+pub(in crate::dxgk) type RelPathFn = unsafe extern "system" fn(Pvoid, *const u8) -> Status;
@@
-unsafe fn slot<T: Copy>(iface: Pvoid, idx: usize) -> T {
+pub(in crate::dxgk) unsafe fn slot<T: Copy>(iface: Pvoid, idx: usize) -> T {
@@
-unsafe fn vidpn_interface(ctx: &WddmAdapterContext, h_vidpn: Pvoid) -> Result<Pvoid, Status> {
+pub(in crate::dxgk) unsafe fn vidpn_interface(ctx: &WddmAdapterContext, h_vidpn: Pvoid) -> Result<Pvoid, Status> {
--- a/kernel-wddm/src/dxgk.rs
+++ b/kernel-wddm/src/dxgk.rs
@@
     klog::record(b"IsSupVPn", 0, 0, 0, 0);
-    unsafe { kmdod::vidpn::is_supported_vidpn(miniport_device_context, args.cast()) }
+    use kmdod::vidpn::{slot, vidpn_interface, FirstPathFn, GetTopologyFn, NextPathFn, RelPathFn};
+    const INVALID_TOPOLOGY: NtStatusRaw = 0xC01E_0300_u32 as NtStatusRaw;
+    if args.is_null() || miniport_device_context.is_null() {
+        return NtStatus::INVALID_PARAMETER.raw();
+    }
+    let arg = unsafe { &mut *args };
+    let h_vidpn = arg.h_desired_vid_pn;
+    arg.is_vid_pn_supported = u8::from(h_vidpn.is_null());
+    if h_vidpn.is_null() {
+        return NtStatus::SUCCESS.raw();
+    }
+    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
+    let vp_if = match unsafe { vidpn_interface(ctx, h_vidpn) } {
+        Ok(iface) => iface,
+        Err(st) => return st,
+    };
+    let get: GetTopologyFn = unsafe { slot(vp_if, 1) };
+    let mut topology = core::ptr::null_mut();
+    let mut iface = core::ptr::null_mut();
+    let st = unsafe { get(h_vidpn, &mut topology, &mut iface) };
+    if st < 0 {
+        return st;
+    }
+    if topology.is_null() || iface.is_null() {
+        return INVALID_TOPOLOGY;
+    }
+    let first: FirstPathFn = unsafe { slot(iface, 5) };
+    let next: NextPathFn = unsafe { slot(iface, 6) };
+    let release: RelPathFn = unsafe { slot(iface, 8) };
+    let mut path = core::ptr::null();
+    let st = unsafe { first(topology, &mut path) };
+    if st < 0 {
+        return st;
+    }
+    if path.is_null() {
+        arg.is_vid_pn_supported = 1;
+        return NtStatus::SUCCESS.raw();
+    }
+    let src = unsafe { path.cast::<u32>().read_unaligned() };
+    let tgt = unsafe { path.add(4).cast::<u32>().read_unaligned() };
+    let mut second = core::ptr::null();
+    let st = unsafe { next(topology, path, &mut second) };
+    unsafe { release(topology, path) };
+    if st < 0 {
+        return st;
+    }
+    let extra = !second.is_null();
+    if extra {
+        unsafe { release(topology, second) };
+    }
+    if src != 0 || tgt != 0x100 || extra {
+        klog::record(b"KdSupChk", u64::from(src), u64::from(tgt), u64::from(extra),
+                     INVALID_TOPOLOGY as u32 as u64);
+        return INVALID_TOPOLOGY;
+    }
+    arg.is_vid_pn_supported = 1;
+    NtStatus::SUCCESS.raw()
```

[A] Confirm the baseline only exposes source 0 and target 0x100 on this full adapter before enabling. Test null and empty VidPN, a valid single path, wrong endpoints, and a second path. Check that CCD Extend still reaches enum for the real pair. A future multi-output adapter needs routing derived from its enumerated sources and targets before enabling this single-path rule there. The failure tag should be bounded if repeated rejections occur. Record actual return statuses and CCD readback together to distinguish topology rejection from missing pins or timing failure.
