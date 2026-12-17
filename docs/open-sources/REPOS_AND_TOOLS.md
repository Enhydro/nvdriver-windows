# Open-licensed repositories, tools and test suites [A]

Companion to [../OPEN_SOURCE_REFERENCES.md](../OPEN_SOURCE_REFERENCES.md),
synthesising PAPER-3 (`[A]`, 2026-12-17). Every row carries URL and
license; items marked "verify at pull-in" need a per-file SPDX check.
**Class key:** rows here are **Class O (open-licensed)**; **Class C**
(public Microsoft WDK/Learn docs and public industry specifications
allowed by AGENTS.md as short-form contract citations, not open source)
is marked where it appears in the main doc. Reference-only means
extract contracts/lessons, never copy code bodies into the MIT Rust
driver. **No repository here closes a probe-required flip OPEN or a
packaging OPEN.**

## 1. Rust Windows driver infrastructure [A]

**All rows are license-checked repository entries `[A]`;** the WDK API
subset finding is a negative result, not display backing.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| `windows-drivers-rs` (`wdk*` crates) | [github.com/microsoft/windows-drivers-rs](https://github.com/microsoft/windows-drivers-rs) | Apache-2.0 (per-file MIT OR Apache-2.0) | WDM/KMDF/UMDF build/link/package patterns (PKG-1/PKG-12); `ApiSubset` covers Base/Wdf/Gpio/Hid/ParallelPorts/Spb/Storage/Usb only — **no display/`dxgkrnl` subset** |
| `cargo-wdk` | [crates.io/crates/cargo-wdk](https://crates.io/crates/cargo-wdk) | MIT/Apache (lib.rs) | Cargo subcommand wrapping WDK build/sign/package; trial only (0.1.x early), do not displace `tools/build_sys.ps1` without a bake-off |
| Windows-rust-driver-samples | [github.com/microsoft/Windows-rust-driver-samples](https://github.com/microsoft/Windows-rust-driver-samples) | Apache-2.0 | Rust WDM/KMDF/UMDF idiom examples; no display/WDDM sample found |
| `wdk-sys` dxgkrnl coverage | `crates/wdk-build/src/lib.rs`, `crates/wdk-sys/build.rs` in windows-drivers-rs | MIT OR Apache-2.0 | Negative finding: zero `d3dkm`/`dxgk`/`dispmprt` hits; hand-mirrored `nv-win-abi` stays authoritative |

## 2. Open Windows display/miniport drivers [A]

**All rows are license-checked WDDM-relevant repositories `[A]`;**
these are strongest for KMDOD/WDDM contracts and INF/packaging
reference, not for NVIDIA hardware facts.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| SPICE `qxl-wddm-dod` | [gitlab.freedesktop.org/spice/win32/qxl-wddm-dod](https://gitlab.freedesktop.org/spice/win32/qxl-wddm-dod) (mirror [vrozenfe/qxl-dod](https://github.com/vrozenfe/qxl-dod)) | Apache-2.0 (`LICENSE` file) | Production WDDM display-only driver: `DXGKRNL_INTERFACE`/present/modeset/INF lessons, flip/vblank proof design, PKG-1 pnputil clues; reference only |
| `virtio-win` guest drivers | [github.com/virtio-win/kvm-guest-drivers-windows](https://github.com/virtio-win/kvm-guest-drivers-windows) | BSD-3-Clause (ISO also ships qxldod Apache-2.0 and GPLv2 files) | Test-sign/catalog packaging flow (PKG-1), VFIO/QEMU guest bring-up reference |
| Microsoft KMDOD sample (already in main §1) | [video/KMDOD](https://github.com/microsoft/Windows-driver-samples/tree/main/video/KMDOD) | MS-PL (reference-only) | Display-only DDI skeleton; qxl-wddm-dod shows production corrections over it |

## 3. KMS/display test suites and EDID/DP parsers [A]

**All rows are license-checked display test/parser tools `[A]`;**
the DRM tests exercise Linux `/dev/dri`, not WDDM, so extract scenario
checklists and invariants.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| IGT `igt-gpu-tools` | [gitlab.freedesktop.org/drm/igt-gpu-tools](https://gitlab.freedesktop.org/drm/igt-gpu-tools) | MIT (Fedora spec; per-file headers verified in `kms_vblank.c`, `kms_vrr.c`, `kms_async_flips.c`) | `kms_vblank`/`kms_async_flips`/`kms_vrr` proof-design checklist for hardware-sourced completion; DP/MST/EDID scenario cross-checks |
| `libdrm` (`modetest`, `drm_info`) | [gitlab.freedesktop.org/mesa/drm](https://gitlab.freedesktop.org/mesa/drm) | MIT | Connector/mode/capability dump output format and invariants for parser tests |
| `edid-decode` | [git.linuxtv.org/edid-decode.git](https://git.linuxtv.org/edid-decode.git) | MIT | EDID/CTA/vendor/HDMI-VSDB/VRR/DisplayID decode oracle (ED1–ED5); adjudicate disagreements against `drm_edid.c` |
| `libdisplay-info` | [gitlab.freedesktop.org/emersion/libdisplay-info](https://gitlab.freedesktop.org/emersion/libdisplay-info) | MIT (test blobs CC-BY-4.0 — cite, do not absorb) | Structured EDID + DisplayID API and test corpus; ED1/ED5 cross-check |
| Linux `drm_edid.c` / `drm_dp_mst_topology.c` | torvalds/linux `drivers/gpu/drm/` | GPL-2.0 | Already pulled in main §1; closes the DP/MST cross-check row; no standalone clean MST parser found |

## 4. RE / SASS analysis aids (offline hints only) [A]

**All rows are offline analysis aids only `[A]`;** none backs a kernel
seat or becomes a runtime dependency. **Quarantined / do not use:**
`DocumentSASS` and `cubit` are excluded from usable sources (their
encodings are derived from closed-tool `nvdisasm` output — see §8); no
content is taken from them.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| `CuAssembler` | [github.com/cloudcores/CuAssembler](https://github.com/cloudcores/CuAssembler) | MIT | Unofficial SASS assembler; Pascal–Ampere encodings, stale |
| `maxas` | [github.com/NervanaSystems/maxas](https://github.com/NervanaSystems/maxas) | MIT | Maxwell SASS assembler; pre-Ampere ISA hints, stale |
| `KeplerAs` | [github.com/PAA-NCIC/PPoPP2017_artifact](https://github.com/PAA-NCIC/PPoPP2017_artifact) | MIT (survey records) | Kepler artifact; oldest-arch hints only |
| GPU Ocelot | [github.com/gtcasl/gpuocelot](https://github.com/gtcasl/gpuocelot) | BSD-3-Clause | PTX dynamic compilation/analysis; dead upstream, historical |

## 5. Research artifacts, virtualization and observation [A]

**All rows are license-checked tools or reference docs `[A]`;** none is
pulled as code into the driver.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| `NVBench` | [github.com/NVIDIA/nvbench](https://github.com/NVIDIA/nvbench) | Apache-2.0 | CUDA benchmark methodology only; no driver runtime value |
| QEMU `vfio-pci` docs/source | [qemu.org vfio docs](https://www.qemu.org/docs/master/system/devices/vfio.html), [qemu/qemu `hw/vfio/pci.c`](https://github.com/qemu/qemu) | GPL-2.0 | VFIO bring-up docs and guest-visible ReBAR exposure (RQ9); already in main §1 |
| Looking Glass | [github.com/gnif/LookingGlass](https://github.com/gnif/LookingGlass) | GPL-2.0 | Host-side VFIO guest-display observation; run-only, never link |
| `virtio-win` pkg scripts | [github.com/virtio-win/virtio-win-pkg-scripts](https://github.com/virtio-win/virtio-win-pkg-scripts) | BSD-3-Clause | Test-sign/package flow (PKG-1) |
| Linux Hyper-V vPCI docs | [docs.kernel.org/virt/hyperv/vpci.html](https://docs.kernel.org/virt/hyperv/vpci.html) | GPL-2.0 (kernel docs) | DDA terminology/mechanism (Linux host side) |
| Ubuntu official GPU-virtualisation docs | [GPU virtualisation page](https://ubuntu.com/os/docs/latest/how-to/virtualization/gpu-virtualization-with-qemu-kvm/) | **CC BY-SA 4.0 unless the individual document says otherwise** — [Official Ubuntu Documentation legal terms](https://help.ubuntu.com/legal.html); current page footer states CC-BY-SA-4.0 (not OSI-approved as a code license does not make it non-open) | VFIO/IOMMU passthrough recipe facts with attribution; QEMU upstream GPL-2.0 remains the implementation source |

## 6. INF tooling and PE/driver verification [A]

**All rows are license-checked tooling entries `[A]`;** closed WDK
validators stay external-only and are never source pulls.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| `pefile` | [github.com/erocarrera/pefile](https://github.com/erocarrera/pefile) | MIT | Independent PE header/import parser to cross-validate `check_kernel_module.py` reads (PE gate) |
| `blint` (OWASP) | [github.com/owasp-dep-scan/blint](https://github.com/owasp-dep-scan/blint) | MIT | `DllCharacteristics`/NX/ASLR mitigation cross-check (second opinion, not WDDM rules) |
| `capa` | [github.com/mandiant/capa](https://github.com/mandiant/capa) | Apache-2.0 | Optional secondary capability smoke scan; noisy, never sole gate |
| `wininfparser` | [github.com/arutar/wininfparser](https://github.com/arutar/wininfparser) | MIT per GitHub API; older records say GPL-3.0 — **verify LICENSE file** | Offline INF syntax/section checks in CI (PKG-1); parser only |
| `infverif` / `inf2cat` | WDK/eWDK | **Not open source** (Microsoft WDK license) | External validator binaries in a licensed VM only; no open INF linter of comparable authority |

## 7. Rust test frameworks and OS crates [A]

**All rows are license-checked crates `[A]`;** host-side testing value
only.

| Source | URL | License | Backs work area / what it answers |
|---|---|---|---|
| `proptest` | [github.com/proptest-rs/proptest](https://github.com/proptest-rs/proptest) | MIT OR Apache-2.0 | Property-based pure-model tests with shrinking; dev-dependency only, never in `.sys` |
| `uefi-rs` | [github.com/rust-osdev/uefi-rs](https://github.com/rust-osdev/uefi-rs) | MIT OR Apache-2.0 | Firmware test-runner pattern only; no WDDM content |
| `bootloader` crate | [github.com/rust-osdev/bootloader](https://github.com/rust-osdev/bootloader) | MIT OR Apache-2.0 | Not applicable — Windows guest boot is Hyper-V/QEMU firmware |

## 8. Excluded repositories and tools (not clearly open source) [A]

**Not used beyond naming `[A]`;** code must not be pulled.

| Excluded | Reason |
|---|---|
| UNC `gpu-microbench` / `nvdebug` | No explicit open license located (artifact public; "open source" prose is not a license); papers citable as literature only |
| GPGPU-Sim / Accel-Sim | GitHub license `NOASSERTION`, mixed academic terms — not a single clear grant |
| DAMSEL / GT200 microbenchmark repos | No licensed repo found; papers only |
| F2Asm, `edmcman/nvdisasm-re`, `nvsass-disassembler` | License/provenance not verified; encodings derived from closed `nvdisasm` output need audit |
| `DocumentSASS`, `cubit` | **Quarantined — do not use:** SASS encodings inferred from closed-tool (`nvdisasm`) output, so provenance is tainted by proprietary output and cannot be treated as an open-licensed source; no content is derived from them |
| `atseanpaul/dpcd_parser` | No standard license declared |
| `infverif` / `inf2cat` as source | Closed Microsoft WDK binaries (external validators only) |
| NVIDIA vGPU/GRID docs, Hyper-V GPU-PV host stack, Windows HLK harness | Reviewed NVIDIA vGPU/GRID docs carry no explicit open-source license — excluded unless that exact item carries one (per-item verification required); Hyper-V GPU-PV host stack and HLK harness are closed Microsoft components/framework; no open vGPU/GPU-PV implementation found |
| Microsoft Learn prose/tables copied verbatim | **Class C citation exception only** (AGENTS.md): public docs are not open-licensed for verbatim reuse — cite/summarize short contract facts only, never copy text/tables; pinned MicrosoftDocs repo pages are Class O CC BY 4.0 where used |
| `DirectML.dll`, stock NVIDIA binaries/firmware, proprietary ref trees | `DirectML.dll` and reviewed stock NVIDIA binaries/firmware carry no explicit open-source license — excluded unless that exact item carries one; proprietary ref trees are forbidden by AGENTS.md clean-room rule |
