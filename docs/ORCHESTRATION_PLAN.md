# `nvdriver-windows` Automated Orchestration Plan

Central orchestration control plane for driving `nvdriver-windows` to a working pure-Rust Windows WDDM driver with full NVIDIA driver parity and a pure-Rust Windows Control Panel (`apps/nvdriver-cpl`).

---

## 1. Active Thread Roster & Fixed Ownership

| Role | Thread ID | Model / Provider | Thread Link | Owned Scope |
|---|---|---|---|---|
| **Orchestrator** (took over 2026-12-10 after the previous one, `ecf2f9dc-7267-4607-9629-c1d77bd1cb77`, hit its usage limit) | `75ef0556-c23b-4e72-9a1b-a2b472b2a7d2` | `claude-sonnet-5-5` (`claudeAgent`) | `[Resume as Task Orchestrator](t3-thread://v2/e31b91a4-c978-461f-9f3d-30026427ad9d/75ef0556-c23b-4e72-9a1b-a2b472b2a7d2)` | Dispatch, review, git staging/commits, `docs/ORCHESTRATION_PLAN.md`, schedule management |
| **Claude (KMD / VFIO Lead)** | `016dbb2f-0053-4e28-a530-32883f64e793` | `claude-sonnet-5-5` (`claudeAgent`) | `[Coordinate AI Tools to Finish Project](t3-thread://v2/e31b91a4-c978-461f-9f3d-30026427ad9d/016dbb2f-0053-4e28-a530-32883f64e793)` | `kernel-wddm/**`, `HANDOFF.md`, `tools/**` (when assigned), VFIO VM build/deploy/KDNET (`vm-debugger`, `vm-target`) |
| **ChatGPT (ABI / Specs / Control Panel Lead)** | `1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5` | `gpt-6-luna` (`codex`) | `[Fix Driver Blinking and Operation](t3-thread://v2/e31b91a4-c978-461f-9f3d-30026427ad9d/1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5)` | WDK/REA contract specs (`docs/**` as assigned), Control Panel (`apps/nvdriver-cpl/**`), shared ABI/core (`src/common/abi/**`, `src/nvidia/**`) only when Claude is not running `gate-and-package.sh` |
| **OpenCode (Hygiene Tools, Parity Tests & Scoped Audits)** | `5c4eebff-77c6-4ab0-aec0-f06fe24d2dad` | `opencode/muse-ember-1.1-free` (`opencode`, free tier; fallback `opencode/deepseek-v4.1-flash-free` if needed) | `[Gemini Agent Control](t3-thread://v2/e31b91a4-c978-461f-9f3d-30026427ad9d/5c4eebff-77c6-4ab0-aec0-f06fe24d2dad)` | Well-scoped, deterministic tasks in `tools/check_inf_hygiene.py`, `tests/parity/**`, targeted single-file audits, and packaging/test utilities |

---

## 2. Collision Prevention & `AGENTS.md` Compliance Rules

### Workspace & Concurrency Safety
1. **Strict non-overlapping file paths per cycle:** No two agents ever edit the same file or overlapping directories in the same cycle.
2. **Orchestrator-only local Git operations (STRICT LOCAL-ONLY POLICY):** Workers NEVER run `git add`, `git commit`, `git checkout`, `git reset`, `git push`, `gh`, or create PRs/gists/remote uploads. **NEVER run `git push`, NEVER open PRs/issues, and NEVER upload or publish anything to the internet/remote** — everything stays strictly local. Only the Orchestrator stages and commits verified slices locally using `git -c user.name="nvdriver-orchestrator" -c user.email="orchestrator@nvdriver.local" commit -m "..."` to prevent `.git/index.lock` races and cross-contamination.
3. **No worker subagents & low-cost model discipline:** Workers NEVER spawn subagents (preserves low token burn on `claude-sonnet-5-5`, `gpt-6-luna`, and `opencode/muse-ember-1.1-free` and keeps all activity visible to the Orchestrator). OpenCode receives focused, bounded, easily verified tickets sized to what it handles reliably.
4. **No `src/nvidia/**` edits during VM builds:** ChatGPT must NEVER modify `src/nvidia/**` or `kernel-wddm/**` while Claude is running `tools/vfio/gate-and-package.sh` (which tars `src/nvidia/src` and `kernel-wddm` to `vm-debugger`).
5. **Isolated Control Panel target directory:** ChatGPT uses `CARGO_TARGET_DIR="$PWD/target/cpl"` (gitignored under `/target/`) for `apps/nvdriver-cpl` so builds never contend with the root `target/`.
6. **Zero external crates:** The repository uses zero third-party `crates.io` dependencies (`Cargo.lock` contains only `nv-win-abi` and `nv-win-core`). `apps/nvdriver-cpl` must also use zero third-party dependencies (`std` + path dependency `nv-win-abi` + direct Win32/WDDM FFI under `#[cfg(windows)]`).

### Mandatory `AGENTS.md` Engineering Invariants
- **7-step REA-first loop:** Plan with REA / WDK contract before implementing; never guess struct layouts, offsets, IRQLs, `NTSTATUS`/`NV_STATUS`, or register sequences; treat reference projects as strictly read-only; maintain strict clean-room boundaries (no proprietary binaries, firmware blobs, SDK headers, or decompiled code committed).
- **100% Pure Rust (`#![no_std]` for kernel/core):** Zero C/C++ driver code. Keep `unsafe` strictly confined to thin WDK FFI, MMIO/DMA, IRQ, or Win32 FFI boundaries.
- **Strict evidence tagging:** Label every finding and verification claim strictly with `[T]` / `[O]` (observed stock driver), `[A]` / `[D]` / `[E]` (static analysis / disassembly / emulation), `[V]` (offline unit / mock / PE hygiene gate), `[VM]` (disposable VFIO Windows VM execution), or `[H]` (bare-metal silicon execution). Never claim unrun verification.
- **Machine & VM safety:** Never reboot or modify bare-metal host boot/Secure Boot/BitLocker settings. Test only inside disposable VFIO Windows VMs (`vm-debugger`, `vm-target`). Update `HANDOFF.md` BEFORE every VM deploy. Treat timeouts, TDR hangs, or bugchecks as immediate stop signals.

---

## 3. 4-Phase Master Roadmap

### Phase 1 — Live WDDM Desktop & Display Bring-up *(Active)*
- **`P1-1` (Cycle 1 — Claude, `done` `[A]`/`[V]`/`[VM]` local commit `4ad7998`):**
  - Measured #150 (`NtUserSetDisplayConfig` 1..3/min after cold boot vs 10+/60s on #149), proved `STATUS_ALREADY_COMPLETE = 0xFF` in WDK `ntstatus.h`, patched `dxgk_ddi_query_connection_change` + capped `QryConnC`, passed gate (`952 B` stack), updated `HANDOFF.md`, and deployed #151 (`Status OK`). Observed `QryConnC` fired once; in-place reload triggered `23..29/min` applies (fair cold-boot A/B moved to `P1-3`).
- **`P1-2` (Cycle 1 — ChatGPT, `done` `[A]` local commit `653807a`):**
  - Authored `docs/DISPLAY_SCANOUT_CONTRACT.md` with repo-verified paging/Present/MPO3 offsets, documented IRQL/CPU-mapping invariants, and explicit unverified WDK layout flags for Cycle 2 desktop scanout.
- **`P1-3` (Cycle 2 — Claude, `done` `[VM]`/`[A]`/`[V]` local commit `a2b152f`):**
  - Cold-boot #151 A/B `NtUserSetDisplayConfig` verification on `vm-target` (flat vs #150), enabled LocalDumps on `vm-target` and analyzed `dwm.exe` full dump via `cdb` on `vm-debugger` (`[VM]` proved blink root cause: `dwm.exe` crash-loops every 2–4 s at `dwmcore!CD3DDevice::CreateD3D11Device+0x1b6` with `0x889800b3` `"DWM failed to create an nVidia graphics device"` because zero NVIDIA UMD DLLs exist on `vm-target`), captured #152 Present/paging decode, and gated #153 refined decode build (`c696a762...`).
- **`P1-4` (Cycle 3 — ChatGPT, `done` `[A]` local commit `d7d29f7`):**
  - Authored `docs/DWM_BLINK_ROOT_CAUSE.md`: WDK/repo audit confirming `FlipCaps = 0x2` (`FlipOnVSyncMmIo`) contradiction with stubbed present/scanout, zeroed `PresentationCaps`, placeholder type-3 VSync `0x1000`, missing `CheckMultiPlaneOverlaySupport3`, and Build #153 ordering.
- **`P1-4b` (Cycle 7 — OpenCode, `done` `[A]`/`[V]` local commit `1af9b2b`):**
  - Built `tools/audit_display_ddis.py` + `tests/parity/test_audit_display_ddis.py` + `docs/DISPLAY_DDI_AUDIT.md` extracting all 35 display/VSync/Present/Flip/MPO DDI slots (all 35 wired, 0 null), confirming `0` display VSync `DxgkCbNotifyInterrupt` call sites and `WDDMVersion` mismatch (`0x2600` in caps vs `0x2400` query); verified `53/53` parity unit tests OK.
- **`P1-5` (Cycle 3 — Claude, `done` `[VM]`/`[A]` local commit `7fca431`):**
  - Disassembled `dwmcore!CD3DDevice::CreateD3D11Device` via `cdb` on `vm-debugger` (`C:\dwm.dmp`): `[rsp+0x50]` holds `0x887A0004` (`DXGI_ERROR_UNSUPPORTED`) from `D3D11CreateDevice(our adapter, UNKNOWN)` with zero WARP fallback, fail-fasting to `0x889800B3` (`0x10DE`). Searched WDK `10.0.26100.0` `d3dkmddi.h` and found no Full-WDDM WARP composition escape hatch (Branch B selected). Authored `docs/UMD_D3D11_CONTRACT.md` (`[A]`) and cleaned up `C:\dumps` + `LocalDumps\dwm.exe` on `vm-target` (`§0a139`).
- **`P1-6` (Cycle 4 — Claude, `done` `[A]`/`[V]`/`[VM]` local commit `1f193ad`):**
  - Measured complete WDK `10.0.26100.0` x64 UMD `sizeof`/`offsetof` layouts via `clang-cl` on `vm-debugger` (`docs/UMD_D3D11_CONTRACT.md` §6–§8: `D3D11DDI_DEVICEFUNCS` = 150 pointers / `0x4B0` B, `D3D10DDIARG_CREATEDEVICE` `0x58` B, `DXGK_DRIVERCAPS` `0x250` B), confirmed `d3d10warp!OpenAdapter10_2` lenient open path, proved #153 `FlipCaps = 0` triggers `CM_PROB_FAILED_POST_START`, and gated + deployed #154 (`WddmDeviceCaps = 0x2600`, `FlipCaps = 0x2`, SHA-256 `a5551a57...`, `largest_stack` 952 B, `RTX 3070 = OK / CM_PROB_NONE`).
- **`P1-7` (Cycle 5 — ChatGPT, `done` `[A]`/`[V]` local commit `ff81f7b`):**
  - Scaffolded standalone zero-dep pure-Rust clean-room D3D11 UMD crate `umd/nvdriver-umd/` (`nvdriver_umd64.dll`) implementing exact clang-measured WDK `10.0.26100.0` x64 UMD structs (`docs/UMD_D3D11_CONTRACT.md` §6) with `size_of`/`offset_of!` proofs, exported `OpenAdapter10_2`, all 150 `D3D11DDI_DEVICEFUNCS` + `DXGI_DDI_BASE_FUNCTIONS` / `DXGI1_3_DDI_BASE_FUNCTIONS` populated safely, opt-in `warp-delegate` feature (`LOAD_LIBRARY_SEARCH_SYSTEM32` + `d3d10warp.dll`), and Linux validation passing (`CARGO_TARGET_DIR="$PWD/target/umd"` `fmt`, `clippy -D warnings`, `3/3` default + `3/3` `--features warp-delegate` tests, `cargo tree` zero external deps). Windows MSVC PE gate + live WARP test queued for `P1-10` on `vm-debugger`/`vm-target`.
- **`P1-8` (Cycle 5 — Claude, `done` `[A]`/`[V]`/`[VM]` local commit `6e5a761`):**
  - Disassembled `d3d10warp` `CreateDevice` / `CreateResource` / `Present` (`pfnAllocateCb`/`pfnLock2Cb`/`pfnPresentCb`/`pfnEscapeCb` + `0x130`-byte `PRAK` block) via `cdb` on `vm-debugger` (`docs/UMD_D3D11_CONTRACT.md` §9); captured Build #154 live klog (`PgUpd0/1` real 1000-page updates + `PageAddress` = PFN; `PresAs` VA `0x418000`; `KdVsync` 60 Hz timer firing >=600 ticks); built `nvdriver-cpl.exe` natively on `vm-debugger` (`fmt`, `clippy -D warnings`, `18/18` Windows tests, SHA-256 `797f627c...`) and verified live admin IOCTL smoke test (`info`, `telemetry`, `display list` exit `0` with app-local `VCRUNTIME140.dll`), exposing GB202 `"RTX 5090, 32768 MiB"` identity mismatch on the RTX 3070 target (`HANDOFF.md` §0a141).
- **`P1-9` (Cycle 6 — Claude, `done` `[A]`/`[V]`/`[VM]` local commit `0adda21`):**
  - Hardened KMD UMD/WARP prerequisites (`DxgkDdiEscape` clean `STATUS_NOT_SUPPORTED` + `ForeignEs` klog on non-`NVDA`/`NVWN` escapes, `DxgkDdiCreateAllocation` `ForeignAl` CPU-visible sysmem placement for foreign/`PRAK` data, audited `DxgkDdiCreateContext`, added `PresAd0` entry-0 log proving Blt dst VA `0x30000` isn't in list indices 0–2 at 24-B stride); wired GA104 live identity (`"NVIDIA GeForce RTX 3070"`), BAR0 `0x1183a4` VRAM read + 8 GiB fallback, and `IoGetDeviceProperty` PCI BDF; gated Build `#155` (`3478ecc3...`, `952 B` stack, `118` core + `8` ABI tests) and deployed healthy (`RTX 3070 = OK / CM_PROB_NONE`); verified standalone `+crt-static` `nvdriver-cpl.exe` (`fc51db70...`) in clean `C:\cplclean` (zero `vcruntime140.dll`, exits `0`, reports `"NVIDIA GeForce RTX 3070"`, `8192 MiB`, `0000:01:00`) (`HANDOFF.md` §0a142).
- **`P1-11` (Cycle 22 — ChatGPT, `done` `[A]` local commit `3520751`):** read-only research `docs/DISPLAY_FLICKER_ANALYSIS.md` — why the display still flickers after dwm stopped crashing (`SetVis` repeating).
- **`P1-10` (Cycle 7 — Claude, `done` `[O]`/`[A]`/`[V]`/`[VM]` local commit `138d769`; #159-#161 `D3D11CreateDevice` = S_OK, dwm stable, flicker remains — explorer/shell hosts crash-loop `0xc0000005` in `ucrtbase`, `SetVis` always FALSE):**
  - Build pure-Rust `nvdriver_umd64.dll` (`umd/nvdriver-umd/`) on `vm-debugger` (`--umd`, then `--umd --warp-delegate --package-umd`, no `--cpl`), pass `tools/check_umd_module.py` PE gate, update `HANDOFF.md`, deploy `-IncludeUmd` Build `#155` + `nvdriver_umd64.dll` to `vm-target` with `kd` active, and run the first live 60 s blink-kill / DWM `D3D11CreateDevice` experiment (capturing exact `ForeignEs` / HRESULT / klog or crash trace on `vm-debugger`).

### Phase 2 — Full NVIDIA Windows Driver Parity
- **`P2-1`:** Full WDDM display parity (MPO3 direct flip, VRR/G-Sync, HDR/colorimetry, multi-monitor hotplug, DP-AUX, HDMI audio, sleep/resume, TDR recovery).
- **`P2-2`:** Full Ampere (RTX 3070) live workload parity (CUDA, D3D12, Vulkan, OpenGL, NVDEC, unlocked NVENC, `nvidia-smi` 0 `ERR!`) alongside Blackwell (RTX 5090), plus Pre-GSP (`GM200`/`GP102`/`GV100`) & multi-gen parity audit (`docs/PARITY_AND_UNLOCKS.md`).
- **`P2-3a` (Cycle 2 — OpenCode, `done` `[A]`/`[V]` local commit `a6750ef`):**
  - Built executable Python 3 CLI (`tools/audit_wddm_stubs.py`), generated machine-verified stub/PCI-ID inventory (`docs/WDDM_STUB_INVENTORY.md`: 90 DDI handlers — 56 `implemented`, 22 `trivial_noop`, 9 `logging_or_partial`, 3 `not_supported`; 16/95 INF PCI IDs matched, 79 missing), and verified 19/19 parity tests (`tests/parity/test_audit_wddm_stubs.py`).

### Phase 3 — Native Pure-Rust Windows Control Panel (`apps/nvdriver-cpl`)
- **`P3-1` (Cycle 1 — ChatGPT, `done` `[A]`/`[V]` local commit `653807a`):**
  - Authored `docs/CONTROL_PANEL_SPEC.md` and scaffolded standalone zero-dep pure-Rust `apps/nvdriver-cpl/` (`backend`, `profiles`, `display`, `cli`, `MockBackend`, fail-closed `WinBackend`); passed `11/11` unit tests, `clippy -D warnings`, `rustfmt`, and `cargo tree` zero third-party deps.
- **`P3-2` (Cycle 2 — ChatGPT, `done` `[A]`/`[V]` local commit `182e3ca`):**
  - Added `src/win_ccd.rs` (read-only Windows CCD topology/color/HDR queries via `user32.dll` FFI + Linux-tested decoders), `--profile-file` CLI persistence, and `src/gui.rs` (`nvdriver-cpl gui` Win32 UI + Linux-tested view-model structs); updated `docs/CONTROL_PANEL_SPEC.md` (`17/17` unit tests, `clippy -D warnings`, `rustfmt`, `cargo tree` zero external deps).
- **`P3-3` (Cycle 4 — ChatGPT, `done` `[A]`/`[V]` local commit `88aaf63`):**
  - Added typed `Wire` codecs in `src/common/abi/src/wddm.rs` (`KMD_GET_PCI_LOCATION`, `KMD_QUERY_NVENC_CAPS`, `KMD_QUERY_REBAR_STATE`, `KMD_QUERY_TCC_MODE`, `KMD_NVML_QUERY_POWER_STATE`, extended `KMD_CUDA_GET_P2P_CAPS` layout tests), wired live read-only queries into `apps/nvdriver-cpl/src/{backend,cli,gui}.rs`, and updated `docs/CONTROL_PANEL_SPEC.md` (`8/8` `nv-win-abi` tests, `18/18` `nvdriver-cpl` tests, `clippy -D warnings`, `rustfmt`, zero external deps).
- **`P3-4` (Cycle 6 — ChatGPT, `done` `[A]`/`[V]` local commit `12863d7`):**
  - Added zero-dependency `--json` CLI output (`src/json.rs` + `src/cli.rs`), clean-room typed NVIDIA 3D settings schema & profile operations (`schema`, `reset`, `export`, `import`, `diff` preserving INI v1 + custom keys), and Win32 GUI enhancements (`NavPage::Tuning`, multi-adapter selection, interactive profile editor helpers, `WM_TIMER` 1000 ms refresh); updated `docs/CONTROL_PANEL_SPEC.md` (`CARGO_TARGET_DIR="$PWD/target/cpl"` `fmt`, `clippy -D warnings`, `23/23` tests, `cargo tree` zero external deps).
- **`P3-5` (Cycle 7 — ChatGPT, `done` `[A]`/`[V]` local commit `efb48b6`):**
  - Upgraded `--json` CLI to structured typed domain JSON fields (`info`, `telemetry`, `display`, `profiles`, `unlocks`, `tuning`), added `profiles preset <balanced|performance|quality|low_latency>` + read-only `display check` mode-plan validator, wired interactive Win32 GUI buttons (`Next Adapter`, `Refresh Now`, `Auto-Refresh`, `Profiles` editor controls), and updated `docs/CONTROL_PANEL_SPEC.md` (`CARGO_TARGET_DIR="$PWD/../../target/cpl"` `fmt --check`, `clippy -D warnings`, `27/27` tests, `cargo tree` zero external deps).
- **`P3-6` (Cycle 8 — ChatGPT, `done` `[A]`/`[V]` local commit `fbd7f4f`):**
  - Added fixed-layout `#![no_std]`/`#![forbid(unsafe_code)]` wire codecs (`KMD_QUERY_FEATURE_MASK` 12 B, `KMD_QUERY_WDDM_CAPS` 4 B, `KMD_CUDA_GET_API_VERSION` 4 B) with size/offset/roundtrip proofs (`8/8` `nv-win-abi` tests) and wired live/mock escape queries (`FeatureMask`, `WddmCaps`, `CudaApiVersion`, `P2pCaps`) into `apps/nvdriver-cpl/src/{backend,cli,gui,json}.rs` (`27/27` CPL tests, `fmt`/`clippy -D warnings`, zero external deps; `KMD_CUDA_QUERY_ENGINE_CAPS` documented as opaque beyond first dword).
- **`P3-7` (Cycle 9 — ChatGPT, `done` `[A]`/`[V]` local commit `839ae5e`; Windows-only CCD/GUI FFI not built on Windows):**
  - Add clean-room diagnostic bundle export (`nvdriver-cpl diag [--out <path>] [--json]`), per-app 3D profile resolution (`profiles effective <app>`, `profiles list-apps`), testable `CcdApplier` / `DisplayApplyGuard` rollback (`display apply ... [--confirm]`), GUI actions/view-models, and append `§10 DCH DriverStore UMD Registration Contract` to `docs/UMD_D3D11_CONTRACT.md` + update `docs/CONTROL_PANEL_SPEC.md`.

### Phase 4 — Packaging, Installer & End-to-End Parity Verification
- **`P4-1` (Cycle 1 — OpenCode, `done` `[V]` local commit `0fd534d`):**
  - Built zero-dependency Python 3 INF hygiene validator (`tools/check_inf_hygiene.py`, 5/5 checks PASS) and unit test suite (`tests/parity/test_inf_hygiene.py`, 9/9 tests OK) verifying clean-room compliance, required WDDM INF sections, valid `DriverVer`, valid non-duplicate `PCI\VEN_10DE&DEV_xxxx` hardware IDs, and `CopyFiles`/`[SourceDisksFiles]` consistency.
- **`P4-2` (Cycle 3 — OpenCode, `done` `[A]`/`[V]` local commit `6c5dc13`):**
  - Fixed mojibake comment on line 28 of `packaging/inf/nvdriver_wddm.inf`, added all 79 missing `src/nvidia/src/` `PCI\VEN_10DE&DEV_xxxx` IDs (95/95 matched, 0 missing, 0 extra), regenerated `docs/WDDM_STUB_INVENTORY.md`, and passed `5/5` INF hygiene + `20/20` parity unit tests.
- **`P4-3` (Cycle 4 — OpenCode, `done` `[A]`/`[V]` local commit `34e546a`):**
  - Built unified offline parity scorecard CLI (`tools/run_offline_parity_checks.py`, `5/5` passed / `1` skipped `--skip-cargo`), tests (`tests/parity/test_offline_parity_checks.py`, `26/26` total parity tests OK), and prioritized 34-stub DDI burn-down checklist (`docs/PARITY_CHECKLIST.md`: 6 P0, 19 P1, 9 P2).
- **`P4-4` (Cycle 5 — OpenCode, `done` `[V]` local commit `497ecc3`):**
  - Built stock-vs-`nvdriver` capture parity differ (`tools/diff_parity_capture.py`), unit tests (`tests/parity/test_diff_parity_capture.py`, `35/35` total parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` 5/5 passed), and Windows Control Panel build script (`tools/build_cpl.ps1`).
- **`P4-5` (Cycle 6 — OpenCode, `done` `[V]` local commit `1a351c6`):**
  - Added additive `[switch]$IncludeCpl` to `tools/package_driver.ps1`, wired `diff_parity_capture.py` into `tools/replay_parity_suite.ps1`, and created `tools/check_provenance_and_scripts.py` + `tests/parity/test_provenance_and_scripts.py` (`6/6` provenance/host-safety checks PASS, `46/46` parity unit tests OK).
- **`P4-6` (Cycle 8 — OpenCode, `done` `[A]`/`[V]` local commit `614e072`):**
  - Wired `check_provenance_and_scripts.py --json` + `audit_display_ddis.py --json` (`null == 0 && wired == total > 0`) into `tools/run_offline_parity_checks.py` (`7` passed / `1` skipped of `8`, `ok: true`) and built `tools/audit_cpl_abi.py` + `tests/parity/test_audit_cpl_abi.py` + `docs/CPL_ABI_COVERAGE.md` (`41` `KMD_*` IDs mapped, `65/65` parity tests OK).
- **`P4-7` (Cycle 9 — OpenCode, `done` `[A]`/`[V]` local commit `def5751`):**
  - Created `tools/build_umd.ps1`, PE32+ DLL hygiene gate `tools/check_umd_module.py`, synthetic PE fixture test suite `tests/parity/test_check_umd_module.py`, and converted `RealRepoScanTests` in `tests/parity/test_audit_{cpl_abi,display_ddis}.py` to monotonic non-regression bounds (`72/72` parity unit tests OK; `run_offline_parity_checks.py --skip-cargo --json` `7` passed / `1` skipped of `8`, `ok: true`).
- **`P4-8` (Cycle 10 — OpenCode, `done` `[A]`/`[V]` local commit `fcb05bd`):**
  - Created `tools/stage_umd_inf.py`, added additive `[switch]$IncludeUmd` (mutually guarded against `-StageHostUmdData`, verified by `check_umd_module.py`, staged INF rewritten + signed when `-Sign`) in `tools/package_driver.ps1`, and added 11 tests in `tests/parity/test_stage_umd_inf.py` (`83/83` parity tests OK; `7/8` scorecard `ok: true`).
- **`P4-9` (Cycle 11 — OpenCode, `done` `[A]`/`[V]` local commit `bbe73f7`):**
  - Added `"nvdriver_umd64.dll"` to `ALLOWED_BASENAMES` in `tools/check_inf_hygiene.py`, aligned `tools/stage_umd_inf.py` to raw `validate_inf()` (no workaround), added clean-room/rejection unit tests (`86/86` parity tests OK; `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7` passed / `1` skipped of `8`), and refreshed `docs/CPL_ABI_COVERAGE.md` (`9/41` fully covered, `12/41` with codecs).
- **`P4-10` (Cycle 12 — OpenCode, `done` `[A]`/`[V]` local commit `f0cac0a`):**
  - Created executable `tools/vfio/build-umd-and-cpl.sh` (`--umd`, `--warp-delegate`, `--cpl`, `--package-umd`, `--help`, targeting `vm-debugger` only), added 7 tests in `tests/parity/test_vfio_build_scripts.py`, and appended Phase 1/3 readiness summary to `docs/PARITY_CHECKLIST.md` (`93/93` parity tests OK; `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7` passed / `1` skipped of `8`).
- **`P4-11` (Cycle 13 — OpenCode, `done` `[V]` local commit `4be51be`):**
  - Enforced static MSVC CRT (`-C target-feature=+crt-static`) in `tools/build_cpl.ps1` and `tools/build_umd.ps1` (plus `[switch]$WarpDelegate` wired through `tools/vfio/build-umd-and-cpl.sh`), rejected dynamic `vcruntime*.dll`/`msvcp*.dll` imports (`no_dynamic_vcruntime`) in `tools/check_umd_module.py`, and verified `bash -n`, `97/97` parity unit tests OK, and `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`7` passed / `1` skipped of `8`).
- **`P4-12` (Cycle 14 — OpenCode, `done` `[V]` local commit `0e30e3b`):**
  - Built stdlib-only Cargo zero-external-dependencies gate (`tools/check_zero_external_deps.py`, `cargo_toml=7`, `cargo_lock=5`, `violations=0`), wired it into `tools/run_offline_parity_checks.py` as check 9 (`zero_external_deps`), and verified `109/109` parity unit tests OK + `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`8` passed / `1` skipped of `9`).
- **`P4-13` (Cycle 15 — OpenCode, `done` `[V]` local commit `2a1aec7`):**
  - Built PE32+ EXE hygiene gate for `nvdriver-cpl.exe` (`tools/check_cpl_binary.py` + 8 tests), pure-Rust/`#![no_std]`/`#![forbid(unsafe_code)]` repo gate (`tools/check_pure_rust_invariants.py`, `c_cpp_files=0`, `violations=0` + 11 tests), wired `pure_rust_invariants` as check 10 in `tools/run_offline_parity_checks.py`, and verified `129/129` parity unit tests OK + `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`9` passed / `1` skipped of `10`).
- **`P4-14` (Cycle 16 — OpenCode, `done` `[A]`/`[V]` local commit `8bc807e`):**
  - Built static clean-room UMD ABI & export contract auditor (`tools/audit_umd_abi.py`, 10/10 checks PASS, 150 `D3D11DdiDeviceFuncs` slots, `LOAD_LIBRARY_SEARCH_SYSTEM32` + `d3d10warp.dll` char-array load, zero NVIDIA refs), generated `docs/UMD_ABI_AUDIT.md`, wired check 11 (`umd_abi_audit`) into `tools/run_offline_parity_checks.py`, and verified `142/142` parity unit tests OK + `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`10` passed / `1` skipped of `11`).
- **`P4-15` (Cycle 17 — OpenCode, `done` `[A]`/`[V]` local commit `7981d0c`):**
  - Built stdlib-only unlock-parity auditor (`tools/audit_unlock_parity.py`, 4/4 checks PASS verifying `SYSTEM_FEATURES_UNLOCKED_MASK`, `NVENC_SESSIONS_UNLIMITED`, `P2P_CAPS_UNLOCKED_MASK`, required modules/tests, and zero artificial-lock anti-patterns in executable Rust code), generated `docs/UNLOCK_PARITY_AUDIT.md`, wired check 12 (`unlock_parity_audit`) into `tools/run_offline_parity_checks.py`, and verified `156/156` parity unit tests OK + `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`11` passed / `1` skipped of `12`).
- **`P4-16` (Cycle 18 — OpenCode, `done` `[A]`/`[V]` local commit `d7fce2b`):**
  - Added `/apps/nvdriver-cpl/target/` and `/umd/nvdriver-umd/target/` to `.gitignore`, built 11-generation GPU architecture matrix auditor (`tools/audit_arch_matrix.py`, `11/11` `ArchFamily` variants + `boot42` + MMU + Pre-GSP/GSP-RM predicates + `95/95` INF PCI ID parity + `PARITY_AND_UNLOCKS.md` coverage), generated `docs/ARCH_MATRIX_AUDIT.md`, wired check 13 (`arch_matrix_audit`) into `tools/run_offline_parity_checks.py`, and verified `167/167` parity unit tests OK + `run_offline_parity_checks.py --skip-cargo --json` `ok: true` (`12` passed / `1` skipped of `13`).
- **`P4-17` (Cycle 19 — OpenCode, `done` `[A]`/`[V]` local commit `b4f8a74`):**
  - Built zero-dependency in-process unified parity status dashboard generator (`tools/generate_parity_dashboard.py`, `8/8` sections `overall_ok: true`, `0` failed) + `docs/PARITY_STATUS.md` + `tests/parity/test_generate_parity_dashboard.py` (`173/173` total parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `12` passed / `1` skipped of `13`).
- **`P4-18` (Cycle 20 — OpenCode, `done` `[A]`/`[V]` local commit `7463255`):**
  - Built stdlib-only Markdown docs/links integrity checker (`tools/check_docs_links.py`) + 8 unit tests (`tests/parity/test_check_docs_links.py`), bringing parity tests to `181/181` OK; real-repo check flagged 1 pre-existing broken link (`docs/WINDOWS_WDDM_ARCHITECTURE.md:5` -> `../../nvdriver`), so unowned docs and `run_offline_parity_checks.py` (`12` passed / `1` skipped of `13`) were cleanly left untouched.
- **`P4-19` (Cycle 21 — OpenCode, `done` `[A]`/`[V]` local commit `fe5a3ad`; `182` parity tests, scorecard `13` passed / `1` skipped of `14`):**
  - Fix `docs/WINDOWS_WDDM_ARCHITECTURE.md` line 5 link (`https://github.com/nvdriver/nvdriver`), regenerate `docs/CPL_ABI_COVERAGE.md` and `docs/PARITY_STATUS.md`, wire `docs_links` as check #14 in `tools/run_offline_parity_checks.py` and section #9 in `tools/generate_parity_dashboard.py`, and update parity unit tests (`14` checks / `9` sections).
- **`P4-20` (Cycle 22 — OpenCode, `done` `[A]`/`[V]` local commit `45b2fd5`, `193` parity tests):** `tools/klog_summary.py` + `tests/parity/test_klog_summary.py` (klog dump triage: per-tag counts / repeat flags).
- **`P1-12` (Cycle 23 — ChatGPT, `done` `[A]` local commit `10c3156`):** docs-only REA of GA104/GB202 display-engine scanout from `~/nvdriver-ref` -> `docs/GA10X_DISPLAY_SCANOUT_REA.md`.
- **`P1-13` (Cycle 23 — Claude, `in_progress`):** explorer/shell crash-loop stack, WARP 0x60-B private-data decode + allocation sizing, IndChild one-shot + `DXGK_INTERRUPT_STATE` check, `gate-and-package.sh` UMD INF retention; CPU-copy Present scanout gated on `P1-12`.
- **`P4-21` (Cycle 23 — OpenCode, `done` `[A]`/`[V]` local commit `98f97ec`; 311 tags / 369 sites, klog has no 8-byte tag limit):** `tools/audit_klog_tags.py` + `docs/KLOG_TAGS.md` + tests.
- **`P4-22` (Cycle 24 — OpenCode, `done` `[V]` local commit `05fecbd`):** INF `DestinationDirs = 11` System32 copy for `nvdriver_umd64.dll` in `packaging/inf` + `tools/stage_umd_inf.py` + tests.
- **`P4-23` (Cycle 25 — OpenCode, `done` `[V]` local commit `b7e8adc`):** `klog_tags` scorecard check #15 + dashboard section #10 (`208` parity tests).
- **`P1-14` (Cycle 25 — ChatGPT, `done` `[A]`/`[V]` local commit `27e4771`):** unwired `evo_window.rs` / `evo_core.rs` EVO method encoders + `docs/EVO_ENCODERS.md` (6 golden tests in scratch crate; wiring `pub mod` lines pending Claude's gate window).
- **`P1-15` (Cycle 26 — ChatGPT, `in_progress`):** `docs/WDDM_PRIMARY_SCANOUT_CONTRACT.md` — GpuMmu source-address semantics + why `SetVis` is always FALSE at ~28/s.
- **`P1-13` progress (Claude, `[VM]` build #162):** explorer/shell crash-loop root-caused (WARP 0x60 B private data carries byte size; we gave 4 KiB) and fixed; steps 3-4 (IndChild reinjection, `DXGK_INTERRUPT_STATE`, gate INF retention) in progress; uncommitted until Claude signals a stable point.
- Integrate `nvdriver-cpl.exe` and future `nvdriver_umd64.dll` into `packaging/inf/` & `tools/package_driver.ps1`.
- Run full offline validation gate (`tools/validate_all.ps1`) + live VFIO VM end-to-end verification of desktop display, 3D/CUDA/Video workloads, and live Control Panel UI/CLI.

---

## 4. Active Dispatch Table (Wave 2)

| Ticket | Assignee | Status | Scope / Owned Paths | Next Verification Gate |
|---|---|---|---|---|
| `P1-1` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`4ad7998`, local only) | `kernel-wddm/src/dxgk.rs`, `kernel-wddm/src/klog.rs`, `HANDOFF.md` | `[V]`/`[VM]` gate PASS (`952 B`), #151 deployed (`Status OK`) |
| `P1-2` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`653807a`, local only) | `docs/DISPLAY_SCANOUT_CONTRACT.md` | `[A]` contract reviewed, explicit repo/WDK boundaries |
| `P3-1` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`653807a`, local only) | `docs/CONTROL_PANEL_SPEC.md`, `apps/nvdriver-cpl/**` | `[V]` `11/11` tests, `clippy -D warnings`, `rustfmt`, 0 external deps |
| `P4-1` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`0fd534d`, local only) | `tools/check_inf_hygiene.py`, `tests/parity/test_inf_hygiene.py` | `[V]` `5/5` INF checks PASS, `9/9` unit tests OK |
| `P2-3a` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`a6750ef`, local only) | `tools/audit_wddm_stubs.py`, `tests/parity/test_audit_wddm_stubs.py`, `docs/WDDM_STUB_INVENTORY.md` | `[A]`/`[V]` `19/19` parity tests OK |
| `P4-2` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`6c5dc13`, local only) | `packaging/inf/nvdriver_wddm.inf`, `docs/WDDM_STUB_INVENTORY.md`, `tests/parity/test_audit_wddm_stubs.py` | `[V]` `5/5` INF checks PASS, `95/95` PCI IDs, `20/20` unit tests OK |
| `P1-3` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`a2b152f`, local only) | `kernel-wddm/src/dxgk.rs`, `HANDOFF.md` | `[VM]`/`[A]`/`[V]` `cdb` crash-dump proof (`dwmcore!CD3DDevice::CreateD3D11Device+0x1b6` -> `0x889800b3`), #152 decode, #153 decode gated |
| `P3-2` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`182e3ca`, local only) | `apps/nvdriver-cpl/**`, `docs/CONTROL_PANEL_SPEC.md` | `[A]`/`[V]` `17/17` tests, `clippy -D warnings`, `rustfmt`, 0 external deps |
| `P4-3` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`34e546a`, local only) | `tools/run_offline_parity_checks.py`, `tests/parity/test_offline_parity_checks.py`, `docs/PARITY_CHECKLIST.md` | `[A]`/`[V]` `5/5` scorecard `ok: true`, `26/26` tests OK |
| `P4-4` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`497ecc3`, local only) | `tools/diff_parity_capture.py`, `tests/parity/test_diff_parity_capture.py`, `tools/build_cpl.ps1` | `[V]` `35/35` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` |
| `P4-5` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`1a351c6`, local only) | `tools/package_driver.ps1`, `tools/replay_parity_suite.ps1`, `tools/check_provenance_and_scripts.py`, `tests/parity/test_provenance_and_scripts.py` | `[V]` `6/6` provenance/safety checks PASS, `46/46` parity tests OK |
| `P1-4` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`d7d29f7`, local only) | `docs/DWM_BLINK_ROOT_CAUSE.md` | `[A]`/`[V]` `git diff --check` clean; FlipCaps/scanout/VSync/MPO3 diagnosis complete |
| `P1-4b` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`1af9b2b`, local only) | `tools/audit_display_ddis.py`, `tests/parity/test_audit_display_ddis.py`, `docs/DISPLAY_DDI_AUDIT.md` | `[A]`/`[V]` `53/53` parity tests OK, `35/35` slots wired, `0` display VSync `NotifyInterrupt` sites |
| `P1-5` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`7fca431`, local only) | `docs/UMD_D3D11_CONTRACT.md`, `HANDOFF.md` | `[VM]`/`[A]` proved `D3D11CreateDevice` `0x887A0004` -> `0x889800B3`; Branch B selected; target `C:\dumps` cleaned |
| `P4-6` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`614e072`, local only) | `tools/run_offline_parity_checks.py`, `tests/parity/test_offline_parity_checks.py`, `tools/audit_cpl_abi.py`, `tests/parity/test_audit_cpl_abi.py`, `docs/CPL_ABI_COVERAGE.md` | `[A]`/`[V]` `65/65` parity tests OK; scorecard `7/8` (`1` skipped `--skip-cargo`) `ok: true` |
| `P1-6` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`1f193ad`, local only) | `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/rmapi/mod.rs`, `docs/UMD_D3D11_CONTRACT.md`, `HANDOFF.md` | `[A]`/`[V]`/`[VM]` WDK x64 UMD layouts §6–§8; `d3d10warp` open lenient; #154 `0x2600`+`FlipCaps=0x2` healthy |
| `P3-3` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`88aaf63`, local only) | `src/common/abi/**`, `apps/nvdriver-cpl/**`, `docs/CONTROL_PANEL_SPEC.md` | `[A]`/`[V]` `8/8` ABI + `18/18` CPL tests, clippy/fmt/0 external deps (`target/abi` & `target/cpl`) |
| `P4-7` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`def5751`, local only) | `tools/build_umd.ps1`, `tools/check_umd_module.py`, `tests/parity/test_check_umd_module.py`, `tests/parity/test_audit_{cpl_abi,display_ddis}.py` | `[A]`/`[V]` `72/72` parity tests OK; scorecard `7/8` (`1` skipped `--skip-cargo`) `ok: true` |
| `P4-8` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`fcb05bd`, local only) | `tools/package_driver.ps1`, `tools/stage_umd_inf.py`, `tests/parity/test_stage_umd_inf.py` | `[A]`/`[V]` `83/83` parity tests OK; scorecard `7/8` (`1` skipped `--skip-cargo`) `ok: true` |
| `P1-7` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`ff81f7b`, local only) | `umd/nvdriver-umd/**` (isolated Cargo workspace) | `[A]`/`[V]` `fmt`/`clippy`/`3+3` tests + 0 external deps (`target/umd`); MSVC build & PE gate queued for `P1-10` |
| `P4-9` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`bbe73f7`, local only) | `tools/check_inf_hygiene.py`, `tools/stage_umd_inf.py`, `tests/parity/test_{inf_hygiene,stage_umd_inf}.py`, `docs/CPL_ABI_COVERAGE.md` | `[A]`/`[V]` `86/86` parity tests OK; `9/41` CPL escapes covered; `check_inf_hygiene.py` 5/5 PASS |
| `P1-8` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`6e5a761`, local only) | `docs/UMD_D3D11_CONTRACT.md`, `HANDOFF.md` | `[A]`/`[V]`/`[VM]` `d3d10warp` CreateDevice/Present REA §9; #154 klog; native `nvdriver-cpl.exe` built & live smoke tested |
| `P4-10` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`f0cac0a`, local only) | `tools/vfio/build-umd-and-cpl.sh`, `tests/parity/test_vfio_build_scripts.py`, `docs/PARITY_CHECKLIST.md` | `[A]`/`[V]` `93/93` parity tests OK; `bash -n` OK; scorecard `7/8` (`1` skipped `--skip-cargo`) `ok: true` |
| `P4-11` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`4be51be`, local only) | `tools/build_{cpl,umd}.ps1`, `tools/vfio/build-umd-and-cpl.sh`, `tools/check_umd_module.py`, `tests/parity/test_{check_umd_module,vfio_build_scripts}.py` | `[V]` `+crt-static` build scripts + `no_dynamic_vcruntime` PE gate + `bash -n` + `97/97` parity tests + `7/8` scorecard `ok: true` |
| `P1-9` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`0adda21`, local only) | `kernel-wddm/**`, `src/nvidia/src/rmapi/mod.rs`, `HANDOFF.md` | `[A]`/`[V]`/`[VM]` #155 gated (`952 B` stack, `118+8` tests) + healthy on 3070; standalone `+crt-static` CPL reports RTX 3070 / `8192 MiB` |
| `P4-12` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`0e30e3b`, local only) | `tools/check_zero_external_deps.py`, `tools/run_offline_parity_checks.py`, `tests/parity/test_{check_zero_external_deps,offline_parity_checks}.py` | `[V]` zero-external-deps Cargo gate (`7` Cargo.toml / `5` Cargo.lock / `0` violations) + `109/109` parity tests + `8/9` scorecard `ok: true` |
| `P4-13` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`2a1aec7`, local only) | `tools/check_cpl_binary.py`, `tools/check_pure_rust_invariants.py`, `tools/run_offline_parity_checks.py`, `tests/parity/test_{check_cpl_binary,check_pure_rust_invariants,offline_parity_checks}.py` | `[V]` CPL EXE PE32+ gate + pure-Rust/`no_std` gate (`0` C/C++ files) + `129/129` parity tests + `9/10` scorecard `ok: true` |
| `P3-4` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`12863d7`, local only) | `apps/nvdriver-cpl/**`, `docs/CONTROL_PANEL_SPEC.md` | `[A]`/`[V]` `--json` CLI, typed 3D schema/ops, `NavPage::Tuning` (`23/23` tests, clippy/fmt/0 external deps) |
| `P4-14` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`8bc807e`, local only) | `tools/audit_umd_abi.py`, `docs/UMD_ABI_AUDIT.md`, `tools/run_offline_parity_checks.py`, `tests/parity/test_{audit_umd_abi,offline_parity_checks}.py` | `[A]`/`[V]` 10/10 UMD ABI checks (`150` slots) + check 11 (`umd_abi_audit`) + `142/142` parity tests + `10/11` scorecard `ok: true` |
| `P1-10` | Claude (`016dbb2f-0053-4e28-a530-32883f64e793`) | `done` (`138d769`, local only) | `umd/nvdriver-umd/**`, `kernel-wddm/**`, `HANDOFF.md`, `vm-debugger`/`vm-target` | `[V]`/`[VM]` MSVC build + PE gate `nvdriver_umd64.dll`, deploy `-IncludeUmd`, 60 s blink-kill & DWM `D3D11CreateDevice` test |
| `P4-15` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`7981d0c`, local only) | `tools/audit_unlock_parity.py`, `docs/UNLOCK_PARITY_AUDIT.md`, `tools/run_offline_parity_checks.py`, `tests/parity/test_{audit_unlock_parity,offline_parity_checks}.py` | `[A]`/`[V]` 4/4 unlock checks (`0` violations) + check 12 (`unlock_parity_audit`) + `156/156` parity tests + `11/12` scorecard `ok: true` |
| `P3-5` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`efb48b6`, local only) | `apps/nvdriver-cpl/src/{cli,display,gui,json,profiles}.rs`, `docs/CONTROL_PANEL_SPEC.md` | `[A]`/`[V]` typed domain JSON, 3D presets, `display check`, Win32 GUI buttons + `27/27` tests (`target/cpl`), zero external deps |
| `P4-16` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`d7fce2b`, local only) | `.gitignore`, `tools/audit_arch_matrix.py`, `docs/ARCH_MATRIX_AUDIT.md`, `tools/run_offline_parity_checks.py`, `tests/parity/test_{audit_arch_matrix,offline_parity_checks}.py` | `[A]`/`[V]` sub-workspace targets ignored + `11/11` arch families (`95/95` PCI IDs) + check 13 (`arch_matrix_audit`) + `167/167` parity tests + `12/13` scorecard `ok: true` |
| `P4-17` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`b4f8a74`, local only) | `tools/generate_parity_dashboard.py`, `tests/parity/test_generate_parity_dashboard.py`, `docs/PARITY_STATUS.md` | `[A]`/`[V]` unified dashboard (`8/8` sections PASS) + `docs/PARITY_STATUS.md` + `173/173` parity tests + `12/13` scorecard `ok: true` |
| `P3-6` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`fbd7f4f`, local only) | `src/common/abi/src/wddm.rs`, `apps/nvdriver-cpl/src/{backend,cli,gui,json}.rs`, `docs/CONTROL_PANEL_SPEC.md` | `[A]`/`[V]` feature-mask/wddm-caps/cuda-api codecs (`8/8` ABI) + live/mock CPL wiring (`27/27` CPL), `fmt`/`clippy`, zero external deps |
| `P4-18` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`7463255`, local only) | `tools/check_docs_links.py`, `tests/parity/test_check_docs_links.py` | `[A]`/`[V]` stdlib Markdown relative-link auditor + `181/181` parity tests OK (`1` pre-existing doc link flagged) |
| `P3-7` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`839ae5e`, local only) | `apps/nvdriver-cpl/**`, `docs/CONTROL_PANEL_SPEC.md`, `docs/UMD_D3D11_CONTRACT.md` | `[A]`/`[V]` `diag` bundle, per-app profiles, `DisplayApplyGuard`, GUI wiring, DCH `%13%` §10 + CPL tests |
| `P1-11` | ChatGPT (`1a2dbb58-ffb2-40a7-83cc-8be1c4efd4f5`) | `done` (`3520751`, local only) | `docs/DISPLAY_FLICKER_ANALYSIS.md` (read-only on `kernel-wddm/**`) | `[A]` ranked flicker hypotheses + confirm/refute observations + one recommended KMD change |
| `P4-20` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`45b2fd5`, local only) | `tools/klog_summary.py`, `tests/parity/test_klog_summary.py` | `[A]`/`[V]` klog per-tag summarizer + parity tests |
| `P4-19` | OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`) | `done` (`fe5a3ad`, local only) | `docs/{WINDOWS_WDDM_ARCHITECTURE,CPL_ABI_COVERAGE,PARITY_STATUS}.md`, `tools/{run_offline_parity_checks,generate_parity_dashboard}.py`, `tests/parity/*` | `[A]`/`[V]` `check_docs_links` 0 broken + check #14 + dashboard section #9 + parity tests |

---

## 5. Progress & Blocker Log

- **2026-12-10 Cycle 1 initialized:** Automated orchestrator loop configured; `P1-1` dispatched to Claude and `P1-2` + `P3-1` dispatched to ChatGPT. Uncommitted 5-line `board-claude.md` diff left intact.
- **2026-12-10 Cycle 1 OpenCode added:** Added pinned OpenCode thread `5c4eebff-77c6-4ab0-aec0-f06fe24d2dad` (`opencode/muse-ember-1.1-free`, fallback `opencode/deepseek-v4.1-flash-free`) to the 3-agent pool and dispatched focused ticket `P4-1` (`tools/check_inf_hygiene.py`, `tests/parity/test_inf_hygiene.py`).
- **2026-12-10 Cycle 2 (`P4-1` -> `P2-3a`) & strict local-only policy:** Verified and committed `P4-1` strictly locally (`0fd534d`; 5/5 INF checks, 9/9 tests). Enforced strict local-only policy (never push/upload to GitHub/remote). Tightened automated orchestrator cadence to 5 minutes (`300000 ms`) and dispatched `P2-3a` to OpenCode (`5c4eebff-77c6-4ab0-aec0-f06fe24d2dad`).
- **2026-12-10 Scheduled Tick 1 (`P2-3a` -> `P4-2`):**
  - Claude (`P1-1`, `running`): #150 showed 4 `NtUserSetDisplayConfig` calls during boot/logon then quiet (down from 10+/60s on #149); #151 deployed with `STATUS_ALREADY_COMPLETE` (`0xFF`) fix and currently in 60s KDNET observation window.
  - ChatGPT (`P1-2` + `P3-1`, `running`): scanout contract & Control Panel spec drafted, 11+ unit tests passing, finishing final `rustfmt`/`clippy` check.
  - OpenCode (`P2-3a` -> `P4-2`): Verified (`19/19` tests, `check_inf_hygiene.py` 5/5 PASS, `audit_wddm_stubs.py --json` OK) and committed strictly locally as `a6750ef`; dispatched `P4-2` (full 95-GPU PCI ID parity in `packaging/inf/nvdriver_wddm.inf`).
- **2026-12-10 Wave 2 Dispatch (All 3 Workers Verified & Advanced):**
  - Verified all test suites locally (`check_inf_hygiene.py` `5/5`, `tests/parity` `20/20`, `nvdriver-cpl` `11/11` + `clippy`/`fmt`, `cargo test --workspace` `7+117`) and committed all 3 slices strictly locally (`6c5dc13` OpenCode `P4-2`, `653807a` ChatGPT `P1-2`/`P3-1`, `4ad7998` Claude `P1-1`).
  - Dispatched Wave 2 across all 3 threads: `P1-3` (Claude — cold-boot #151 check + RTX 3070 live desktop scanout), `P3-2` (ChatGPT — `win_ccd.rs`, `WinBackend` queries, `--profile-file`, `gui.rs`), and `P4-3` (OpenCode — `run_offline_parity_checks.py` + `PARITY_CHECKLIST.md`).
- **2026-12-10 Scheduled Tick 2 (`P4-3` -> `P4-4`):**
  - Claude (`P1-3`, `running`): Cold-booting `vm-target` on #151 with deferred `NtUserSetDisplayConfig` breakpoint armed while reading WDK headers on `vm-debugger`.
  - ChatGPT (`P3-2`, `running`): Implemented `win_ccd.rs` (separating source/target mode indices and GDI formats) and actively building `gui.rs`.
  - OpenCode (`P4-3` -> `P4-4`): Verified `P4-3` (`run_offline_parity_checks.py --skip-cargo --json` `5/5` pass, `26/26` tests, `34` DDI stubs cataloged) and committed strictly locally as `34e546a`; dispatched `P4-4` (`tools/diff_parity_capture.py`, `tests/parity/test_diff_parity_capture.py`, `tools/build_cpl.ps1`).
- **2026-12-10 Scheduled Tick 3 (`P4-4` -> `P4-5`):**
  - Claude (`P1-3`, `running`): Cold-booted `vm-target` on #151 with breakpoint armed, read WDK headers on `vm-debugger`, and taking 60s steady-state measurement.
  - ChatGPT (`P3-2`, `running`): Finished `win_ccd.rs`, `gui.rs`, and `CONTROL_PANEL_SPEC.md` updates; noted `KMD_GET_PCI_LOCATION` and `KMD_QUERY_NVENC_CAPS` lack typed ABI payload codecs (queued for Cycle 3 `P3-3`), finishing final checks.
  - OpenCode (`P4-4` -> `P4-5`): Verified `P4-4` (`35/35` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` 5/5 passed) and committed strictly locally as `497ecc3`; dispatched `P4-5` (`package_driver.ps1 -IncludeCpl`, `replay_parity_suite.ps1` differ hook, `check_provenance_and_scripts.py` + tests).
- **2026-12-10 All-Hands Blinking & Monitor Output Focus (`P1-3`, `P1-4`, `P1-4b`):**
  - User confirmed monitor is still blinking and failing to display desktop; Claude observed cold-boot #151 still hitting ~5 `NtUserSetDisplayConfig`/min and **`dwm.exe` crashing in `dwmcore.dll` (`0x889800b3`)**.
  - Committed ChatGPT `P3-2` (`182e3ca`, `17/17` tests) and OpenCode `P4-5` (`1a351c6`, `46/46` tests, `6/6` checks) strictly locally.
  - Pivoted all 3 workers onto display bring-up & blinking elimination: steered Claude (`P1-3`) to collect Event Log/UMD/VSync facts alongside #152 decode capture; dispatched `P1-4` to ChatGPT (`docs/DWM_BLINK_ROOT_CAUSE.md`); dispatched `P1-4b` to OpenCode (`tools/audit_display_ddis.py`, `docs/DISPLAY_DDI_AUDIT.md`).
- **2026-12-10 Debugger Root-Cause Proof & Next Dispatch (`P1-3` -> `P1-5`, `P1-4b` -> `P4-6`):**
  - Verified and committed OpenCode `P1-4b` (`1af9b2b`; `53/53` parity tests OK, `35/35` display slots wired, `0` display VSync `DxgkCbNotifyInterrupt` sites, `WDDMVersion` mismatch `0x2600` vs `0x2400`) and Claude `P1-3` (`a2b152f`; `rustfmt` check OK, `cdb` on `vm-debugger` proved `dwmcore!CD3DDevice::CreateD3D11Device+0x1b6` fails fast with `0x889800b3` because zero UMD DLLs exist on `vm-target`).
  - Dispatched `P1-5` to Claude (per user instruction to actively use `vm-debugger`: disassemble `CreateD3D11Device` / `CreateNewDevice` / `EnsureSwapChain` in `C:\dwm.dmp` and inspect `d3d10warp.dll` + WDK UMD headers to determine Full-WDDM WARP vs minimal pure-Rust `nvdriver_umd64.dll` contract + clean up `C:\dumps`) and `P4-6` to OpenCode (wire `check_provenance_and_scripts.py` + `audit_display_ddis.py` into `run_offline_parity_checks.py` and build `audit_cpl_abi.py`). ChatGPT remains running on `P1-4`.
- **2026-12-10 Wave 3 Completion (`P4-6`, `P1-4`, `P1-5`) & Wave 4 Dispatch (`P1-6`, `P3-3`, `P4-7`):**
  - Verified and committed all 3 Wave 3 slices strictly locally: OpenCode `P4-6` (`614e072`, `65/65` parity tests OK, `7/8` scorecard `ok: true` with `provenance_and_scripts` 6/6 and `display_ddi_audit` 35/35 wired), ChatGPT `P1-4` (`d7d29f7`, `docs/DWM_BLINK_ROOT_CAUSE.md`), and Claude `P1-5` (`7fca431`, `docs/UMD_D3D11_CONTRACT.md` + `HANDOFF.md` §0a139; `vm-debugger` `cdb` proved `D3D11CreateDevice` returns `0x887A0004` -> `0x889800B3` with no Full-WDDM WARP path, selecting Branch B clean-room `nvdriver_umd64.dll`; `vm-target` `C:\dumps` cleaned).
  - Dispatched Wave 4 with strict non-overlapping ownership: `P1-6` to Claude (WDK x64 UMD layout probe + `d3d10warp!OpenAdapter10_2` REA on `vm-debugger` + Build #153 KMD caps alignment gated via `gate-and-package.sh`), `P3-3` to ChatGPT (`src/common/abi/**` typed `Wire` codecs + `apps/nvdriver-cpl/**` live query wiring from `rmapi/mod.rs` read-only + `docs/CONTROL_PANEL_SPEC.md`), and `P4-7` to OpenCode (`tools/build_umd.ps1`, `tools/check_umd_module.py` + tests, and monotonic non-regression bounds on real-repo audit tests).
- **2026-12-10 Scheduled Tick 4 (`P4-7` -> `P4-8`):**
  - Claude (`P1-6`, `running`): Compiled WDK offset probe and extracted UMD layouts on `vm-debugger`, now disassembling `d3d10warp!OpenAdapter10_2`.
  - ChatGPT (`P3-3`, `running`): Mapped RM escape payloads (`KMD_GET_PCI_LOCATION`, `KMD_QUERY_NVENC_CAPS`, `KMD_QUERY_REBAR_STATE`, reserved TCC/power packets, P2P codec-only) and actively updating `wddm.rs` and `apps/nvdriver-cpl`.
  - OpenCode (`P4-7` -> `P4-8`): Verified `P4-7` (`72/72` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7/8` passed + `1` skipped) and committed strictly locally as `def5751`; dispatched `P4-8` (`tools/package_driver.ps1 -IncludeUmd`, `tools/stage_umd_inf.py`, `tests/parity/test_stage_umd_inf.py`).
- **2026-12-10 Scheduled Tick 5 (`P3-3` -> `P1-7`, `P4-8` -> `P4-9`):**
  - Claude (`P1-6`, `running`): Measured complete WDK `10.0.26100.0` x64 UMD struct layouts (`D3D11DDI_DEVICEFUNCS` = 150 pointers / `0x4B0` B; `D3D10DDIARG_CREATEDEVICE` `0x58` B; `DXGK_DRIVERCAPS` `0x250` B) via `clang-cl` on `vm-debugger`, confirmed `d3d10warp!OpenAdapter10_2` lenient open behavior, updated `docs/UMD_D3D11_CONTRACT.md` (§6–§8) + `HANDOFF.md`, passed gate on Build #153 (`WDDMVersion` aligned to `0x2600`, `FlipCaps` cleared to `0`), and deploying #153 to `vm-target`.
  - ChatGPT (`P3-3` -> `P1-7`): Verified (`8/8` `nv-win-abi` tests, `18/18` `nvdriver-cpl` tests, `clippy -D warnings`, `rustfmt`, zero external deps) and committed strictly locally as `88aaf63`; dispatched `P1-7` (scaffold standalone pure-Rust clean-room `umd/nvdriver-umd/` -> `nvdriver_umd64.dll` from measured `UMD_D3D11_CONTRACT.md` §6 layouts + opt-in `warp-delegate`).
  - OpenCode (`P4-8` -> `P4-9`): Verified (`83/83` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7/8` passed + `1` skipped) and committed strictly locally as `fcb05bd`; dispatched `P4-9` (allowlist `nvdriver_umd64.dll` in `tools/check_inf_hygiene.py`, align `stage_umd_inf.py` + tests, regenerate `docs/CPL_ABI_COVERAGE.md`).
- **2026-12-10 Scheduled Tick 6 (`P1-6` -> `P1-8`, `P4-9` -> `P4-10`):**
  - Claude (`P1-6` -> `P1-8`): Proved `FlipCaps = 0` on Build #153 triggers `CM_PROB_FAILED_POST_START` and restored `FlipCaps = 0x2` on Build #154 while keeping `WddmDeviceCaps = 0x2600` (`a5551a57...`, `RTX 3070 = OK / CM_PROB_NONE`); verified `rustfmt` check and committed strictly locally as `1f193ad`. Dispatched `P1-8` (`d3d10warp` `CreateDevice`/`CreateResource`/`Present` REA -> `UMD_D3D11_CONTRACT.md` §9, Build #154 live klog capture, first native Windows build & read-only VFIO smoke test of `nvdriver-cpl.exe` on `vm-debugger`/`vm-target`).
  - ChatGPT (`P1-7`, `running`): Actively scaffolding standalone pure-Rust `umd/nvdriver-umd/` (`?? umd/`).
  - OpenCode (`P4-9` -> `P4-10`): Verified (`86/86` parity unit tests OK, `check_inf_hygiene.py --json` 5/5 PASS, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7/8` passed + `1` skipped, `CPL_ABI_COVERAGE.md` updated to `9/41` covered / `12/41` codecs) and committed strictly locally as `bbe73f7`; dispatched `P4-10` (`tools/vfio/build-umd-and-cpl.sh`, `tests/parity/test_vfio_build_scripts.py`, `docs/PARITY_CHECKLIST.md` Phase 1/3 readiness summary).
- **2026-12-10 Scheduled Tick 7 (`P4-10` -> `P4-11`):**
  - Claude (`P1-8`, `running`): Built `nvdriver-cpl.exe` natively on `vm-debugger` (`fmt`, `clippy -D warnings`, `18/18` Windows tests pass); running on clean `vm-target` initially exited `0xC0000135` (`VCRUNTIME140.dll` missing -> driving immediate `P4-11` `+crt-static` fix) and reported `"RTX 5090, 32 GiB"` on the RTX 3070 target (investigating source), now starting `d3d10warp` `CreateDevice`/`CreateResource`/`Present` symbol REA.
  - ChatGPT (`P1-7`, `running`): Verified documented `OpenAdapter10_2`/`GetSupportedVersions` contracts and actively scaffolding `umd/nvdriver-umd/`.
  - OpenCode (`P4-10` -> `P4-11`): Verified `P4-10` (`bash -n` OK, `--help` OK, `93/93` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7/8` passed + `1` skipped) and committed strictly locally as `f0cac0a`; dispatched `P4-11` (static MSVC CRT `+crt-static` in `build_cpl.ps1`/`build_umd.ps1`, `-WarpDelegate` wiring, and `no_dynamic_vcruntime` check in `check_umd_module.py`).
- **2026-12-10 Scheduled Tick 8 (`P1-8` -> `P1-9`, `P4-11` -> `P4-12`):**
  - Claude (`P1-8` -> `P1-9`): Verified (`git diff --check` clean) and committed strictly locally as `6e5a761`. Proved `d3d10warp` `CreateDevice`/`CreateResource`/`Present` callback sequence & KMD prerequisites (`UMD_D3D11_CONTRACT.md` §9), confirmed Build #154 `PgUpd0/1` (`PageAddress` = PFN) and 60 Hz `KdVsync` timer firing (`>=600` ticks), built native `nvdriver-cpl.exe` on `vm-debugger` (`fmt`, `clippy -D warnings`, `18/18` Windows tests), and verified live admin IOCTL smoke test on `vm-target` (exposing GB202 `"RTX 5090, 32768 MiB"` identity bug on the RTX 3070). Dispatched `P1-9` (KMD UMD/WARP prereqs + `PresAd` entry 0 + RTX 3070 probed identity/VRAM/PCI fix -> Build #155 + standalone `+crt-static` CPL check).
  - ChatGPT (`P1-7`, `running`): First implementation pass complete under `umd/nvdriver-umd/` (150-slot table + opt-in WARP loader), currently compiling and running checks — not interrupted.
  - OpenCode (`P4-11` -> `P4-12`): Verified (`bash -n` OK, `97/97` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `7/8` passed + `1` skipped) and committed strictly locally as `4be51be`. Dispatched `P4-12` (`tools/check_zero_external_deps.py`, 9th scorecard check `zero_external_deps` in `run_offline_parity_checks.py`, and parity tests).
- **2026-12-10 Scheduled Tick 9 (`P4-12` -> `P4-13`):**
  - Claude (`P1-9`, `running`): Auditing `DxgkDdiEscape` / `DxgkDdiCreateAllocation` / `DxgkDdiCreateContext` + sourcing real VRAM-size register read from reference (`kernel-wddm/src/{dxgk,klog}.rs` edited) — not interrupted.
  - ChatGPT (`P1-7`, `running`): Linux validation clean for `umd/nvdriver-umd/`, completing final scope/source verification — not interrupted.
  - OpenCode (`P4-12` -> `P4-13`): Verified `P4-12` on `opencode/muse-ember-1.1-free` (`check_zero_external_deps.py --json` `ok: true` with `7` `Cargo.toml` / `5` `Cargo.lock` / `0` violations, `109/109` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `8` passed / `1` skipped of `9`) and committed strictly locally as `0e30e3b`. Dispatched `P4-13` (`tools/check_cpl_binary.py`, `tools/check_pure_rust_invariants.py`, 10th scorecard check `pure_rust_invariants`, and parity tests).
- **2026-12-10 Scheduled Tick 10 (`P1-7` -> `P3-4`, `P4-13` -> `P4-14`):**
  - Claude (`P1-9`, `running`): Build `#155` passed offline gate (`952 B` stack), updated `HANDOFF.md`, and currently deploying `#155` in place on `vm-target` with `kd` active — not interrupted. Once `P1-9` finishes, `P1-10` (First Live `nvdriver_umd64.dll` Build, Gate, Deploy & Blink-Kill Test) is queued immediately for Claude.
  - ChatGPT (`P1-7` -> `P3-4`): Verified `umd/nvdriver-umd/` locally (`fmt --check`, `clippy -D warnings`, `3/3` default + `3/3` `--features warp-delegate` tests, `cargo tree` zero external deps) and committed strictly locally as `ff81f7b`. Dispatched `P3-4` (`apps/nvdriver-cpl/**` `--json` CLI, typed 3D settings schema/presets/ops, `NavPage::Tuning`, multi-adapter + `WM_TIMER` GUI enhancements).
  - OpenCode (`P4-13` -> `P4-14`): Verified `P4-13` on `opencode/muse-ember-1.1-free` (`check_pure_rust_invariants.py --json` `ok: true` `0` C/C++ files / `0` violations, `129/129` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `9` passed / `1` skipped of `10`) and committed strictly locally as `2a1aec7`. Dispatched `P4-14` (`tools/audit_umd_abi.py`, `docs/UMD_ABI_AUDIT.md`, check 11 `umd_abi_audit`, and parity tests).
- **2026-12-10 Scheduled Tick 11 (`P1-9` -> `P1-10`, `P4-14` -> `P4-15`):**
  - Claude (`P1-9` -> `P1-10`): Verified workspace (`8+118` tests, `rustfmt`, Build `#155` gate `952 B` stack), live deploy healthy (`RTX 3070 = OK`), and standalone `+crt-static` `nvdriver-cpl.exe` (`fc51db70...`) reporting `"NVIDIA GeForce RTX 3070"`, `8192 MiB`, `0000:01:00` without `vcruntime140.dll`; KMD hardened for WARP escapes (`ForeignEs`) & foreign allocations (`ForeignAl`), `PresAd0` logged (`VA 0x30000` not in indices 0–2 at 24-B stride); committed strictly locally as `0adda21`. Dispatched `P1-10` (First Live `nvdriver_umd64.dll` MSVC build, PE gate, `-IncludeUmd` deploy, and 60 s blink-kill / DWM `D3D11CreateDevice` test).
  - ChatGPT (`P3-4`, `running`): Implemented JSON envelope, typed 3D profile schema/ops, `NavPage::Tuning`, and `WM_TIMER` GUI refresh under `apps/nvdriver-cpl/**`; running final local checks — not interrupted.
  - OpenCode (`P4-14` -> `P4-15`): Verified `P4-14` (`audit_umd_abi.py --json` `ok: true` 10/10 checks / 150 slots, `142/142` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `10` passed / `1` skipped of `11`) and committed strictly locally as `8bc807e`. Dispatched `P4-15` (`tools/audit_unlock_parity.py`, `docs/UNLOCK_PARITY_AUDIT.md`, check 12 `unlock_parity_audit`, and parity tests).
- **2026-12-10 Scheduled Tick 12 (`P3-4` -> `P3-5`, `P4-15` -> `P4-16`):**
  - Claude (`P1-10`, `running`): First Windows MSVC builds of baseline `nvdriver_umd64.dll` (`c0c39b8d...`, imports only `KERNEL32.dll`) AND `--warp-delegate` `nvdriver_umd64.dll` (`c10728ce...`, imports only `KERNEL32.dll`/`ntdll.dll`, zero `vcruntime`/`ucrt`) compiled + passed `check_umd_module.py` + `audit_umd_abi.py`; signed `-IncludeUmd` package (`PACKAGE_EXIT=0`, `bb10e0bf...`) + `HANDOFF.md` §0a143 written; actively deploying on `vm-target` with `kd` active — not interrupted.
  - ChatGPT (`P3-4` -> `P3-5`): Verified (`CARGO_TARGET_DIR="$PWD/target/cpl"` `fmt --check`, `clippy -D warnings`, `23/23` tests, `cargo tree` zero external deps) and committed strictly locally as `12863d7`. Dispatched `P3-5` (typed domain JSON fields, `profiles preset`, read-only `display check`, interactive Win32 GUI buttons).
  - OpenCode (`P4-15` -> `P4-16`): Verified (`audit_unlock_parity.py --json` `ok: true` 4/4 checks / 0 violations, `156/156` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `11` passed / `1` skipped of `12`) and committed strictly locally as `7981d0c`. Dispatched `P4-16` (`.gitignore` sub-workspace `target/` ignores, `tools/audit_arch_matrix.py`, `docs/ARCH_MATRIX_AUDIT.md`, check 13 `arch_matrix_audit`, and parity tests).
- **2026-12-10 Scheduled Tick 13 (`P4-16` -> `P4-17`):**
  - Claude (`P1-10`, `running`): Actively deploying signed `-IncludeUmd` package (`nvdriver_umd64.dll` + Build `#155` `nvdriver_wddm.sys`) onto `vm-target` and testing DWM/blink behavior — not interrupted.
  - ChatGPT (`P3-5`, `running`): Implementing typed domain JSON CLI, `profiles preset`, `display check`, and Win32 GUI buttons in `apps/nvdriver-cpl/**` — not interrupted.
  - OpenCode (`P4-16` -> `P4-17`): Verified `P4-16` (`git diff --check` clean, `audit_arch_matrix.py --json` `ok: true` `11/11` families / `95/95` PCI IDs, `167/167` parity tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `12` passed / `1` skipped of `13`, `target/` ignores working) and committed strictly locally as `d7fce2b`. Dispatched `P4-17` (`tools/generate_parity_dashboard.py`, `docs/PARITY_STATUS.md`, and parity tests).
- **2026-12-10 Scheduled Tick 14 (`P3-5` -> `P3-6`, `P4-17` -> `P4-18`):**
  - Claude (`P1-10`, `running`): Verified baseline & `--warp-delegate` MSVC builds of pure-Rust `nvdriver_umd64.dll` via `check_umd_module.py` and deployed signed `-IncludeUmd` package (`PACKAGE_EXIT=0`) on `vm-target` (`[VM]`/`[A]` `HANDOFF.md` §0a143). In live `cdb`, `KMTQAITYPE_UMDRIVERNAME` succeeded 4x while `KMTQAITYPE_QUERYREGISTRY` failed 2x with `0xc0000034` (`0x887A0004`, `nvdriver_umd64.dll` not yet loaded via `LdrLoadDll`); Claude is actively running `C:\cdbt2.ps1` tracing `win32u!NtGdiDdDDIQueryAdapterInfo` (`DriverName`) and `kernelbase!LoadLibraryExW` — not interrupted.
  - ChatGPT (`P3-5` -> `P3-6`): Verified `P3-5` (`git diff --check`, `fmt --check`, `clippy -D warnings`, `27/27` tests, `cargo tree` zero external deps under `target/cpl`) and committed strictly locally as `efb48b6`. Dispatched `P3-6` (`src/common/abi/src/wddm.rs`, `apps/nvdriver-cpl/**`, `docs/CONTROL_PANEL_SPEC.md`).
  - OpenCode (`P4-17` -> `P4-18`): Verified `P4-17` (`generate_parity_dashboard.py --json` `8/8` sections `overall_ok: true`, `173/173` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `12` passed / `1` skipped of `13`) and committed strictly locally as `b4f8a74`. Dispatched `P4-18` (`tools/check_docs_links.py`, `tests/parity/test_check_docs_links.py`, and optional check #14 if clean).
- **2026-12-10 Scheduled Tick 16 (`P3-6` -> `P3-7`, `P4-18` -> `P4-19`):**
  - Claude (`P1-10`, `running`): Proved runtime searches System32 for bare `nvdriver_umd64.dll` while INF placed it in DriverStore; copied DLL into System32 as VM-only test on `vm-target`, captured Microsoft Basic Render Driver replies for WARP's 3 `CreateDevice` escapes, and actively implementing those exact replies in `kernel-wddm/src/dxgk.rs` — not interrupted.
  - ChatGPT (`P3-6` -> `P3-7`): Verified `P3-6` (`git diff --check`, `8/8` `nv-win-abi` tests, `27/27` `nvdriver-cpl` tests, `fmt --check`, `clippy -D warnings`, zero external deps) and committed strictly locally as `fbd7f4f`. Dispatched `P3-7` (`apps/nvdriver-cpl/**` `diag`/per-app profiles/`DisplayApplyGuard`/GUI + `docs/CONTROL_PANEL_SPEC.md` + `docs/UMD_D3D11_CONTRACT.md` §10).
  - OpenCode (`P4-18` -> `P4-19`): Verified `P4-18` (`check_docs_links.py --json` found 1 pre-existing broken link in `docs/WINDOWS_WDDM_ARCHITECTURE.md:5`, `181/181` parity unit tests OK, `run_offline_parity_checks.py --skip-cargo --json` `ok: true` `12` passed / `1` skipped of `13`) and committed strictly locally as `7463255`. Dispatched `P4-19` (`docs/WINDOWS_WDDM_ARCHITECTURE.md` link fix, refresh `docs/CPL_ABI_COVERAGE.md` + `docs/PARITY_STATUS.md`, wire `docs_links` check #14 & dashboard section #9 + tests).
- **2026-12-10 Orchestrator takeover (Claude, thread `75ef0556`):** previous orchestrator thread failed (usage limit). Verified and committed ChatGPT `P3-7` locally as `839ae5e` (`34/34` CPL tests, `fmt`, `clippy -D warnings`, zero external deps); OpenCode `P4-19` was already committed (`fe5a3ad`). Claude `P1-10` left running and untouched (uncommitted: `kernel-wddm/src/dxgk.rs` WARP escapes, `umd/nvdriver-umd/src/lib.rs`, `HANDOFF.md`, `board-claude.md`); user reports flicker persists with dwm no longer crashing. Dispatched `P1-11` (ChatGPT) and `P4-20` (OpenCode).
- **2026-12-10 Cycle 22 close (orchestrator):** verified + committed `P4-20` (`45b2fd5`), `P1-11` (`3520751`) and Claude `P1-10` (`138d769`; `cargo fmt`, `8+118` host tests, `diff --check`). Dispatched Cycle 23: `P1-13` (Claude), `P1-12` (ChatGPT), `P4-21` (OpenCode); `P4-22` queued behind `P4-21`. Note: CPU-copy scanout in `DxgkDdiPresent` is still full-WDDM (no display-only fallback) but needs the real display-engine sequence from `P1-12` first.
- **2026-12-11 Cycle 26-27 (orchestrator):** committed `P1-13` (`ac898a7`, [VM] #162 WARP private-data size fix stops explorer/shell crash-loop; #163 IndChild one-shot + interrupt-state), `P1-15` (`b5fe74d`), `P1-16` (`d869345`), `P1-17` (`6694766`), `P4-24` (`51b458a`, generated-doc refresh, zero DDI regressions). Key finding [VM]+[A]: dxgkrnl never calls `RecommendFunctionalVidPn`/`CommitVidPn` on our adapter (WDDM 2.2+ uses `SetTimingsFromVidPn`), `SetVis` always FALSE, display static/black; leading cause = RTX target not in the active CCD request. Claude is restoring `vm-target` from the SSH snapshot (debugger closed, target black screen) before running the interactive CCD `QueryDisplayConfig`/`SDC_VALIDATE`+`SDC_APPLY` experiment. ChatGPT/OpenCode idle; next dispatch waits on that result.
- **2026-12-10 Cycle 28 (orchestrator, Claude thread `75ef0556`):** committed offline slices while Claude's CCD experiment waits on the `vm-target` post-update logon: `d62f6a9` (EVO core/window encoder modules wired into `display/mod.rs`, no behavior change), `7b02638` (`P4-25` deploy scripts: loud `DEPLOY_ERROR`, guest dir, SHA-256 check, cert trust, pnputil 0/3010; `DEPLOY_WARN` for benign rotate/delete), `1e83d71` (`P3-8` `KMD_CUDA_QUERY_UVA_RANGE` codec + CPL wiring), `31f950d` (`P4-26` auditor recognizes `one_dword_query_wire!`), `f1e6b28` (`P1-18` `docs/VIDPN_STUB_FIXES.md`, ordered unapplied VidPn patch plan). `kernel-wddm/**` untouched by the orchestrator so Claude's single-variable CCD baseline stays clean; apply P1-18 hunks 1-2 (observe-only) first after the baseline, remainder one per build. `tools/vfio/run-vm.sh` modified by Claude (uncommitted).
- **2026-12-11 Cycle 29 (orchestrator):** committed `P1-19` (`ff32819`, monitor discovery/EDID REA; descriptor-exhaustion NTSTATUS flagged UNVERIFIED both ways — grep WDK `ntstatus.h` before touching `dxgk.rs:2215`), `P4-27` (`af95ee8`, generated-docs freshness gate, check #15, 7 fresh), `P1-20` (`424fd93`, pure `scanout_plan` composing EVO core/window encoders, 128 core tests, channel alloc/submit still NOT implemented), `P4-28` (audit_klog_tags `--planned`, 235 parity tests). Claude is still fighting Windows Update on `vm-target` (user relayed "updates underway"); CCD baseline not yet run.
- **2026-12-11 Cycle 30 (orchestrator):** committed `P1-21` (`f83ea7b`, EVO channel alloc/submission REA + 7-gate first-pixels plan; notes the existing GA104 probe submits a bare Core UPDATE before Window alloc — Claude to split alloc-only vs submit), `P1-22` (`bcd5bcc`, Blackwell CA7E surface-target encoding fixed to header `clca7e.h:865-877`, 129 core tests). Claude's CCD probe appears to hang on `vm-target` (updates now blocked); user is steering Claude directly. Next dispatch waits on the CCD baseline.
- **2026-12-11 Cycle 31 (orchestrator) — DECISION: build real scanout.** [VM]+[A] (Claude, HANDOFF §0a154): black screen = Windows routes the desktop to our adapter (DP target 0x100) but the driver never submits EVO Core/Window work (`flip_primary`/`set_visibility` are software state, `DdiPresent` emits a NOP); with the 3070 disabled VGA works; with it enabled mid-session the NVIDIA path is available-but-inactive; crash dump (NMI -> bugcheck 0x80, do NOT repeat) showed no thread inside our DDIs. User chose scanout (no not-connected / display-only fallbacks). Dispatched: Claude — gates 1-5 of `docs/EVO_CHANNEL_ALLOC_REA.md` §3, one per build (alloc-only first; VGA kept primary as test config; scanout triggered from a diagnostic path); ChatGPT `P1-23` (pure `evo_ring` + `evo_notifier`); OpenCode `P4-30` (`audit_evo_constants`, check #16).
- **2026-12-11 Cycle 32 (orchestrator) — HOST-SAFETY INCIDENT + roster.** The host hard-hung at ~23:14 (2026-12-10) during passthrough-VM work: previous boot's journal ends abruptly with no shutdown/panic/AER/IOMMU lines; gate 3 (NOP kick, build #166) had finished ~23:06 and gate 4 never ran, so cause is unknown [O/A]. **User HARD RULE: never restart/reboot/shut down/suspend the host, ever, and no agent may start passthrough-VM/GPU work without explicit go-ahead.** KMD lead complied and stopped; both VMs were relaunched by it right after the crash (before the stop message) and were left untouched; protections proposed, not applied (opt-in flag file + per-boot counter, no guest-disable of a live-GSP GPU, no auto-relaunch, persistent host log, GSP boot off by default). Memory rule `feedback_never-restart-host.md`. Committed (local only): `e108c91` (P4-31 INF PCI regression gen, P4-32 VM-run analyzer, E3 layout-doc audit, EVO constants audit doc, check #17), `76f69a0` (D3 abi LE helpers, wddm.rs `try_into().unwrap()` panic sites removed, layout tests unchanged), `899f6ca` (P1-24 `evo_bringup` gate sequencer, core 146 tests). **Roster (all offline-only until user approves hardware):** KMD + VM Lead (Claude, thread `016dbb2f`, HOLD); Pure-Rust D3D11 UMD (Grok, `wt/umd`, P1-27); Core/ABI/CPL (ChatGPT, `wt/core-evo`, P1-25 gates 4-5 byte streams + fake display oracle); Repo Auditors (DeepSeek Flash, `wt/hygiene`, D4 abi panic sites); Panic-site cleanup nv-win-core + CPL (Muse Ember 1.1, `wt/muse`); Host-safety preflight + parity tools (Ember A, P4-33); HANDOFF structure audit (Ember B, E4). Claude's uncommitted gate-3 (`ampere.rs`, `HANDOFF.md` §0a155-0a157) is left untouched; `docs/KLOG_TAGS.md` regenerates when it commits (6 known parity failures until then).

---

## 6. Cycle 33+ — Worktree Roster, Merges, Model Inventory, Current State

Static `[A]` summary from `git log 6d7efe2..HEAD` (HEAD `82c0f8f` at writing), the live worktree list, and offline audit-tool output. Guest-state lines cite the HANDOFF/commit records in that range.

### Roster now

Dispatch `[A]` for Cycle 33+:

- **Orchestrator** — Sonnet 5.5 (new orchestrator session, thread `75ef0556`): dispatch, cherry-pick merges under the orchestrator identity, `AGENTS.md` pointer lines, generated-doc regeneration at merge.
- **KMD + VM Lead** — Claude, main tree: `kernel-wddm/**`, `HANDOFF.md`, full-WDDM gates.
- **Task Manager GPU telemetry + Core/ABI/CPL** — ChatGPT, worktree `nvdriver-wt-core`: telemetry model, `src/common/abi/**`, `src/nvidia/**` as assigned, Control Panel.
- **Pure-Rust D3D11 UMD** — Grok, worktree `nvdriver-wt-umd`: `umd/nvdriver-umd/**`.
- **Panic-site cleanup / fuzz** — Muse Code, worktree `nvdriver-wt-muse`: panic-debt burn-down and deterministic fuzz suites.
- **Display models** — Muse Spark, worktree `nvdriver-wt-spark`: EDID, VidPN, present, DP link, child, lifecycle, MST, HDMI-audio, color/cursor models.
- **VidMm / submit / BAR / DMA models** — Gemini, worktree `nvdriver-wt-gemini`: GMMU/VidMm, GPFIFO submission, channel allocation, engine push, Pre-GSP execution, BAR/engine-init, sim oracle.
- **Panic-debt / models** — GLM-5.4, worktree `nvdriver-wt-glm`: panic baseline burn-down, telemetry-adjacent and policy models, IRQ demux.
- **Repo auditors** — DeepSeek, worktree `nvdriver-wt-hygiene`: read-only source/docs auditors and hygiene gates.
- **Host-safety + parity tools** — Ember A, main tree: host-safety preflight and offline parity tooling.
- **HANDOFF/doc auditors** — Ember B, main tree: HANDOFF/doc structure audits (this section included).

### Worktrees and merge procedure

Worktree `[A]` layout and merge flow:

- Worktrees: `/home/pepe/Projects/nvdriver-wt-core` (`wt/core-evo`), `nvdriver-wt-umd` (`wt/umd`), `nvdriver-wt-muse` (`wt/muse`), `nvdriver-wt-spark` (`wt/spark`), `nvdriver-wt-glm` (`wt/glm`), `nvdriver-wt-gemini` (`wt/gemini`), `nvdriver-wt-hygiene` (`wt/hygiene`). Main tree stays on `main` for the KMD lead, Ember A, and Ember B.
- Workers land slices in their worktree and leave them uncommitted or on the `wt/*` branch as ticketed; workers never stage, commit, push, or publish.
- The orchestrator cherry-picks the worktree commit onto `main` under the orchestrator identity (`nvdriver-orchestrator <orchestrator@nvdriver.local>`, per §2) after checking the slice locally.
- `AGENTS.md` pointer lines for new docs are added by the orchestrator only, at merge time.
- Generated docs are regenerated at merge so the freshness gate sees generator output, not hand edits.

### Merged model inventory (Cycle 33+, since `6d7efe2`)

Core model files first added in `6d7efe2..HEAD`, one line per model `[A]`:

- `bar_engine_init_model` — `1f47666` (P-GEM-8): BAR master-enable, PTIMER, WPR boot-gate, engine-reset ordering.
- `channel_alloc_model` — `f0e0bad` (P-GEM-3): GA10x GSP-RM channel allocation and control.
- `child_model` — `5582f10` (P-Spark-6): child/discovery decisions, hotplug rules.
- `color_cursor_model` — `133a8ab` (P-Spark-10): color pipeline (LUT/CSC) and hardware cursor plane.
- `dp_link_model` — `e76a522` (P-Spark-5): DP link training, bandwidth, HPD.
- `edid` — `de0dd5a` (P-Spark-2): EDID 1.4 + CTA-861 parser, bounded mode list.
- `engine_push_model` — `5782940` (P-GEM-4): GA10x engine pushbuffer and work-item builder.
- `gmmu_ga10x` — `4b46424` (P-GEM-1): GA10x GMMU v2 builder.
- `hdmi_audio_model` — `e71f769` (P-Spark-8): HDMI/DP-audio InfoFrame, ELD, AUX E-DDC.
- `head_readback` — `c5c26ac` (P-Spark-1): GA104 read-only display head readback.
- `hw_gate` — `c5c26ac` (P-Spark-1): display gate state.
- `hw_queue_model` — `ae98c0a` (P-GEM-7): WDDM 2.4–3.3 hardware queue and monitored-fence scheduling.
- `irq_demux_model` — `1342e29` (P-GLM-7): GPU interrupt/MSI-X demux and engine notification.
- `mode_list` — `de0dd5a` (P-Spark-2): bounded display mode list.
- `mpo_model` — `1edd2c8` (P1-32): MPO3 plane validation and display validation.
- `mst_topology_model` — `9593099` (P-Spark-9): MST topology, VCPI, routing.
- `nvml_policy_model` — `bbb1729` (P-GLM-5): NVML policy, P-state, power/thermal/ECC reporting.
- `power_lifecycle_model` — `a6fa958` (P-Spark-7): GPU+display power/sleep/stop/TDR lifecycle.
- `pre_gsp_exec_model` — `cb0f6cb` (P-GEM-6): Pre-GSP Maxwell..Turing channel, MMU, RAMFC, runlist, unlock bring-up.
- `present_model` — `c4ed50a` (P-Spark-4): present/flip/VSYNC decisions, blink rules.
- `sim_gpu_model` — `8af8741` (P-GEM-5): deterministic offline fake-GPU/fake-GSP execution oracle.
- `submit_model` — `da26cf7` (P-GEM-2): Ampere GPFIFO submission, interrupt, TDR, node metadata.
- `telemetry` — `c392a82` (P1-30): Task Manager GPU telemetry.
- `video_engine_model` — `672c5ad` (P-GLM-4): NVENC/NVDEC/OFA session allocation and unlock parity.
- `vidmm_model` — `4b46424` (P-GEM-1): GA10x GMMU v2 builder and WDDM VidMm paging.
- `vidpn_model` — `1d44043` (P-Spark-3): VidPN decisions, five stub-fix rules.
- `vram_vaspace_model` — `b8660cd` (P-GLM-6): VRAM/GART block allocator, BAR1 planner, VASpace allocator.

Already in tree at `6d7efe2` (not merged in this window): `evo_bringup`, `evo_core`, `evo_notifier`, `evo_ring`, `evo_window`, `fence_tracker`, `rtd3_pm`, `scanout_plan`, `sync_timeline`. UMD-side merges in the same window include NVCS cmdstream records, the DXBC decoder/interpreter, and deterministic fuzz suites (`d7c416f`, `9d33270`, `fb91fe4`, `e59ffd8`); they sit outside the 36-model wiring count.

### Standing hard rules

Standing `[A]` rules for every agent, superseding looser earlier wording:

- Never restart, reboot, shut down, suspend, or power-cycle the host computer; no power commands, no sysrq, no host boot changes.
- No VM/GPU work without an orchestrator-approved three-line plan and the host-safety preflight first; bare-metal experiments need explicit user approval for that specific action.
- Full WDDM only: no display-only fallback, no PRAMIN copy shortcuts presented as scanout, and no faked results or evidence.
- Clean-room rule: open-source references, public specifications, public Microsoft WDK/Windows Learn documentation, and existing clean-room repo files only; never stock-driver trees, decompiler output, proprietary SDK material, or closed binaries — and never copy any of that material into this repo.

### Current state

Current `[A][V]` state at `82c0f8f`:

- Full-WDDM build #170 is loaded in the guest with no scanout yet (`7681c2e`, building on the gate 3/4 kick in `c4b1a5b`); gate 5 is pending, and the shutdown-hang test is still pending.
- Pure models are catalogued but unwired: `tools/audit_model_wiring.py` counts WIRED=0, PARTIAL=3, UNWIRED=33 of 36. Wiring ticket P-GLM-8 (monitor discovery) is in flight.
- Everything above is offline/static record-keeping unless a line cites a guest run; no new hardware claim is made by this section.

### Superseded

Superseded `[A]` notes — earlier text stays as history; where it conflicts with this section, this section controls:

- The §1 four-row roster and the Cycle 32 roster paragraph in §5 are superseded by "Roster now" above (more agents, named worktrees, narrower scopes).
- The §2 single-main-tree dispatch picture (three-worker pool, shared-tree path isolation) is superseded by the worktree-plus-cherry-pick procedure above; non-overlapping ownership still applies, now per worktree.
- Cycle 32's "all offline-only until user approves hardware" posture and its gate-3/build-#166 state are superseded by "Current state" above (#170 loaded, gate 5 pending) and by the approved-plan-plus-preflight gate for any further VM/GPU work.
- Older §5 build/gate states (CCD baseline pending, #162–#166 era notes) are history only; do not dispatch from them.

---

## 7. Lane Roster, File Ownership, Worktree Workflow, Merge Checklist

Lane roster `[A]` at `d04c81b`; where §6 thread titles and this section differ on actual model or scope, this section controls. Live gate state is kept in `docs/GATE_STATUS.md`, not repeated here.

### Roster by lane (actual model)

| Lane | Actual model | Scope |
|---|---|---|
| KMD+VM lead | GPT-6 Luna (Codex) | KMD gates, VM runs under approved plans, HANDOFF gate entries, ControlInterrupt/fence/submit fixes + klog markers |
| Kernel DDI wiring | Muse Ember 1.1 | `dxgk.rs` DDI handlers and call sites, model-to-DDI wiring |
| UMD | Muse Spark 1.3 | Pure-Rust D3D11 UMD (`umd/nvdriver-umd`), caps-handshake fixes |
| Hardening | Muse Ember 1.1 | Panic-site and fuzz hardening slices in assigned trees |
| Display RM controls | Muse Spark 1.3 | RM display-control codecs, DP training planner, head readback, present/vblank audit |
| GPU core models | Muse Spark 1.3 | Pure models in `src/nvidia` (display and GPU) |
| CPL/telemetry | GPT-6 Luna | Control Panel surface and Task Manager telemetry |
| VidPn/SetVisibility + telemetry wiring (GLM) | GLM-5.4 | QueryAdapterInfo/QueryStatistics handlers, SetVis-loop observability |
| Present/submit completion (Ember B1) | Muse Ember 1.1 | Present/submit completion analysis for the explorer hang |
| Blocking census (Ember B2) | Muse Ember 1.1 | StopDevice latency and blocking-step census |
| Static auditors | Muse Ember 1.1 | Read-only audit tools over repo sources and docs (incl. D16 blocking audit) |
| Host-safety/VM protocol | Muse Ember 1.1 | Host-safety preflight, VM run protocol, restart polling |
| Docs | Muse Ember 1.1 | Orchestration, gate-status, and audit docs (this section) |
| Pi-1 coverage closers | — (lane as ticketed) | INF/UMD loading checks and test-coverage follow-ups from the coverage baseline |
| Pi-2 first-modeset model | — (lane as ticketed) | First-modeset/DWM-session model work feeding gate 5 |

### File ownership

Ownership `[A]` for the shared files that collide most often — primary editor only, others by orchestrator assignment:

| File / area | May edit |
|---|---|
| `kernel-wddm/src/dxgk.rs` | Kernel DDI wiring lane (Muse Ember 1.1) as primary editor; KMD+VM lead (GPT-6 Luna) only on orchestrator-assigned gate slices; GLM/Spark only inside their handler regions (QueryAdapterInfo/VidPn, Present/vsync/interrupt) by assignment |
| `kernel-wddm/src/gsp_session/ampere.rs` | KMD+VM lead (GPT-6 Luna) only |
| `src/common/abi/src/lib.rs` | Kernel DDI wiring lane (Muse Ember 1.1) for DDI argument layouts; GPU core models lane (Muse Spark 1.3) for model seams by orchestrator assignment |
| Runner/registration files (`tools/run_offline_parity_checks.py`, the registry in `tools/audit_generated_docs_fresh.py`, `tools/generate_parity_dashboard.py` sections, scorecard registration tests, `AGENTS.md` pointer lines) | Orchestrator only |
| `HANDOFF.md` | KMD+VM lead (GPT-6 Luna) for gate entries; other lanes propose text through the orchestrator |

### Worktree workflow rules

Workflow `[A]` rules, superseding the shared-tree picture in §2:

- Agents never write to the main tree except tickets that explicitly say so; the default is the agent's own worktree (`nvdriver-wt-*` on a `wt/*` branch).
- Never run git checkout, reset, or switch in the main tree; workers do not commit, push, or open PRs from the main tree. Commits happen only on the worktree branch when the ticket says so, and the orchestrator cherry-picks onto `main`.
- One ticket is one worktree slice with non-overlapping ownership (§6); docs-lane work happens in `nvdriver-wt-docs` (`wt/docs`).

### Manual VM restart rule

Restart `[A]` discipline (details in [HOST_SAFETY_PREFLIGHT.md](HOST_SAFETY_PREFLIGHT.md) and HANDOFF §0a166–§0a171):

- Guest restarts are manual and single-shot: the operator issues one guest restart, then polls the guest boot marker. Poll-deadline expiry means unresolved, not failure; never retry, never fall back to a forced QEMU reset.
- No VM launch without a PASS host-safety preflight (with crash acknowledgement when the prior boot was recorded abrupt) and an orchestrator-approved plan.
- The host itself is never restarted or power-cycled by any agent (§6 hard rules still stand).

### Merge and regeneration checklist

Merge `[A]` checklist, run by the orchestrator at cherry-pick time:

1. Cherry-pick the worktree commit(s) onto `main` under the orchestrator identity (§6).
2. Regenerate generated docs: the freshness registry (`WDDM_STUB_INVENTORY`, `DISPLAY_DDI_AUDIT`, `UMD_ABI_AUDIT`, `UNLOCK_PARITY_AUDIT`, `ARCH_MATRIX_AUDIT`, `CPL_ABI_COVERAGE`, `KLOG_TAGS`, `MODEL_WIRING_AUDIT`, `KERNEL_STACK_FRAMES`, `TEST_COVERAGE_MATRIX`, `UNSAFE_SAFETY_AUDIT`, `KMD_WIRING_READINESS`, `IRQL_AUDIT`), plus `PARITY_STATUS` via the dashboard writer and `HANDOFF_STRUCTURE_AUDIT` on demand (volatile snapshot, registry-uncheckable).
3. Baselines shrink only: `tools/irql_baseline.json`, `tools/stack_frame_baseline.json`, `tools/unsafe_safety_baseline.json`, `tools/test_coverage_baseline.json`, `tools/panic_sites_baseline.json`, `tools/blocking_baseline.json`, `tools/klog_budget_baseline.json` — remove entries only as the underlying findings are fixed; never add entries to hide a regression.
4. Add `AGENTS.md` pointer lines for new docs (orchestrator only), after the docs-index audit shows the new doc inbound.
5. Merge gates: docs links, docs index `--strict`, docs metadata `--strict`, evidence-tag audit on touched docs, clean-room `--strict`, generated-docs freshness, parity suite.

### Superseded (§6 notes)

Superseded `[A]` notes for §6 above — history stays, this section controls where they conflict:

- The §6 "Roster now" thread-title list is superseded by the lane table above (actual models and scopes, incl. the GLM/B1/B2/Pi lanes).
- The §6 "Current state" paragraph (counts at `82c0f8f`, P-GLM-8 in flight, shutdown-hang test pending) is superseded: P-GLM-8 and P-GLM-9 landed, wiring counts moved, one #170 restart sample is recorded, and live gate state now lives in `docs/GATE_STATUS.md`.
