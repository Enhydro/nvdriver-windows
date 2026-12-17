# nvdriver-windows — The Official Unofficial NVIDIA Windows Driver

<img width="1376" height="768" alt="nvdriver-windows — The Official Unofficial NVIDIA Windows Driver" src="assets/hero.jpg" />

> **Platform:** This is the **Windows** driver repository. For Linux, see **[`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver)**.

**A 100% Rust, clean-room, open-source, high-performance Windows GPU driver for CUDA, Desktop, and Gaming — built on the architecture and hardware research of [`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver).**

> **Project Status: Early Architecture & Planning**
> Status: GB202 VFIO VM compute workloads have `[VM]` evidence (see `docs/PARITY_AND_UNLOCKS.md`); there is no live scanout/desktop presentation yet on the GA104 gate line (`docs/GATE_STATUS.md`), and this is not a daily-driver release.

---

## Vision & Goals

[`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver) reports `[A]` (its own repo claims) that a clean-room `#![no_std]` Rust kernel driver can reach broad hardware parity on Linux; this Windows port has not independently verified that claim.

**`nvdriver-windows`** builds on that foundation with one ambitious goal: **deliver a complete, fast, 100% Rust, open-source NVIDIA driver for Windows covering CUDA, Desktop, and Gaming.**

### Core Objectives

1. **Full CUDA, Desktop & Gaming Driver**
   - **Desktop:** Native Windows Display Driver Model (WDDM) kernel miniport interfacing with `dxgkrnl.sys`, targeting smooth Desktop Window Manager (DWM) composition, multi-monitor output, HDR, high refresh rates, and VRR / G-Sync.
   - **Gaming:** Low-latency command submission and hardware-accelerated Direct3D 11/12, Vulkan, and OpenGL through clean-room / open user-mode driver layers.
   - **CUDA & AI Compute:** Full GPU compute, PyTorch, `llama.cpp`, NVENC/NVDEC media acceleration, and hardware telemetry without artificial restrictions.
2. **100% All-Rust (`#![no_std]`) End-to-End**
   - Built **entirely in Rust** — no C/C++ driver code. Both the shared GPU hardware core and the Windows WDDM kernel-mode miniport driver (`nvdriver_wddm.sys`) are written in `#![no_std]` Rust using Microsoft's [`windows-drivers-rs`](https://github.com/microsoft/windows-drivers-rs) WDK bindings.
3. **Strict Kernel Hygiene & Memory Safety**
   - Follows `nvdriver`'s strict kernel-mode engineering standards: `#![no_std]`, zero unwind/panic-abort enforcement, strict per-function stack-frame limits, no unintended floating-point/SIMD in kernel paths, explicit DMA/MMIO lifetimes, and reproducible offline verification before touching physical hardware.
4. **Shared `#![no_std]` Rust Hardware Core**
   - Reuse and collaborate on the OS-independent Rust GPU core from `nvdriver` (MMIO, MMU/page tables, FIFO/runlists, GSP-RM transport, power/thermal telemetry, and pre-GSP bring-up) behind a clean OS abstraction boundary.
5. **No Artificial Software Locks**
   - Follow `nvdriver`'s principle of giving users full control of hardware they own: Goal: Resizable BAR enabled by default `[A]` policy, unlocked NVENC sessions `[A]` policy, unrestricted hardware telemetry, PCIe P2P where supported by silicon, and broad multi-generation coverage across Maxwell through Blackwell; live-silicon status per `docs/PARITY_AND_UNLOCKS.md`.

---

## GPU Support Matrix

Every discrete NVIDIA GPU series this driver targets, ordered newest (Rubin) to oldest (Maxwell 1), split by silicon family and whether the card has physical display outputs.

- **Core:** WDDM kernel miniport bring-up, Pre-GSP/GSP-RM boot, `nvidia-smi`/NVML, telemetry, clocks and power
- **CUDA:** compute, PyTorch, `llama.cpp`, NVENC/NVDEC
- **Graphics:** Direct3D 11/12, Vulkan, and OpenGL 3D rendering
- **Display:** Windows desktop video output (WDDM VidPn, DWM, DP/HDMI/eDP, HDR, VRR/G-Sync)
- **vs. Proprietary:** measured speedup over the proprietary NVIDIA Windows driver

**Legend:** *(blank)* = supported target, not started · <img src="assets/dial-25.svg" width="16" height="16" alt="25%" align="absmiddle" /> **25%** = offline HAL/firmware wired · <img src="assets/dial-50.svg" width="16" height="16" alt="50%" align="absmiddle" /> **50%** = active silicon bring-up · <img src="assets/dial-75.svg" width="16" height="16" alt="75%" align="absmiddle" /> **75%** = working on silicon (some dies or partial features) · <img src="assets/dial-100.svg" width="16" height="16" alt="100%" align="absmiddle" /> **100%** = verified `[VM]` (VFIO passthrough) or `[H]` (bare metal), tagged per row · `n/a` = no physical video outputs.

| GPU Series | Arch / Silicon | Core | CUDA | Graphics | Display | vs. Proprietary |
|---|---|:---:|:---:|:---:|:---:|:---:|
| **Rubin Datacenter** (`GR100`) | Rubin (`GR100`) | | | | `n/a` | |
| **Blackwell Datacenter** (`GB300`, `GB200`, `B300`, `B200`, `B100`) | Blackwell 1 (`GB100`/`GB102`) | | | | `n/a` | |
| **RTX PRO Blackwell Server** (`RTX PRO 6000 Blackwell Server`) | Blackwell 2 (`GB202`) | | | | `n/a` | |
| **RTX PRO Blackwell Workstation** (`6000`–`500`, Desktop & Laptop) | Blackwell 2 (`GB202`–`GB207`) | | | | | |
| **GeForce RTX 50 Series** (`5090`–`5050`, Desktop & Laptop; `GB10`) | Blackwell 2 (`GB202`–`GB207`/`GB10B`) | | | | | |
| **Hopper Datacenter** (`GH200`, `H200`, `H100`, `H800`, `H20`) | Hopper (`GH100`) | | | | `n/a` | |
| **Ada Datacenter Headless** (`L20`, `L4`, `L2`) | Ada (`AD104`/`AD107`) | | | | `n/a` | |
| **Ada Workstation & Display Datacenter** (`L40S`, `L40`, `RTX 6000`–`500 Ada`) | Ada (`AD102`–`AD107`) | | | | | |
| **GeForce RTX 40 Series** (`4090`–`4050`, Desktop & Laptop) | Ada (`AD102`–`AD107`) | | | | | |
| **Ampere Datacenter HBM** (`A100`, `A800`, `A30`) | Ampere (`GA100`) | | | | `n/a` | |
| **Ampere Datacenter PCIe Headless** (`A16`, `A10`, `A10G`, `A2`) | Ampere (`GA102`/`GA107`) | | | | `n/a` | |
| **Ampere Workstation & Display Datacenter** (`A40`, `RTX A6000`–`A400`) | Ampere (`GA102`–`GA107`) | | | | | |
| **GeForce RTX 30 Series** (`3090 Ti`–`3050`, `RTX 2050`/`MX570`) | Ampere (`GA102`–`GA107`) | | | | | |
| **Ampere Mining** (`CMP 170HX`, `90HX`, `70HX`) | Ampere (`GA100`/`GA102`/`GA104`) | | | | `n/a` | |
| **Tesla T4** | Turing (`TU104`) | | | | `n/a` | |
| **Quadro RTX / TITAN RTX / T-Series** (`RTX 8000`–`3000`, `T1200`–`T400`) | Turing (`TU102`–`TU117`) | | | | | |
| **GeForce RTX 20 Series** (`2080 Ti`–`2060`, Desktop & Laptop) | Turing (`TU102`–`TU106`) | | | | | |
| **GeForce GTX 16 Series** (`1660 Ti`–`1630`, Desktop & Laptop; `MX550`/`MX450`) | Turing (`TU116`–`TU117`) | | | | | |
| **Turing Mining** (`CMP 50HX`, `40HX`, `30HX`) | Turing (`TU102`/`TU106`/`TU116`) | | | | `n/a` | |
| **Tesla V100** (`SXM2`, `SXM3`, `PCIe 16GB/32GB`, `V100S`) | Volta (`GV100`) | | | | `n/a` | |
| **Quadro GV100 / TITAN V** | Volta (`GV100`) | | | | | |
| **CMP 100-210** | Volta (`GV100`) | | | | `n/a` | |
| **Tesla P100** (`SXM2`, `PCIe 12GB/16GB`) | Pascal (`GP100`) | | | | `n/a` | |
| **Tesla P40 / P6 / P4** | Pascal (`GP102`/`GP104`) | | | | `n/a` | |
| **Quadro Pascal & TITAN** (`Quadro GP100`, `P6000`–`P400`, `TITAN Xp`, `TITAN X`) | Pascal (`GP100`–`GP107`) | | | | | |
| **GeForce GTX 10 / GT 10 Series** (`1080 Ti`–`1010`, Desktop & Laptop; `MX350`–`MX150`) | Pascal (`GP102`–`GP108`) | | | | | |
| **Pascal Mining** (`P102-100`, `P104-100`, `P106-100`, `P106-090`) | Pascal (`GP102`–`GP106`) | | | | `n/a` | |
| **Tesla Maxwell** (`M60`, `M40`, `M10`, `M6`, `M4`) | Maxwell 2/1 (`GM20x`/`GM107`) | | | | `n/a` | |
| **Quadro Maxwell & TITAN** (`M6000`–`M520`, `K2200`–`K620`, `NVS 810`, `GTX TITAN X`) | Maxwell 2/1 (`GM20x`/`GM107`) | | | | | |
| **GeForce GTX 900 Series** (`980 Ti`–`950`, Desktop & Laptop) | Maxwell 2 (`GM200`–`GM206`) | | | | | |
| **GeForce GTX 750 Ti / 750 / 745 & `800M`/`900M`** (`MX130`/`MX110`) | Maxwell 1 (`GM107`–`GM108`) | | | | | |

Notes:
- **vs. Proprietary** will show real-silicon deltas vs. stock NVIDIA Windows drivers as head-to-head benchmarks are run.
- **Older GPUs:** Pre-Maxwell GPUs (Kepler, Fermi, Tesla) are outside the driver scope.
- Progress will be updated here as Windows WDDM bring-up, CUDA, graphics, and display milestones are verified in a VFIO VM `[VM]` or on bare metal `[H]`, tagged per milestone.

---

## High-Level Architecture

```mermaid
flowchart TD
    UM["Windows User-Mode Clients<br/>(Desktop / DWM · Direct3D 11/12 · Vulkan · OpenGL · CUDA / AI)"]
    UMD["Open User-Mode Driver Layer (UMD)<br/>(WDDM Graphics UMD · Vulkan ICD · CUDA / Compute Runtime)"]
    DXG["Windows Graphics Kernel<br/>(dxgkrnl.sys — WDDM)"]
    KMD["nvdriver-windows KMD (.sys) — Pure #![no_std] Rust<br/>(WDDM Miniport via windows-drivers-rs: PCIe/DMA/IRQ, VidPn Display, VidMm/VidSch)"]
    CORE["Shared #![no_std] Rust GPU Core<br/>(from nvdriver/nvdriver: HALs, MMU, FIFO, GSP-RM, NVENC/NVDEC, Telemetry)"]
    HW["NVIDIA Discrete PCIe GPUs<br/>(Maxwell · Pascal · Volta · Turing · Ampere · Ada · Blackwell)"]

    UM --> UMD --> DXG --> KMD --> CORE --> HW
```

---

## Roadmap

- **Phase 1 — Foundation & All-Rust WDK Build Infrastructure**
  - Extract / align the OS-agnostic `#![no_std]` Rust core interface with [`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver).
  - Set up a 100% Rust Windows Driver Kit (WDK) build pipeline (`windows-drivers-rs` / `cargo-wdk`), kernel ABI/stack hygiene checks, and a test-signed VM / VFIO passthrough harness.
- **Phase 2 — Device Bring-Up, Telemetry & CUDA Compute**
  - Pure-Rust WDDM miniport skeleton (`DriverEntry`, `DxgkInitialize`, PCIe BAR/MMIO mapping, DMA, MSI-X interrupts).
  - GSP-RM & pre-GSP hardware bring-up on Windows, GPU virtual memory & command submission, CUDA/AI compute execution, live thermal/clock/power telemetry, and clean unload/reset recovery.
- **Phase 3 — Desktop Display Output**
  - VBIOS DCB connector enumeration, EDID parsing, VidPn topology negotiation, multi-monitor modesetting, VRR, and smooth Windows Desktop Window Manager (DWM) composition.
- **Phase 4 — Full Gaming & Hardware-Accelerated Graphics**
  - Full WDDM `VidMm` / `VidSch` paging & scheduling integration, hardware-accelerated Vulkan, Direct3D 11/12, and OpenGL user-mode layers, NVENC/NVDEC media acceleration, and real-world gaming & CUDA benchmarks.

---

## Build & Test (Offline)

Prerequisites (Windows `x86_64`, Visual Studio 2022 Build Tools, Windows SDK/WDK, LLVM, `rustup` MSVC toolchain, Python as `python` on PATH) are listed in [docs/INSTALL.md](docs/INSTALL.md) §1 and verified in [docs/WINDOWS_HOST_RESUME_GUIDE.md](docs/WINDOWS_HOST_RESUME_GUIDE.md) §2. From the repo root, build the WDDM miniport (`target\wddm\nvdriver_wddm.sys`):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\build_sys.ps1
```

Run the full offline gate (formatting, `clippy -D warnings`, workspace tests, INF lint, `.sys` build, and PE hygiene gate):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\validate_all.ps1
```

Change core behavior in `src/nvidia/` (`nv-win-core`, OS-agnostic GPU hardware core), wire/WDDM ABI codecs in `src/common/abi/` (`nv-win-abi`), and Windows KMD DDI handlers in `kernel-wddm/`; see the layout map in [AGENTS.md](AGENTS.md).

---

## Documentation

- [docs/INSTALL.md](docs/INSTALL.md): Planned Windows WDK / `cargo-wdk` build prerequisites, test-VM setup, and safe rollback to stock `nvlddmkm.sys`.
- [docs/WINDOWS_HOST_RESUME_GUIDE.md](docs/WINDOWS_HOST_RESUME_GUIDE.md): Resuming on a Windows PC — verified prerequisites, the `tools/validate_all.ps1` gate, VFIO-to-Windows-host mapping, safety rules, and copy checklist. Static guide `[A]`, not GPU/VM-verified.
- [docs/PARITY_AND_UNLOCKS.md](docs/PARITY_AND_UNLOCKS.md): Full 43-chip + Rubin architecture table, Windows verification status, and target unlocked hardware capabilities.
- [docs/GPU_BRINGUP_GUIDE.md](docs/GPU_BRINGUP_GUIDE.md): Safe Windows GPU bring-up via disposable VFIO Windows VMs, KDNET WinDbg debugging, and crash dump capture.
- [docs/WDK_COMPAT.md](docs/WDK_COMPAT.md): Windows 10/11 WDDM & WDK (`windows-drivers-rs`) compatibility rules and IRQL constraints.
- [docs/OFFLINE_TESTING.md](docs/OFFLINE_TESTING.md) & [docs/REPLAY_TESTING.md](docs/REPLAY_TESTING.md): Offline unit/oracle testing and stock Windows driver replay methodology.
- [docs/EVO_KLOG_ANALYZER.md](docs/EVO_KLOG_ANALYZER.md): Offline analyzer that turns Evo scanout-gate klog dumps into per-gate PASS/FAIL/INCONCLUSIVE reports.
- [docs/FUZZ_SUITE.md](docs/FUZZ_SUITE.md): Deterministic decoder fuzz/robustness suites for `nv-win-abi` wire decoders and public `nv-win-core` parsers (`tools/run_fuzz_suite.sh`).
- [docs/MODEL_WIRING_AUDIT.md](docs/MODEL_WIRING_AUDIT.md): Generated pure-model-to-KMD wiring coverage audit (`tools/audit_model_wiring.py`): which `src/nvidia` models `kernel-wddm` actually calls.
- [docs/KMD_WIRING_READINESS.md](docs/KMD_WIRING_READINESS.md): Generated DDI-to-model readiness matrix (`tools/audit_kmd_readiness.py`): which pure model backs each stub/partial DDI handler and what blocks wiring it.
- [AGENTS.md](AGENTS.md) & [CLAUDE.md](CLAUDE.md): Agent REA-first workflow, pure-Rust Windows kernel hygiene, safety rules, and PR review gate.
- [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) & [HANDOFF.md](HANDOFF.md): Contribution guidelines, private vulnerability reporting, and engineering log.

---

## Clean-Room Policy & Disclaimer

- **Strict clean-room development:** This repository contains **zero** proprietary NVIDIA binaries, firmware blobs, SDK headers, or copied/decompiled code. Any firmware required by the hardware (such as signed GSP firmware) is loaded from the user's own system at runtime and is never redistributed here.
- **Independent project:** `nvdriver-windows` is an independent, unofficial open-source project and is **not** affiliated with, endorsed by, or sponsored by NVIDIA Corporation or Microsoft Corporation. All trademarks belong to their respective owners.

---

## Contributing & Credits

Interested in pure-Rust Windows WDDM kernel drivers, `#![no_std]` systems programming, GPU bring-up, CUDA compute, or open-source graphics/gaming stacks? Open an issue or PR to help shape Phase 1!

Built upon the pioneering open-source work of **[`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver)** (Eric Hartford and all `nvdriver` contributors).

## License

Released under the [MIT License](LICENSE).
