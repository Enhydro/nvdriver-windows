# UMD hang audit: explorer.exe Application Hang 1002 (desktop visible, mouse works)

Evidence: `[A]` static analysis of this tree, `[D]` recorded docs/HANDOFF
observations. Offline only — no guest actions were taken for this audit.
Incident shape: desktop is visible, mouse works, `explorer.exe` reports
Application Hang (event 1002), no bugcheck, no TDR.

## How the UMD reaches DWM/explorer (deployment reality)

- The tracked INF template registers the **stock** UMD names and ships no
  UMD: `InstalledDisplayDrivers = "nvwgf2umx" x4` and
  `UserModeDriverName = "nvwgf2umx.dll" x4`
  (`packaging/inf/nvdriver_wddm.inf:155-156`), `OpenGLDriverName =
  "nvoglv64.dll"` (:157), while `CopyFiles` copies only
  `nvdriver_wddm.sys` (:142-146). `[A]`
- The clean-room UMD (`nvdriver_umd64.dll`, sole export
  `OpenAdapter10_2`, `umd/nvdriver-umd/src/lib.rs:37`) reaches the guest
  only through the staging flow: `tools/package_driver.ps1 -IncludeUmd`
  copies `target\umd\nvdriver_umd64.dll` and rewrites the staged INF via
  `tools/stage_umd_inf.py` (package_driver.ps1:55-66). `[A]`
- `tools/vfio/gate-and-package.sh` passes `-IncludeUmd` only when that DLL
  already exists on the VM builder (:47-57), and its sync step does **not**
  sync `umd/` sources (only `src/nvidia`, `src/common`, `kernel-wddm`,
  `tools/build_sys.ps1`). A plain package therefore silently reverts the
  registry to `nvwgf2umx.dll`. This trap already fired once: with the UMD
  entries missing, dwm crash-looped (35 APPCRASH/2 min, `[D]` HANDOFF #160).
  The warp-delegate DLL must be built once via
  `build-umd-and-cpl.sh --umd --warp-delegate` for the staged package to
  contain it (`[D]` HANDOFF Step 4 / #160 notes).
- Which DLL was actually deployed is invocation-dependent:
  `tools/build_umd.ps1:42` enables the `warp-delegate` cargo feature only
  with `-WarpDelegate`; the default build is the baseline scaffold whose
  `OpenAdapter10_2` populates the in-tree tables (`adapter.rs`,
  `device.rs`, `dxgi.rs`, `ddi_state.rs`). With the feature, OpenAdapter
  delegates to inbox `d3d10warp.dll` (`warp_delegate.rs:19-60`). `[A]`
- Processes that load the UMD are per-process: `dwm.exe` (composition),
  `explorer.exe`, `SearchHost`, `ShellExperienceHost`,
  `StartMenuExperienceHost` (each shell respawn created a D3D11 device and
  issued WARP escapes, `[D]` HANDOFF #161 RESULT). A UMD/KMD stall in any
  of them presents as that process hanging while the kernel/input path
  stays alive — consistent with the incident shape. `[A]/[D]`

## Ranked hypotheses

### H1. `DxgkDdiGetScanLine` nested spinlock self-deadlock — FIXED

`dxgk_ddi_get_scan_line` (`kernel-wddm/src/dxgk.rs:2764`, introduced in
`5088d71` P-Spark-12) acquired `ctx.state_lock` in an outer `_guard` held
for the whole call and **again** in an inner block. `state_lock` is a
non-reentrant `KeAcquireSpinLockRaiseToDpc` (`kernel-wddm/src/sync.rs:42`),
so the first `GetScanLine` call spins forever at `DISPATCH_LEVEL` on the
calling thread. GetScanLine is called by DXGI/DWM for vsync waits and
composition timing, so the first such call wedges dwm.exe or whichever
shell process creates a D3D11 device first: last frame stays on screen,
mouse/kernel input on other CPUs keeps working, no bugcheck (a spinlock
acquire has no timeout), no TDR (no GPU work is pending). This matches
every observed symptom. Other `lock_raise_to_dpc` sites in `dxgk.rs` were
checked: they drop or block-scope the first guard before re-acquiring
(e.g. :2863 `drop(_guard)`, :6007 block scope), so GetScanLine was the
unique nested case.

Fix: commit `4e66838` (outer acquire removed; the inner block already
locks for the computation). Host check (`cargo check
--no-default-features`) shows only the known unwinding-panics error.
`[A]`

### H2. `DxgkDdiPresentToHwQueue` stub drops presents and fences — diagnostic added

`dxgk_ddi_present_to_hw_queue` (`dxgk.rs:4050`) returned `SUCCESS` doing
no flip or fence work. Hw-queue creation/submission/signal exist
(`dxgk_ddi_create_hw_queue` :4569, `dxgk_ddi_submit_command_to_hw_queue`
:4627, `dxgk_ddi_signal_monitored_fence`), but a present taken through
this DDI is silently dropped: if DWM/WARP presents via hw-queues
(WDDM ≥2.4), the present's monitored fence never advances for that flip
and the waiting composition thread blocks indefinitely — again with the
desktop frozen on the last frame and no GPU fault. The legacy
`dxgk_ddi_present` (:3987) at least advances a NOP DMA buffer
(`advance_dma_nop` :3975) before returning SUCCESS.

Whether the incident path uses hw-queue presents is not established
offline. Commit `ca755bc` adds a rate-limited `PresHwQ` klog record to
the stub (no behavior change): the next guest boot's klog shows whether
this DDI is called at all. If it is, returning a defined error (or
implementing the flip/fence) is the follow-up; silently succeeding is
the worst option. `[A]`

### H3. Wrong/no UMD shipped (INF staging fragility) — report-only fix below

Depending on how the last package was produced, the guest registry can
name (a) `nvwgf2umx.dll` — the stock NVIDIA UMD, not shipped by our INF
and, if present on the VM from a stock install, a real NVIDIA UMD
speaking NVIDIA private formats to our KMD; or (b) no loadable UMD at
all. Precedent (a/b) is the #160 dwm crash-loop (`[D]` HANDOFF:253).
The gate script's `PACKAGE_UMD=` summary line and the guest registry
values (`InstalledDisplayDrivers`, `UserModeDriverName`) distinguish the
cases read-only. `[A]/[D]`

### H4. Baseline scaffold UMD deployed instead of warp-delegate

If the deployed DLL was built without `-WarpDelegate`, DWM/explorer load
our scaffold: `dxgi_present` only records into an in-memory stream and
returns `S_OK` submitting nothing to the GPU
(`umd/nvdriver-umd/src/ddi_state.rs:628-639`, header: "Nothing is
submitted to a GPU"); most device slots are `ddi_stub` returning 0
(`S_OK`) without writing outputs (`device.rs:15-17`), the rest
`E_NOTIMPL` via `ddi_unsupported` (`device.rs:248-284` overrides);
`pfnBlt`/`pfnPresent1` are `E_NOTIMPL` stubs (`dxgi.rs:31-51`);
`pfnFlush` is the S_OK stub. A runtime that believes `Present` succeeded
but gets no completion/fence progress can block or spin-retry in DWM.
The baseline UMD contains **no** D3DKMT/escape submission calls at all
(grep: no `Escape`/`D3DKMT` in `device.rs`/`adapter.rs`/`ddi_state.rs`),
so the KMD-side NVDU/NVSA/NVSB envelope validator
(`dxgk_ddi_escape`, `dxgk.rs:5569`) is unreachable from our own UMD —
all real UMD↔KMD traffic in the deployed configuration is WARP's
standard D3DKMT calls plus MSCB escapes (`docs/UMD_D3D11_CONTRACT.md` §9).
`[A]`

### H5. UMD `panic="abort"` defeated every `catch_unwind` — FIXED

Every FFI entry wraps its body in `catch_unwind(...).unwrap_or(E_FAIL)`
(e.g. `adapter.rs:24`, `device.rs` create paths), but
`umd/nvdriver-umd/Cargo.toml` pinned `panic = "abort"` in both profiles,
under which `catch_unwind` can never catch: any panic in a UMD callback
executed inside dwm.exe/explorer.exe would abort the host process. Fix:
commit `44f21ef` drops the abort pin (unwind default on Windows x64
SEH), renames the audit expectation to `manifest_release_panic_unwind`
(`tools/audit_umd_abi.py`, parity fixture, regenerated
`docs/UMD_ABI_AUDIT.md`), and adds a host regression test
(`panic_guards_actually_catch`, `lib.rs` tests) proving a probe panic is
caught as `Err`. `[A]/[V]`

### H6. WARP↔KMD contract gaps (stall-by-retry, not clean failure)

`dxgk_ddi_escape` answers exactly four WARP MSCB shapes via
`warp_mscb_escape` (`dxgk.rs:5536-5567`; exact-size/dword matches) and
returns `STATUS_NOT_SUPPORTED` for everything else non-NVIDIA
(:5569+). Historically WARP `CreateDevice` against this KMD failed with
`E_OUTOFMEMORY`/`E_INVALIDARG` (node ordinal `0x57` via
`pfnCreateContextCb`, `[D]` HANDOFF:275,285) — errors, not hangs, but a
shell process retrying device creation loops WARP escapes continuously.
`QueryAdapterInfo` answers WARP's UMDRIVERPRIVATE probe with the BRD
values `{2, 0x3200, 1}` (`dxgk.rs:3017+17`). If a future WARP shape
appears, the symptom to expect is a creation retry loop (klog
`ForeignEs`), not a wedged fence. `[A]/[D]`

### H7. Baseline UMD table hazards (latent, lower rank)

- `create_device_inner` unconditionally fills the 18-slot DXGI 1.3 table
  (`device.rs:376`, `dxgi.rs:27-51`); the 7-slot base filler exists but
  is `#[cfg(test)]`-only. On Windows 10/11 the runtime allocates the 1.3
  table, so this is expected-safe there, but the args carry no table-size
  field to verify against — a smaller allocation would be heap
  corruption in dwm/explorer. `[A]`
- `ddi_stub` returns `S_OK` for `pfnQueryGetData` etc. without writing
  output data (`device.rs:15-17`); a runtime consuming the unwritten
  buffer can spin on garbage. `[A]`
- Device registry is a global 4-slot mutex table (`ddi_state.rs:41-73`);
  `register` fails `E_FAIL` beyond 4 live devices per process. Unlikely
  for dwm/explorer, listed for completeness. `[A]`
- No unbounded wait/spin/Sleep exists in the UMD sources (grep: no
  `Sleep`/`WaitFor`/`loop` in `umd/nvdriver-umd/src/*.rs`); all blocking
  in the deployed (warp) configuration is inside WARP's own D3DKMT calls
  into our KMD DDIs above. `[A]`

## Recommendation: ship no UMD until the warp path is proven (report-only, NOT applied)

Until H1's fix is VM-verified and H2's klog shows hw-queue presents are
not taken (or are implemented), the safest deployment is **no UMD for
this adapter**, so DWM falls back to the Microsoft Basic Render Driver
(BRD) for composition and presents reach the KMD through the legacy
path that the #152–#169 boots already exercised.

Exact INF change (in `packaging/inf/nvdriver_wddm.inf`, reverted/staged
flow must agree): delete lines 155-156

```
HKR,, InstalledDisplayDrivers,           0x00010002, "nvwgf2umx",...
HKR,, UserModeDriverName,                0x00010002, "nvwgf2umx.dll",...
```

and line 157 (`OpenGLDriverName = "nvoglv64.dll"`), and make
`tools/vfio/gate-and-package.sh` package with `NV_NO_UMD=1` semantics by
default (never `-IncludeUmd`) until re-enabled deliberately. No UMD
registration is the standard shape for a display-only KMDOD; there is no
inbox "basic" UMD name to substitute.

Consequences: `[A]` DWM composes via BRD and presents through the KMD
legacy Present/blt path; D3D11 device creation on this adapter fails
over to the runtime's WARP/BRD fallback in apps instead of loading a
scaffold/stub UMD that reports success for work it never submits; CUDA
and kernel-driver display paths are unaffected (they do not use this
UMD); hardware D3D11 acceleration on this adapter remains unavailable —
which is already true today (H4: the baseline submits nothing, and the
warp path is unproven per H2/H6). This change is **reported only**; it
has not been applied to the INF or packaging scripts.

## Verification steps for the next guest boot (read-only)

1. Registry: `InstalledDisplayDrivers` / `UserModeDriverName` values for
   the adapter; loaded modules of dwm.exe/explorer.exe
   (`nvdriver_umd64.dll` vs `nvwgf2umx.dll` vs none).
2. klog: `PresHwQ` records (H2 taken?), `WarpEsc`/`ForeignEs` counts
   (H6 retry loop?), `DdiPres*` (legacy presents flowing?).
3. With `4e66838` installed: first `GetScanLine` no longer wedges its
   caller (H1 gone by construction); watch for the `ScanDiv`
   transition records instead of a frozen thread.

## Fixes applied by this audit

- `4e66838` — GetScanLine nested spinlock deadlock removed (H1). `[A]`
- `44f21ef` — UMD panic profile unwind; catch_unwind guards effective;
  audit expectation renamed; host regression test (H5). `[V]`
- `ca755bc` — rate-limited `PresHwQ` klog in the PresentToHwQueue stub;
  diagnostic only, no behavior change (H2). `[A]`
- INF "ship no UMD" change: **not applied** (recommendation above).
