# Open-source references and OPEN-item status [A]

Static synthesis (`[A]`, 2026-12-17) of the open-source research
catalogue (`SRC-1`, `SRC-1b`), the per-OPEN answer sweeps (`SRC-2`,
`SRC-2b`), the ecosystem survey (`SRC-3`), and the paper/repository
sweeps (`PAPER-1`, `PAPER-1b`, `PAPER-2`, `PAPER-3`). Per-item paper
and repository details live in [PAPERS.md](open-sources/PAPERS.md),
[REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md), and
[ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md). **License rule —
two classes (reconciles the open-license rule with the AGENTS.md
citation exception):**

- **Class O (open-licensed):** genuinely open-source / openly licensed
  code, docs, papers, or data, with the exact file/URL and license
  cited. Only Class O may be pulled in/pinned as source or copied (with
  license/attribution compatibility). Merely public or free-to-read
  NVIDIA material without an explicit open license is **not** Class O
  and stays forbidden (AGENTS.md / DOC-1 wording governs on any
  tension).
- **Class C (public contract/standard citation exception):** public
  Microsoft WDK / Windows Learn documentation and public industry
  specifications, which AGENTS.md explicitly allows as implementation
  references. These are **not** open source and are not pulled into the
  repo; cite/summarize short contract facts only, never copy prose,
  tables, or code. Paywalled/member-only standards are not public and
  are excluded in §3.

Rows below state their class: **Class C rows are marked explicitly; all
unmarked rows are Class O**. Short quotes only; no proprietary path,
binary, or decompiled output was read. No claim here upgrades any
`[VM]` or `[H]` status: every "answered" row is header-derived or
Linux-proven, and Windows/GA104 runtime behaviour still needs the named
probe or enabled run.

## 1. License table [A]

**All rows are license facts recorded by the research sweeps `[A]`
(Class key: unmarked = Class O; marked = Class C);** verify per-file
SPDX/current license again at pull-in time.

| Source | URL / path | License | What it may back |
|---|---|---|---|
| NVIDIA `open-gpu-doc` — display classes, GA102/GA100/Turing manuals, DCB/BIOS/Devinit tables, video/host classes | [github.com/NVIDIA/open-gpu-doc](https://github.com/NVIDIA/open-gpu-doc) (head 9fdf5c40, 2026-06-10): `classes/display/`, `manuals/ampere/ga102/`, `manuals/ampere/ga100/`, `manuals/turing/tu104/`, `DCB/`, `BIOS-Information-Table/`, `Devinit/`, `classes/video/`, `classes/host/` | MIT-style repo `LICENSE.md`; headers carry `SPDX-License-Identifier: MIT` | EVO/head/window/cursor methods, notifier and UPDATE field layouts, GA102/GA100/TU104 register manuals, DCB board routing, BIOS/PLL tables, NVENC/NVDEC/VIC method classes. Only tree that ships `clc37a.h` |
| NVIDIA `open-gpu-kernel-modules` (OpenRM) | [github.com/NVIDIA/open-gpu-kernel-modules](https://github.com/NVIDIA/open-gpu-kernel-modules), tag `620.85.02`, commit `f6913565e860631c94879f463d0f3e0a7e7da9e2`: `src/nvidia-modeset/`, `src/common/sdk/nvidia/inc/`, `kernel-open/`, `src/common/inc/swref/` | MIT per file; dual MIT/GPLv2 only when linked as a Linux kernel module (`COPYING`) | NVKMS behavior (reset-before-update, Core-then-Window, semaphore encoding, DP pre/post modeset), RM control definitions, GSP headers and boot sequence, swref ReBAR headers, GMMU hwref. Firmware binaries are not source to copy |
| `nvdriver/nvdriver` | [github.com/nvdriver/nvdriver](https://github.com/nvdriver/nvdriver) (local mirror) | MIT | Already-clean-room Rust sibling core: GSP boot extracts, FIFO/runlist, GMMU, NVKMS/EVO, compute, RM controls |
| Linux `drm/nouveau` (+ NVKM) | [torvalds/linux](https://github.com/torvalds/linux) `drivers/gpu/drm/nouveau/` (pin `b83b037f934ea2bca81cc159e11e6814bb435ac7`) | GPL-2.0 WITH Linux-syscall-note tree; per-file SPDX varies (commonly GPL-2.0 OR MIT) | Display programming behavior, Window-then-Core fallback order, cursor point packing, DP link sequences, FIFO/runlist, GMMU, GSP RPC kernel-doc, flip-fence contrast model. Verbatim porting into MIT core needs a license decision; register facts are the high-value extract |
| Linux `nova-core` (GSP) | torvalds/linux `drivers/gpu/nova-core/` | GPL-2.0 | Emerging Rust GSP `fwctl` / RM-control RPC client infra (partial, in-flight patches) |
| envytools `rnndb` | [github.com/envytools/envytools](https://github.com/envytools/envytools) (head f102b823, 2023-10-26) | MIT | Tertiary register/method cross-check only; stale and thin on Ampere+ |
| Mesa NVK + nouveau Gallium | [gitlab.freedesktop.org/mesa/mesa](https://gitlab.freedesktop.org/mesa/mesa) `src/nouveau/` | MIT core; per-file BSD/SGI exceptions — check SPDX | Userspace pushbuffer/queue/GMMU/sync cross-check; submit-side only, no display modeset |
| Linux PCI core | torvalds/linux `drivers/pci/rebar.c`, `include/uapi/linux/pci_regs.h` | GPL-2.0 | ReBAR decode constants and size-bitmap math |
| QEMU VFIO PCI | [qemu/qemu](https://github.com/qemu/qemu) `hw/vfio/pci.c` (`vfio_setup_rebar_ecap`) | GPL-2.0 | Guest-visible static ReBAR emulation semantics |
| EDK II / OVMF | [tianocore/edk2](https://github.com/tianocore/edk2) `OvmfPkg/RUNTIME_CONFIG.md` | BSD-2-Clause-Patent (verify `License.txt` at pull) | `opt/ovmf/X-PciMmio64Mb` 64-bit MMIO window knob |
| Linux EDID helper | torvalds/linux `drivers/gpu/drm/drm_edid.c` | GPL-2.0 (confirm file SPDX at pull) | EDID/CTA/DisplayID/VIC and HDMI VRR parsing second source |
| `microsoft/Windows-driver-samples` (KMDOD, IndirectDisplay) | [github.com/microsoft/Windows-driver-samples](https://github.com/microsoft/Windows-driver-samples) `video/` | **MS-PL** (OSI-approved; source distributions must remain MS-PL) | **Reference-only**: DDI table and `NTSTATUS` return contracts, display-only stub contrast, INF syntax for PKG-1. No render-only/compute/GPU-PV sample exists |
| Khronos Vulkan-Loader | [github.com/KhronosGroup/Vulkan-Loader](https://github.com/KhronosGroup/Vulkan-Loader) | Apache-2.0 | ICD manifest/loader contract scoping only |
| oneAPI Level Zero | [github.com/oneapi-src/level-zero](https://github.com/oneapi-src/level-zero) | MIT | Loader/header contract scoping only |
| Microsoft DirectML helpers | [github.com/microsoft/DirectML](https://github.com/microsoft/DirectML) | MIT (repo helpers/headers) | Operator headers/DirectMLX planning only; `DirectML.dll` is excluded (§3) |
| NVIDIA `nvtrace-*` | `NVIDIA/nvtrace-tools`, `nvtrace-client`, `nvtrace-samples-cuda` | Apache-2.0 | Perf tracing collection only; resolves no flip OPEN |
| SPICE `qxl-wddm-dod` | [gitlab.freedesktop.org/spice/win32/qxl-wddm-dod](https://gitlab.freedesktop.org/spice/win32/qxl-wddm-dod) (mirror `vrozenfe/qxl-dod`) | Apache-2.0 | Production open WDDM display-only driver: DDI/INF/present contracts (reference only) |
| `virtio-win` guest drivers | [github.com/virtio-win/kvm-guest-drivers-windows](https://github.com/virtio-win/kvm-guest-drivers-windows) | BSD-3-Clause (ISO also ships qxldod Apache-2.0 and GPLv2 files) | Test-sign/INF packaging flow, VFIO bring-up reference |
| IGT / edid-decode / libdisplay-info / libdrm | [igt-gpu-tools](https://gitlab.freedesktop.org/drm/igt-gpu-tools), [edid-decode](https://git.linuxtv.org/edid-decode.git), [libdisplay-info](https://gitlab.freedesktop.org/emersion/libdisplay-info), [libdrm](https://gitlab.freedesktop.org/mesa/drm) | MIT (per-file SPDX check; libdisplay-info test blobs CC-BY-4.0) | KMS vblank/async-flip/VRR test design checklist; three-way EDID/CTA/DisplayID corroboration |
| `windows-drivers-rs` / `cargo-wdk` | [github.com/microsoft/windows-drivers-rs](https://github.com/microsoft/windows-drivers-rs), crates.io `cargo-wdk` | Apache-2.0 (per-file MIT OR Apache-2.0) | Rust WDK build/package workflow patterns only; no display/`dxgkrnl` API subset yet |
| PE/INF checkers: `pefile`, `blint`, `capa`, `wininfparser` | [pefile](https://github.com/erocarrera/pefile), [blint](https://github.com/owasp-dep-scan/blint), [capa](https://github.com/mandiant/capa), [wininfparser](https://github.com/arutar/wininfparser) | MIT / MIT / Apache-2.0 / MIT (verify `LICENSE`; older records say GPL-3.0) | Independent PE parser + mitigation cross-checks; optional capability smoke scan; offline INF parse checks |
| `proptest` / `uefi-rs` / `CuAssembler` / `maxas` / `NVBench` / `Looking Glass` | GitHub crates/projects listed in [REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md) | MIT OR Apache-2.0 / MIT OR Apache-2.0 / MIT / MIT / Apache-2.0 / GPL-2.0 (per row) | Host property tests (dev-dep only), UEFI runner pattern, offline SASS hints (established tools only), compute benchmark notes, VFIO observation (run-only) |
| Ubuntu official documentation (GPU virtualisation page) | [GPU virtualisation page](https://ubuntu.com/os/docs/latest/how-to/virtualization/gpu-virtualization-with-qemu-kvm/) | **CC BY-SA 4.0 unless the individual document says otherwise** — [Official Ubuntu Documentation legal terms](https://help.ubuntu.com/legal.html); page footer "licensed under CC-BY-SA-4.0" (CC BY-SA 4.0 is an open license, distinct from OSI code-license approval) | VFIO/IOMMU passthrough recipe facts (cite/summarize with attribution; QEMU upstream GPL-2.0 remains the implementation source) |
| Linux kernel design docs (`dma-fence`, `drm/scheduler`, KMS atomic, `drm_vblank`, `Documentation/rust`, `nouveau.rst`) | torvalds/linux (rolling `master`; pin at pull) | GPL-2.0 or per-file MIT-style permission header (per row) | TDR/fence contract, scheduler entity/credit model, atomic validate-then-apply, hardware-vblank completion, `no_std` Rust hygiene |
| Openly licensed papers | Per-item URLs and licenses in [PAPERS.md](open-sources/PAPERS.md) | CC BY 4.0 / CC BY-SA 3.0 / CC BY-SA 4.0 | Backs design rationale only: microarchitecture, UVM/paging analogues, GSP/FSP engine boot shape, power/DVFS, VRR policy, fuzzing and Rust hygiene |
| Microsoft Learn (WDDM/PCI docs) | learn.microsoft.com WDDM/PCI pages already cited in-tree | **Class C — citation-only exception, NOT open source** (all rights reserved; allowed as contract reference by AGENTS.md) | Cite/summarize short contract facts only; never copy tables/pages or treat as open-licensed source; prefer pinned CC BY 4.0 MicrosoftDocs repo text when available |
| MicrosoftDocs `windows-driver-docs-ddi`, `windows-driver-docs`, `win32` (SRC-2b) | [windows-driver-docs-ddi](https://github.com/MicrosoftDocs/windows-driver-docs-ddi), [windows-driver-docs](https://github.com/MicrosoftDocs/windows-driver-docs), [win32](https://github.com/MicrosoftDocs/win32) | **CC BY 4.0** docs (`LICENSE`), **MIT** code (`LICENSE-CODE`); win32 CC BY 4.0 | Citable Microsoft contract pages (DXGK handle validation/escape returns, CRTC_VSYNC/DPC/flip/scanline contracts, INF/pnputil, TDR, HVCI checklist, SetupAPI `ERROR_WRONG_INF_STYLE`) — see [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md) §2; AGENTS already allows public Microsoft docs, license recorded per row |
| Round-2 sources (SRC-1b N1–N22, PAPER-1b Q-01–Q-14) | See [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md) and [PAPERS.md](open-sources/PAPERS.md) §5 | MIT / GPL-2.0 / MIT-style permission (Linux DRM headers, no SPDX) / CC BY / CC BY-SA / CC BY 2.0 BE per row | DP Adaptive-Sync DPCD/SDP offsets, interrupt maps/RM vector controls, scanline/vblank RM readbacks, WinImm channel class, GSP heap/RPC pointers, Mesa `nil`/MME sync, runlist/TSG mechanism papers, FOSDEM/XDC talks, MIT project docs |

## 2. Ranked pull-in list [A]

**Merged ranking of the two research reports `[A]`** (docs gaps from
SRC-1 §6; ecosystems from SRC-3 §11). "Pull in" means cite/pin the file
with provenance, not wholesale copy.

1. `nvdriver/nvdriver` (MIT) — GSP boot extracts, FIFO/MMU/NVKMS/compute
   modules; highest reuse-to-license-risk clean-room Rust baseline.
2. `Windows-driver-samples` KMDOD (MS-PL, reference-only) —
   `video/KMDOD/Sample/sampledisplay.inf`, `bdd_ddi.cxx`, `bdd.hxx`,
   `bdd.cxx`, `README.md`: PKG-1 INF syntax, DDI return contracts,
   display-only skeleton contrast.
3. `open-gpu-doc` `classes/display/clc37a.h` (+ `clca7a/b/d/e.h`) (MIT) —
   closes the E1 header gap and advances E2/E3; only tree shipping it.
4. `open-gpu-doc` GA102 manuals `dev_display_withoffset`, `dev_vm`,
   `dev_trim` (MIT) — E4, W3, U4, GMMU format truth for GA10x.
5. `open-gpu-doc` DCB 4.x + `BIOS-Information-Table/` + `Devinit/` +
   `MemoryClockTable/` (MIT) — E4 output routing and ED5 source selection.
6. `open-gpu-doc` GA100 `dev_runlist`/`dev_pbdma`/`dev_timer`/`dev_ram`
   + TU104 `dev_fifo`/`dev_mmu`/`dev_timer` (MIT) — OQ-P1 ingredients,
   U4 candidates, FIFO/runlist evidence.
7. Nouveau `dispnv50/cursc37a.c`, `corec37d.c`, `wndwc67e.c` behavioral
   pins (GPL-2.0 tree) — E2, P2 fallback order, P4 sequences.
8. OpenRM swref ReBAR headers (`ga100`/`gh100`/`gb100`) + `nv-pci.c` +
   `kern_bus_*` WAR pins (MIT) — RQ1, RQ10.
9. Linux `rebar.c`/`pci_regs.h` + QEMU `vfio_setup_rebar_ecap`
   (GPL-2.0) — RQ1 decode, RQ9 guest-exposure expectation.
10. `open-gpu-doc` `classes/video/` (NVENC/NVDEC/CEB6) + GA102
    `dev_hdacodec` (MIT) — video roadmap and HDMI-audio facts.
11. Linux `drm_edid.c` VIC/CTA/DisplayID sections (GPL-2.0) — ED1–ED5
    and VIC 107 corroboration.
12. Mesa NVK `src/nouveau/` GMMU/pushbuffer pins (MIT/BSD/SGI per-file) —
    submit-model cross-check only.

Additional ranked pulls from the paper/repository sweeps (full
per-item lists are in [PAPERS.md](open-sources/PAPERS.md) and
[REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md)):

13. SPICE `qxl-wddm-dod` (Apache-2.0) — production open WDDM
    display-only reference: DDI/INF lessons, flip-proof design, PKG-1.
14. `edid-decode` + `libdisplay-info` (MIT) — completes three-way EDID/
    CTA/DisplayID corroboration with `drm_edid.c` (ED1–ED5).
15. IGT `kms_vblank`/`kms_async_flips`/`kms_vrr` (MIT) — flip/vblank
    completion proof checklist (method, not a hardware answer).
16. Linux kernel design docs `dma-fence`, `drm/scheduler`,
    `drm_vblank`, KMS atomic (GPL-2.0 / per-file MIT headers) — TDR/
    fence contract, queue model, hardware-vblank and CommitVidPn
    rationales (PAPER-2 ranks 1–4).
17. `pefile` + `blint` (MIT) — independent PE hygiene gate cross-checks.
18. `windows-drivers-rs` patterns + `cargo-wdk` trial (Apache-2.0 /
    MIT) — PKG-1/PKG-12 workflow only; no display subset yet.
19. `virtio-win` packaging flow (BSD-3-Clause) + `wininfparser` (MIT,
    verify LICENSE) — PKG-1 INF/test-sign reference.
20. P-02 *Analyzing Modern GPU Cores*, P-01 *Demystifying Ampere*,
    P-05 *Blueprint/Bootstrap/Bridge*, P-12 *DGX-A100* (all CC BY 4.0) —
    microarchitecture/submit assumptions, GSP/FSP engine boot shape,
    Ampere power/DVFS systems data.
21. P-09 GVM (ASPLOS'27, CC BY 4.0), P-16 elaTCSF (CC BY 4.0) —
    VidMm/paging analogue and VRR flicker-range policy input.
22. KernelGPT / Snowplow / cuFuzz + Sifter + Rusty Linux (CC BY 4.0) —
    fuzz-harness strategy, escape attack-surface reduction, Rust
    kernel hygiene.
23. P-03/P-04 Blackwell (one lineage, CC BY 4.0), P-06/P-07 UVM,
    P-10 MT4G, P-08 GPU-Virt-Bench — forward coverage, UVM discovery
    method, virtualization taxonomy; no driver internals.
24. `Looking Glass` (GPL-2.0, run-only), `CuAssembler`+`maxas` (MIT),
    `NVBench` (Apache-2.0), `capa` (Apache-2.0) — VFIO observation,
    later ISA hints, compute benchmark notes, optional secondary PE scan.

Round-2 ranked pulls (SRC-1b N-items and PAPER-1b Q-items, details in
the companion files): 25. N18+N19 `drm_dp.h`/`drm_dp_helper.h` DP
Adaptive-Sync DPCD + SDP layout (closes the DP offset/packet gap);
26. N1+N10 interrupt maps + MC interrupt-vector controls (W3);
27. N13 RM scanline/vblank-counter readbacks (U4); 28. N4 WinImm
channel classes (bit-12 context); 29. N15 Mesa `nil` tiling/format
tables; 30. N11 FIFO/BAR info controls; 31. N14+N21+N22 GSP heap/RPC
pointers; 32. N3 Pascal GMMU/DP-pointer PDFs; 33. N6 Display-CRC;
34. N12 ECC/NVLink read-class control params; 35. N20 AER + VFIO docs;
36. Q-01/Q-02/Q-03 GCAPS/Bakita/GVM runlist-TSG mechanism papers (first
CC BY paper backing for channel/runlist/preemption); 37. Q-07 DP
link-failure vs atomic-commit talk, Q-05 descriptor-cost deck, Q-04
interference, Q-09/Q-10/Q-11 MIT project docs; remaining Q/N items are
background cross-checks.

Not in the top list: `nvtrace-*` (resolves nothing here); `nova-core`
(re-rank when its patches merge); `rnndb` (stale 2023, tertiary only);
P-11/P-13/P-14/P-15/P-16 and other low-applicability items (see
[PAPERS.md](open-sources/PAPERS.md)); `gpu-microbench`/GPGPU-Sim and
other license-blocked artifacts (see [REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md)).

## 3. Excluded material (not open source) [A]

**These were not relied on beyond identification `[A]`** and must not be
pulled into the repo. Class C (public Microsoft contract docs/public
industry specifications) is a citation-only exception in §1, not an
open license; its prose/tables still must not be copied, and
paywalled/member standards are not public and stay excluded here:

| Excluded | Reason |
|---|---|
| `docs.nvidia.com` / `developer.nvidia.com` SDK, driver, CUDA/NVML/NVAPI internals and marketing pages reviewed by the sweeps | Reviewed items carried no explicit open-source license; excluded **unless that exact item carries an explicit open-source license** (per-item verification required); public/free-to-read alone is insufficient per DOC-1/AGENTS |
| `download.nvidia.com` driver binaries (`.run`/`.sys`/`.dll`) and GSP firmware blobs (`.bin`/`.fw`) reviewed by the sweeps | Reviewed closed-source binaries/firmware carried no explicit open-source license; excluded unless that exact item carries one; loading from the user's own system at runtime remains the only sanctioned use |
| NVIDIA SDK headers outside `open-gpu-kernel-modules` / `open-gpu-doc` reviewed by the sweeps | Reviewed SDK headers carry proprietary terms (no explicit open-source license); excluded unless that exact item carries an explicit open-source license; per-item verification required |
| PCI-SIG Resizable BAR ECN PDFs; VESA E-EDID, CTA-861, DisplayPort and HDMI Forum specification PDFs | Member/paywalled/NDA standards — not public, so not in the Class C public-spec citation exception and not Class O; use Linux `drm_edid.c`/`pci_regs.h`/`drm_dp.h` and in-tree section summaries, keeping the no-spec-text-quoted discipline |
| Open-IOV GSP/GSP-RM notes (open-iov.org, GitHub `arthurrasmusson/open-iov`) | License `NOASSERTION`/"Other"; fails the open-license rule until a clear OSI license is published |
| Stock-driver RE artifacts (`~/nvdriver-ref/stock-windows/`, `ghidra-*`, `vbios/`, disassembly, VBIOS dumps, golden captures as code source) | Proprietary and forbidden by AGENTS.md clean-room rule |
| Stock `nvlddmkm.sys`, CUDA toolkit runtime/libs, NVIDIA UMD/Nsight/NVML binary libs reviewed by the sweeps | No explicit open-source license on the reviewed items; excluded unless that exact item carries one (per-item verification required) |
| Windows HLK / WHCP test harness | Closed Microsoft framework |
| GPU-PV host partition driver / `GPUPARAV` | Closed Microsoft and vendor components; no sample source |
| `DirectML.dll` redistributable | Closed license, no source |
| WDK header redistributions as source input | Development license, not open source; public Learn docs of the same contracts are Class C citation-only |
| Microsoft Learn prose/tables as copied text | Class C citation exception only; not open-licensed for verbatim reuse — cite/summarize short contract facts only |
| arXiv papers carrying only the default arXiv non-exclusive license (incl. *Dissecting Volta/Turing/Hopper*, *GPUvm* paper text, *GCAPS*/RTGPU/VUDA, Klein variable frame timing) | Non-exclusive/free-to-read only, **not** an open license; must not be cited as paper backing |
| USENIX papers (Gdev, GPUvm, TimeGraph, GPREEMPT, Rust-for-Linux empirical study) | Free-to-read; authors retain copyright, no CC license |
| ACM/IEEE/Springer/Wiley publisher-copyright papers and author PDFs with no CC license (GPUswap/GPrioSwap, Bakita RTAS'24, Capodieci, Trans-FW, Allen TACO'24, Slavenburg SID'20, CHERI CC BY-ND, etc.) | No open license or ND/NC form outside the acceptable set |
| No-license artifacts/repos: UNC `gpu-microbench`/`nvdebug`, DAMSEL/GT200 code, `dpcd_parser`, F2Asm/`nvdisasm-re`/nvsass-disassembler, Airlie LPC slides, Open-IOV notes | No explicit license, `NOASSERTION`, conflicting terms, or unverified provenance; full list in companion files |
| GPGPU-Sim / Accel-Sim code | GitHub `NOASSERTION`, mixed academic terms |
| `infverif`/`inf2cat` as source; NVIDIA vGPU/GRID docs, Hyper-V GPU-PV host stack, Windows HLK harness | `infverif`/`inf2cat` closed WDK binaries (external validator only). Reviewed NVIDIA vGPU/GRID docs carry no explicit open-source license — excluded unless that exact item carries one (per-item verification required). Hyper-V GPU-PV host stack and HLK harness are closed Microsoft components/commercial framework; not Class O/Class C sources |
| `DocumentSASS`, `cubit` (SASS encoding repos) | Provenance quarantine: encodings inferred from closed-tool (`nvdisasm`) output; derived from proprietary output, so **do not use** and no content is taken from them (see [REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md) §8) |
| Microsoft PE/COFF specification (`pecoff_v93`); VESA DisplayPort standards; CTA-861/HDMI specs; PCI-SIG ECNs/Base Spec | Not open: all-rights-reserved with limited patent covenant / member-only "DISTRIBUTION TO NON-MEMBERS IS PROHIBITED" / CTA "not licensed under an open source license" / PCI-SIG no-license click-through; use repo PE measurements + open `llvm-objdump`, Linux `drm_edid.c`/`drm_dp.h`/`pci_regs.h` instead |
| Round-2 excluded works: theses (Bakita UNC, Gilman WPI, Tanasić UPC/TDX, Pratheek IISc, Delestrac HAL, Missouri), no-CC decks (several XDC/LPC/Kernel Recipes/FOSDEM 2016), WHDC TDR 2009 paper, 404 guessed doc paths, unmerged VFIO RFC | Per-item reasons in [PAPERS.md](open-sources/PAPERS.md) §5 and [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md); "In Copyright"/private-use/no-statement is not open; talk-slide license is per-deck, never per-venue |

## 4. OPEN item status map [A]

**Status legend:** `answered` = open source settles it; `advanced` =
narrows it / supplies half (remainder stays open); `not found` = no
open source addresses it. All cells are static `[A]` evidence; no row
authorizes a hardware write. License shorthand: OGM =
`open-gpu-kernel-modules` (MIT); OGD = `open-gpu-doc` (MIT); NOUV =
`linux-nouveau` (GPL-2.0 tree, per-file SPDX); MS-PL = reference-only
`Windows-driver-samples`; S17 = MS Learn (**Class C citation-only
exception, not open source**; pinned MicrosoftDocs repo rows are
Class O CC BY 4.0 docs).

| Row | OPEN item | Answer status | Citation (file:line + license) | Repo pin / test it unlocks |
|---|---|---|---|---|
| 1 | P1/1b `PRESENT_COUNT` production rule (advance/wrap/reset on re-arm) | **not found** — stays probe-required; no open writer or consumer | OGM `src/nvidia-modeset/lib/nvkms-sync.c:133-134`, `interface/nvkms-sync.h:45` (parse only); layout `clc67d.h:34-54` OGM/OGD MIT | Probe: two consecutive UPDATE completions log count/status/timestamp; keep `proof_count_fresh` + `note_notifier_rearmed` epoch tests labelled modelled assumption, not hardware fact |
| 2 | 1a UPDATE notifier record layout | **answered** | OGM `class/clc67d.h:34-54` MIT; identical `clca7d.h:34-54`; NOUV `include/nvhw/class/clc37d.h:30` | Header-diff pin vs C67D and C37D; `evo_notifier::decode_notifier` already pinned |
| 3 | 1c reset-before-update stale defence | **answered** | OGM `nvkms-sync.c:77-109`, `nvkms-headsurface.c:1896-1919,1990-2004` MIT; NOUV `dispnv50/corec37d.c:82-101` | S1b re-arm → push → sample → ack pin (sampler only post-push under same lock hold) |
| 4 | P2/2a Windows Core/Window UPDATE ordering | **not found for Windows**; both Linux orders answered | OGM `nvkms-evo3.c:3101,3118` MIT (Core-then-Window); NOUV `dispnv50/disp.c:2121-2123,2161-2162,2367` (Window-then-Core) | Probe item 2 (read-only PUT/GET + FINISHED order); keep `evo_publish_ack` adjacency pin (no GET/wait between PUTs) |
| 5 | 2b `INTERLOCK_WITH_WIN_IMM` bit 12 | **answered** for single-window (DISABLE unless WinImm mask includes the window); N4 adds WinImm channel-class context | OGM `class/clc67e.h:91-93`, `nvkms-evo3.c:2833-2870` MIT; OGD `class/clc37b.h`/`clc67b.h` (`0xC37B`/`0xC67B` PUT/GET/UPDATE) MIT | Golden window UPDATE bit12=0 for gate-6 single-window stream; C4 translator rejects any WinImm participant; Windows topology order still row 4 |
| 6 | P3/2c arm-time address source | **not found** (scanout base is a `SET_OFFSET` method; no MMIO latch readback) | OGM `nvkms-evo3.c:3735-3750,1424,7174`, `include/nvkms-utils.h:182-188` (`>>8` = 256-B units) MIT | Probe stays deny-on-unknown; pin `surface_offset` only from C3 registration record |
| 7 | P4/2d inherited window-state quiesce | **advanced** (partial) | OGM `nvkms-evo3.c:1370-1432,6947-6965,3770-3790` MIT | Probe owner + PUT/GET idle + FINISHED before first flip; first-modeset single-layer bypass + NULL unused-planes goldens |
| 8 | P5/2e semaphore ownership, monotonicity, visibility | **advanced** encoding; **not found** binding/visibility | OGM `nvkms-evo3.c:3650-3714`, `class/clc67e.h:96-118` (`SKIP_ACQ` 11, `REL_MODE` 14, release `0x214`) MIT | C3 contract `{dma, offset_dwords, value}` monotonic + fence-linked; encode-stage deny on missing release record |
| 9 | P6/4 scanout aperture translation + GMMU v2 | **answered** format and aperture mechanism | OGM `kernel-open/nvidia-uvm/hwref/turing/tu102/dev_mmu.h:535-560,602-638` (MIT header, no SPDX tag); `ctrl/ctrl0080/ctrl0080dma.h:762-826`; ISO offset `nvkms-evo3.c:3748` + `nvkms-utils.h:182-188` MIT | Root-install encoder pin vs `ctrl0080dma.h`; scanout offset from ISO ctxdma range (1024-B alignment) + `>>8`, GMMU map separate; PDE-vs-PTE aperture-enum asymmetry tests |
| 10 | 3a EVO interlock/UPDATE shape | **answered** | OGM `class/clc67d.h:80-93,153-189`, `clc67e.h:53-58,324-360`, `nvkms-evo3.c:2768-2806,2833-2918` MIT | Already pinned (`audit_evo_constants.py`, `evo_method_stream_diff`); keep Core-then-Window adjacency pin |
| 11 | 3b PUT/GET semantics and `PUT==GET==0` corner | **answered** | NOUV `include/nvhw/class/cl507c.h:60-63`, `dispnv50/disp.c:133-215`; OGM `nvkms-dma.c:37-65` MIT | Probe reads (PUT, GET both channels) already specified; `is_initial_control_state` refuse-on-nonzero at alloc (D5) |
| 12 | OQ-P1 GET ceiling "8" and paired-PUT barrier | **not found** hardware "8" — open drivers use a **5-dword chase pad**; GET-read budget 8 is repo policy/test-contract. Barrier **answered** on Linux | OGM `nvkms-dma.c:32,138` (`NV_DMA_PUSHER_CHASE_PAD 5`), `49-65` (fence before each PUT) MIT; NOUV `dispnv50/disp.c:133-155,159-165` | FLIP-5: ring space by pad-5; keep GET-read budget as named policy pin (full ⇒ Hold/refuse), never described as hardware; source-needle pin: fence token immediately precedes each PUT store, nothing between the two PUTs |
| 13 | 5 display instmem/RAMHT/ctxdma + bind `0x20102` / root `0x801813` | **advanced** (encodings answered; GSP bind route not found); N8 adds GPFIFO user-control pointer | OGM `class/cl0002.h:42`, `ctrl/ctrl0002.h:147-153,169`, `nvos.h:1609-1619` MIT; NOUV `nvkm/subdev/gsp/rm/r535/disp.c:1476-1497,1669-1670,150-155`, `nvkm/engine/disp/ga102.c:135-150`; OGD `class/clc46f.h` → GA100 `dev_pbdma` "User Control Registers" MIT | Keep both encoders (`evo_ctxdma_model` alloc/bind goldens); pin: do not claim GSP bind support — host-write instmem + RAMHT is the only open-proven GSP route |
| 14 | 6 GA104 head-state / SOR / DP readback | **advanced** (partial; no head-state RM GET found) | OGM `ctrl/ctrl0073/ctrl0073dp.h:674,906,1319-1352` (`DP_GET_LINK_CONFIG 0x731360`, `DP_GET_LANE_DATA 0x731345`, `DP_GET_TESTPATTERN 0x731348`); `class/clc67d.h:299-325`; repo PDISP map | DP link config via `0x731360`, head awake via PDISP MMIO — keep evidence classes separate in klog/tests; do not invent a head-state RM control |
| 15 | 7a HDMI VRR (HF-VSDB / gaming block) | **answered** | NOUV `drivers/gpu/drm/drm_edid.c:6226-6251,6379`; OGM `nvkms-hdmi.c:1592-1614` MIT (consumer) | OQ-NEW-5 HDMI half extractor per `drm_parse_hdmi_gaming_info` byte layout + truncation matrix tests |
| 16 | 7b DP Adaptive-Sync DPCD range registers | **answered at offset/packet level** (N18/N19); GA104 enable sequence still needs RM behavioral pin | Linux `include/drm/display/drm_dp.h` (`0x2214` bits, `0x107` bit6) + `drm_dp_helper.h` (`drm_dp_as_sdp` DB0–DB8) MIT-style permission header (no SPDX; ©2008 Keith Packard); OGM `nvkms-types.h:916` MIT (old absence); MicrosoftDocs windows-driver-docs-ddi CC BY 4.0 (DPCD transport DDIs, HLK `Verify DisplayPort` ≥ WDDM 2.7); VESA spec itself excluded | Implement DP Adaptive-Sync packet model/extractor tests citing `drm_dp.h`/`drm_dp_helper.h`; RM `DP_CTRL`/`DP_CONFIG_STREAM` enable-sequence pin remains |
| 17 | U1–U5 Windows contract OPENs (DWM tokens, `FlipImmediateMmIo`, DIRQL/drain cadence, `GetScanLine` truth, fence wrap) | **not found**; U3/U4 **advanced** (Microsoft contract pages + N13 RM readbacks; hardware truth still probe) | OGD headers define `FLIP_TYPE_IMMEDIATE` only (`clc67d.h` notifier block); OGD GA100/TU104 `dev_timer`; OGM `ctrl0073system.h` (`SYSTEM_GET_SCANLINE 0x730104`, `GET_VBLANK_COUNTER 0x730105`, `GET_VBLANK_ENABLE 0x730106`) MIT; MicrosoftDocs windows-driver-docs-ddi CC BY 4.0 (`CRTC_VSYNC` latch semantics, mandatory queued DPC, DMA-before-CRTC, `GetScanLine` fields, `FlipOnVsyncMmIo` obligations, ISR two-call whitelist, single-DPC rule, PresentId range/SetInterruptTargetPresentId, keep-phase) | U1/U2/U5 stay UNVERIFIED; U3/U4 contract half citable, gate-5 source choice and GA104 hardware truth still probe/VM; see rows 35 and [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md) §3 |
| 18 | U6–U9 live gate-6 run, facade wiring, latch concurrency, proof-clear/`registration_ready` | **not found** (no doc substitutes) | Local code/VM tasks only | Gate-6 `[VM]`/`[H]` run and C3b seat work stand |
| 19 | E1 C37A vs C67A cursor class | **answered** for the header gap (GA104 instantiated class still runtime) | OGD `classes/display/clc37a.h` MIT SPDX (only tree shipping it; absent from OGM) | C37A method offsets/fields now citable; hardware class identity still runtime/RM readback |
| 20 | E2/E3 cursor hotspot meaning + cursor image methods | **advanced** (Nouveau behavior only; hardware meaning stays fail-closed) | NOUV `dispnv50/cursc37a.c:41-45`, `headc37d.c:135-149`, `wndw.c:365-368`; OGM `clc67d.h` cursor methods MIT | Keep hotspot fail-closed; typed cursor allocation + golden vectors |
| 21 | E4 RM stream/route/PLL/DSC cold transition | **advanced** (ingredients, not the GA104 GSP-RM recipe) | OGM `ctrl0073dp.h` `DP_CONFIG_STREAM`/`DP_SET_MSA_PROPERTIES`; OGD GA102 `dev_trim`, DCB tables; NOUV GV100/GA102 DP sequences | Exact GA104 GSP-RM cold-transition sequence remains unverified |
| 22 | E5 `UPDATE.SPECIAL_HANDLING` / SV arm contract | **advanced** (GSP-RM arm/ack not found) | OGM `clc67d.h:80-88` `UPDATE_SPECIAL_HANDLING` fields; NOUV `gv100.c` SV1–SV3 direct sequence | Direct-mode sequence settled; GSP-RM arm/ack contract still unverified |
| 23 | RQ1 ReBAR `BAR_SIZE` width 12:8 vs 13:8 | **advanced** (divergence real per arch) | OGM swref GA100 `dev_nv_xve.h` 12:8 vs GH100/GB100 13:8 MIT; Linux `pci_regs.h` 12:8 GPL-2.0 | Resolve per SKU at runtime; decode ≤ code 15 unaffected |
| 24 | RQ2 Ada ReBAR offset | **not found** (mitigated; no AD102 regmap entry) | OGM AD102 regmap absence; Linux chain-walk | Chain-walk only; never hardcode an Ada absolute offset |
| 25 | RQ3 Windows driver-visible resize opt-in | **not found** | S17 cite-only; Linux resize only in OGM `kernel-open/nvidia/nv-pci.c:462-576` MIT | Observe-only posture stands; no config write |
| 26 | RQ4/RQ9 OVMF/QEMU fit + guest ReBAR exposure | **advanced** (repo VM values still runtime reads) | QEMU `hw/vfio/pci.c` `vfio_setup_rebar_ecap` GPL-2.0; EDK II `OvmfPkg/RUNTIME_CONFIG.md` BSD-2-Clause-Patent | Detector expectation settled; read repo VM configuration at runtime |
| 27 | RQ5 VF ReBAR `0x24`, RQ6 invisible segment, RQ8 window base 0 | **not found** (RQ5 out of scope by design; RQ6 owner decision; RQ8 GB202-only) | OGM `nvpcie.h:360,397` MIT; S17 single-`CpuVisible` post-resize guidance only | No VF path; owner decides segment shape; per-arch verify at bring-up |
| 28 | RQ7 30 GiB cap/reserve set, RQ10 Windows power persistence | **advanced**; Windows half **not found** | OGD GA100 `dev_ram`, DCB/BIOS tables; OGM GSP-RM runtime reserves + `kern_bus_*` BUG_3249028 WAR (`nvpcie.h:348,396-397`, `nv-pci.c:462-576`) MIT | Parse reserves from GSP-RM session (no doc constant); detect-don't-repair stands |
| 29 | ED1–ED5 DisplayID/CTA/native-VIC/VIC 107/multi-block retention | **advanced** (3 of 4 descriptor status numerics still unpinned) | NOUV `drivers/gpu/drm/drm_edid.c` GPL-2.0; OGM `NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2` MIT; S17/WinSDK cite-only | Current detect+skip stands; compare VIC 107 row before advertising 4K100; retention sizing is local |
| 30 | W1 WPR/GFW/display-carve reserves | **not found**; **advanced** partial (N14 heap/feature queries only) | GSP boot reports WPR meta (OGM MIT); OGM `ctrl2080gsp.h` `GSP_GET_FEATURES 0x20803601`, `GET_RM_HEAP_STATS 0x20803602`, `GET_LIBOS_HEAP_STATS 0x20803604` MIT; no open doc names GFW/carve ranges | Runtime-sourcing task stands; heap stats can cross-check GSP-RM reserve parsing |
| 31 | W2/GSP RmLink transport for `0x801813` root install | **advanced** (wire/queue pointers; transport still local) | OGM RM control definitions MIT; Linux `nova-core` `gsp.rs`/`regs.rs` GPL-2.0; `Documentation/gpu/nouveau.rst` kernel-doc targets `nvkm/subdev/gsp/rm/r535/rpc.c` + `include/nvkm/subdev/gsp.h` (GPL-2.0+ OR MIT) | Wire/queue definition citable; kernel transport behind deny stub is local work; no GSP bind support claim |
| 32 | W3 GA104 interrupt vector + latch source | **advanced** (vector candidates citable; GA104 pin still probe) | OGD GA102 `dev_display_withoffset` PDISP IRQ regs, TU104 `dev_fifo`/`dev_mmu_fault`; OGD `ampere_interrupt_map.csv` + `turing_interrupt_map.csv` MIT, `gp100-msi-intr.txt` MIT; OGM `ctrl2080mc.h` `0x2080170d/0e/0f/0x20801702` MIT | Vector table/control readbacks for probe design; GA104 vector identity still needs readback |
| 33 | PKG1–15 packaging/gate OPENs (pnputil, DriverVer, UMD, rollback, restart, KD, HLK, Route D, cargo-wdk, etc.) | **not found** for any PKG OPEN — no open doc closes any; PKG-1 gains named error + discriminators only | MS-PL `Windows-driver-samples` `video/KMDOD/Sample/sampledisplay.inf`, `bdd_ddi.cxx` (reference-only); MicrosoftDocs `win32` CC BY 4.0 (`-536870656` = `0xE0000100` `ERROR_WRONG_INF_STYLE`); `windows-driver-docs` CC BY 4.0 (pnputil return values, INF encoding/LF rules, Version section, code 1199 decoration, `Rank`/`SignerScore` log fields, dirid-13 run-from-store rules); S17 cite-only | PKG-1: capture `setupapi.dev.log` (incl. Rank/SignerScore) or run offline `infverif` on exact INF+CAT (encoding/LF excluded; decoration format correct); remaining suspects catalog pairing/run-from-store subdir rename; rest are owner decisions/VM evidence |
| 34 | DDI contract + compute/MCDM scoping (ecosystem) | **advanced / reference only** (no open render-only, compute/MCDM, or GPU-PV sample) | MS-PL KMDOD DDI table (`bdd_ddi.cxx`); Vulkan-Loader Apache-2.0; Level Zero MIT; DirectML helpers MIT (`DirectML.dll` excluded) | DDI return-table contrast and loader/ICD contract scoping only; GPU-PV/compute caps stay honestly "not claimed" |
| 35 | Windows DXGK contract half (handle validation, escape returns, flip/vblank, visibility, TDR, HVCI) | **advanced / contract answered** (Microsoft docs CC BY 4.0); GA104 hardware truth still probe/VM | `windows-driver-docs-ddi` CC BY 4.0 (`DXGKCB_GETHANDLEDATA` `STATUS_INVALID_HANDLE`, `DXGKARG_ESCAPE` returns, `CRTC_VSYNC`, `DXGKCB_NOTIFY_INTERRUPT` DPC/order, `GetScanLine` fields, `FlipOnVsyncMmIo`, `PresentDisplayOnly` `STATUS_PENDING`/TDR, `SetVidPnSourceVisibility` VSync rule, flip-queue/MPO3/`ResetEngine` paging-resubmit rules); `windows-driver-docs` CC BY 4.0 (validate-private-data mandate, TDR, HVCI checklist, C30029 `MmMapIoSpace` ban, CodeIntegrity Event 3087); details [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md) §3 | Cite page-by-page in ESCAPE/TDR/FLIP/HVCI specs; pin `STATUS_INVALID_HANDLE`/escape return mapping in S3/flip tests; audit KMD `MmMapIoSpace` calls; `.sys` HVCI pass still needs its own gate/VM run with CodeIntegrity Event 3087 log |
| 36 | ECC/NVLink control surface + round-2 breadth (N3/N5–N12/N15–N17/N20) | **advanced** (first citable control params; read classes only) | OGM `ctrl2080ecc.h` (`ECC_GET_VOLATILE_COUNTS 0x20803401`, `GET_SRAM_UNIQUE_UNCORR_COUNTS 0x20803402`, `INJECT_ERROR 0x20803403` mutating) + `ctrl2080nvlink.h` (`0x20803001/02`) MIT; Mesa `nil/`/`mme_tu104_sim`/`headers/nvidia` sync MIT; QEMU/Linux docs per [ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md) | Honest-caps/telemetry scoping from read controls; **never enable `ECC_INJECT_ERROR`**; `nil` tiling/format tests as scanout layout second source |
| 37 | Runlist/TSG/preemption mechanism (PAPER-1b Q-01–Q-03) | **advanced** (mechanism backing only; no register layouts, nothing Windows-specific) | Q-01 GCAPS ECRTS'24 LIPIcs CC BY 4.0; Q-02 Bakita ECRTS'25 LIPIcs CC BY 4.0; Q-03 GVM ASPLOS'27 CC BY 4.0 (cite LIPIcs, not arXiv) | SUBMIT/CHANNEL_ALLOC model mechanism citations; GSP-offloaded TSG scheduling context for W1/W2; flip/PKG OPENs unchanged |

### Probe-required six (C4 §10) disposition [A]

**After the open-source sweep `[A]`:** (1) `PRESENT_COUNT` production —
**still probe-required** (row 1); (2) UPDATE ordering + bit12 on Windows —
bit12 **answered** for single-window (row 5), ordering **still
probe-required** for Windows topology (row 4); (3) arm-time address —
**still probe-required / record-unknown** (row 6); (4) window quiesce —
**partially answered** (row 7); (5) semaphore visibility — encoding
**answered**, WDDM fence binding still probe/design (row 8); (6)
per-allocation aperture translation — **answered** for the scanout
mechanism (row 9).

## 5. Papers and open repositories: impact statement [A]

**No paper or repository finds a closer for P1 `PRESENT_COUNT`
production, P2 Windows UPDATE ordering, P3 arm-time address, or any
PKG1–15 packaging OPEN `[A]`.** The probe-required six disposition
above is unchanged by PAPER-1–3 / PAPER-1b and SRC-1b / SRC-2b, as are
U1–U9 and E1–E5. Round-2 does close the DP Adaptive-Sync DPCD offset
and SDP-layout gap (row 16) and the Microsoft contract half of U3/U4/
flip/HVCI (row 35); hardware/GA104 truth and the RM DP enable sequence
still need probe/behavioral pins.

- **Papers (`[PAPERS.md](open-sources/PAPERS.md)`):** 16 CC-licensed GPU
  internals papers, 17 openly licensed scheduling/display/OS/Rust items,
  and Round-2 Q-01–Q-14 (runlist/TSG/preemption mechanism via GCAPS/
  Bakita/GVM LIPIcs/ASPLOS CC BY; FOSDEM/XDC talks; MIT project docs)
  back design rationale/mechanism only. No CC-licensed paper describes
  EVO/display programming (only a 2012 CC BY-SA deck for EDID/CRTC
  orientation); still no register layouts, CE programming, GMMU formats,
  or GSP-RM RPC layouts from papers. The classic *Dissecting*
  Volta/Turing/Hopper, Gdev/GPUvm/TimeGraph, theses, and no-CC decks
  are excluded and must not be cited as paper backing; talk-slide
  license is per-deck, not per-venue. Q-06 is narrow-use only (never
  cite its measurements).
- **Repositories/tools (`[REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md)`):**
  `qxl-wddm-dod` and `virtio-win` back WDDM/INF reference and PKG-1
  hypotheses only; IGT backs a flip/vblank proof checklist (method, not
  an answer); `edid-decode` + `libdisplay-info` give three-way EDID
  corroboration; `pefile`/`blint` back independent PE-gate checks;
  `windows-drivers-rs`/`cargo-wdk` back build workflow only (no
  display/`dxgkrnl` subset); Linux kernel design docs back TDR/fence/
  vblank/atomic/modeset rationale; license-blocked artifacts
  (`gpu-microbench`/`nvdebug`, GPGPU-Sim, `dpcd_parser`, F2Asm) are
  explicitly excluded.
- **Round-2 sources (`[ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md)`):**
  MicrosoftDocs `windows-driver-docs-ddi`/`windows-driver-docs`/`win32`
  (CC BY 4.0 docs, MIT code) give citable DXGK/INF/TDR/HVCI contract
  pages; SRC-1b N1–N22 advance DP Adaptive-Sync offsets, W3 interrupt
  maps, U4 scanline/vblank RM readbacks, WinImm channel class, GSP
  heap/RPC pointers, and Mesa `nil`/MME sync. PECOFF spec, VESA DP,
  CTA-861/HDMI specs, and PCI-SIG ECNs stay excluded.

## 6. Adding new sources [A]

Append one row per source to the matching table: URL/path, license,
what it answers, and which OPEN it touches (or "none — work-area
rationale only"). New papers/repositories go into
[PAPERS.md](open-sources/PAPERS.md),
[REPOS_AND_TOOLS.md](open-sources/REPOS_AND_TOOLS.md), or the current
round file ([ROUND2_SOURCES.md](open-sources/ROUND2_SOURCES.md)); anything
without a clear open license goes to the matching excluded table with
the reason.
