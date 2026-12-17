# Open-licensed papers and kernel design documents [A]

Companion to [../OPEN_SOURCE_REFERENCES.md](../OPEN_SOURCE_REFERENCES.md),
synthesising PAPER-1 and PAPER-2 (`[A]`, 2026-12-17). **Class key:**
every included row here is **Class O** (open-licensed); only items with
an explicit open license (CC BY / CC BY-SA / CC0, or
MIT/Apache/BSD/GPL/LGPL) are included, each with its URL and license.
**Class C** (public Microsoft WDK/Learn docs and public industry
specifications allowed by AGENTS.md as short-form contract citations,
not open source) is recorded in the main doc / ROUND2_SOURCES, not as
paper backing. arXiv's default non-exclusive license and USENIX
free-to-read papers are **not** open licenses and are excluded (§4).
Short quotes only; no paper closes a probe-required flip OPEN, and
nothing here upgrades a `[VM]`/`[H]` claim.

## 1. GPU internals papers (PAPER-1) [A]

**All rows are license-verified paper/report entries `[A]`;** URL is
the license-bearing copy (cite that URL, not a rights-retained venue
copy).

| ID | Paper (venue/year) | URL | License | Backs work area / what it answers |
|---|---|---|---|---|
| P-01 | Demystifying Ampere (2022) | [arxiv.org/abs/2208.11174](https://arxiv.org/abs/2208.11174) | CC BY 4.0 | Ampere instruction/memory/tensor-core latencies; submit-model and simulator cost assumptions (no display/FIFO/MMU) |
| P-02 | Analyzing Modern GPU Cores (2025) | [arxiv.org/abs/2503.20481](https://arxiv.org/abs/2503.20481) | CC BY 4.0 | Core issue/regfile/memory-pipeline RE; engine-push and SimGpu oracle assumptions |
| P-03 | Dissecting Blackwell with Microbenchmarks (2025) | [arxiv.org/abs/2507.10789](https://arxiv.org/abs/2507.10789) | CC BY 4.0 | Blackwell (RTX 5080) vs H100 latency/energy trends; parity tracking |
| P-04 | Microbenchmarking Blackwell In-Depth (2025) | [arxiv.org/abs/2512.02189](https://arxiv.org/abs/2512.02189) | CC BY 4.0 | TMEM/FP4/FP6 detail; same lineage as P-03, not independent corroboration |
| P-05 | Blueprint, Bootstrap, and Bridge: GPU-CC (2025) | [arxiv.org/abs/2507.02770](https://arxiv.org/abs/2507.02770) | CC BY 4.0 | FSP/GSP/SEC2/CE engine roles and secure-boot chain shape; W1/W2 reasoning at engine level only, no registers/RPC |
| P-06 | GPUVM: GPU-driven UVM (2024) | [arxiv.org/abs/2411.05309](https://arxiv.org/abs/2411.05309) | CC BY 4.0 | Dual page-table/fault-path rationale for VIDMM/UVM model discussion; no PTE formats |
| P-07 | Ember: Practical UVM (2026) | [arxiv.org/abs/2610.13408](https://arxiv.org/abs/2610.13408) | CC BY 4.0 | UVM placement/access-counter design input only (late preprint) |
| P-08 | GPU-Virt-Bench (2025) | [arxiv.org/abs/2512.22125](https://arxiv.org/abs/2512.22125) | CC BY 4.0 | GPU virtualization benchmark taxonomy; honest compute/MCDM scoping only |
| P-09 | Analyzing GPU Perf. in Virtualized Environments (2024) | [mdpi.com/1999-5903/16/3/72](https://www.mdpi.com/1999-5903/16/3/72) | CC BY 4.0 | Generic vGPU observability; case study is Intel GVT-g, not NVIDIA-specific |
| P-10 | MT4G Topology Auto-Discovery (2025) | [arxiv.org/abs/2511.05958](https://arxiv.org/abs/2511.05958) | CC BY 4.0 | Runtime topology/memory discovery method for probe and W3 readback planning |
| P-11 | Numerical Behavior of Tensor Cores (2021) | [peerj.com/articles/cs-330](https://peerj.com/articles/cs-330) | CC BY 4.0 | Tensor-core numeric assumptions (Volta–Ampere); no driver facts |
| P-12 | DGX-A100 vs DGX-2 power/thermal (2021) | [mdpi.com/1996-1073/14/2/376](https://www.mdpi.com/1996-1073/14/2/376) | CC BY 4.0 | Ampere systems DVFS/power-state behavior assumptions; no PMU programming facts |
| P-13 | DAMSEL artifact (2021) | [zenodo.org/records/5788531](https://zenodo.org/records/5788531) | CC BY (verify exact version) | Parallelism-aware microbenchmark code/data test-design input (Pascal–Ampere) |
| P-14 | Peres, Toulouse Libre decks (2012) | [toulibre2012_intro.pdf](https://publications.mupuf.org/files/toulibre2012_intro.pdf), [deeper_look.pdf](https://publications.mupuf.org/files/toulibre2012_deeper_look.pdf) | CC BY-SA 3.0 | EDID/CRTC/scanout orientation only; pre-Maxwell, no EVO methods or flip facts |
| P-15 | CUDA Locality Domains on Blackwell (2026) | [arxiv.org/abs/2611.07535](https://arxiv.org/abs/2611.07535) | CC BY-SA 4.0 | Future multi-die placement modeling only; very recent, no driver internals |
| P-16 | Performance of Confidential Computing GPUs (2025) | [arxiv.org/abs/2505.16501](https://arxiv.org/abs/2505.16501) | CC BY 4.0 | Caution that CC mode changes engine/boot behavior; performance study only |

## 2. Scheduling, display, OS and Rust design docs/papers (PAPER-2) [A]

**Rows P2-01–P2-08 are living kernel docs/code, rows P2-09–P2-17 are
CC-licensed papers/talks `[A]`;** pin a kernel version at pull-in time
and never quote large GPL code bodies.

| ID | Item (venue/year) | URL/path | License | Backs work area / what it answers |
|---|---|---|---|---|
| P2-01 | `dma-fence` design/API | torvalds/linux `drivers/dma-buf/dma-fence.c` (DOC blocks) | GPL-2.0-only SPDX | Fence cross-driver contract, timeout/hang recovery, force-complete; TDR and flip token completion rules |
| P2-02 | DRM GPU scheduler | torvalds/linux `drivers/gpu/drm/scheduler/sched_main.c` | MIT permission header in file | Entity/credit/FIFO queue model; SUBMIT/HWQ software-queue reference |
| P2-03 | KMS pipeline + atomic state | torvalds/linux `Documentation/gpu/drm-kms.rst` | GPL-2.0 kernel docs | Static pipeline and atomic validate-then-apply/TEST_ONLY discipline mapped to CommitVidPn |
| P2-04 | Vblank handling | torvalds/linux `drivers/gpu/drm/drm_vblank.c` | MIT-style permission header | Hardware-vblank completion semantics; fake-software-vblank anti-pattern |
| P2-05 | EDID/DisplayID/CTA parsing | torvalds/linux `drivers/gpu/drm/drm_edid.c` | MIT-style permission header | EDID/CTA/VSDB/VRR parsing behavior (facts only) |
| P2-06 | Nouveau/NVKM + GSP docs | torvalds/linux `Documentation/gpu/nouveau.rst` | GPL-2.0+ OR MIT SPDX | NVKM memory/submission abstraction, GSP message-queue kernel-doc pointers |
| P2-07 | nova-core Rust driver | torvalds/linux `drivers/gpu/nova-core/driver.rs` | GPL-2.0 SPDX | BAR0/BAR1 slot shift, GSP boot wait, self-test ordering precedent |
| P2-08 | Kernel Rust docs | torvalds/linux `Documentation/rust/general-information.rst` | GPL-2.0 SPDX | `#![no_std]` core-only rule, abstractions-vs-bindings, clippy guidance |
| P2-09 | GVM elastic/isolated GPU sharing (ASPLOS'27) | [samkumar.org PDF](https://www.samkumar.org/papers/gvm_asplos2027.pdf) | CC BY 4.0 | VidMm/paging analogue: per-container accounting, proactive swap via GPU page tables, privileged preemption |
| P2-10 | nvtaskset hardware compute partitioning (ECRTS'25) | [Dagstuhl LIPIcs HTML](https://drops.dagstuhl.de/storage/00lipics/lipics-vol335-ecrts2025/html/LIPIcs.ECRTS.2025.21/LIPIcs.ECRTS.2025.21.html) | CC BY 4.0 | MPS/channel-limit implicit-sync warning for channel/runqueue sizing |
| P2-11 | Rusty Linux: Advances in Rust for Linux (ESEM'24) | [arxiv.org/abs/2407.18431](https://arxiv.org/abs/2407.18431) | CC BY 4.0 | Rust kernel size/panic/generics guidance; hygiene checklist |
| P2-12 | KernelGPT (ASPLOS'25) | [arxiv.org/pdf/2401.00563](https://arxiv.org/pdf/2401.00563) | CC BY 4.0 | Spec-synthesis loop for a future escape-surface fuzz harness (not a SimGpu replacement) |
| P2-13 | Snowplow (ASPLOS'25) | [Purdue PDF](https://www.cs.purdue.edu/homes/pfonseca/papers/asplos25-snowplow.pdf) | CC BY 4.0 | Learned kernel fuzz mutator; reserve until a fuzz harness exists |
| P2-14 | cuFuzz (OOPSLA'26) | [arxiv.org/abs/2603.12485](https://arxiv.org/abs/2603.12485) | CC BY 4.0 | Whole-program GPU fuzz design (NVBit coverage, sanitizer/coverage split) |
| P2-15 | Sifter (MobiCom'22) | [NSF PAR PDF](https://par.nsf.gov/servlets/purl/10415504) | CC BY 4.0 | Attack-surface filter concept for `DxgkDdiEscape`/ioctl hardening backlog |
| P2-16 | elaTCSF VRR flicker (SIGGRAPH Asia'24) | [arxiv.org/abs/2503.16759](https://arxiv.org/abs/2503.16759) | CC BY 4.0 | Flicker-free VRR range policy rationale only (cite arXiv URL; ACM copy rights-retained) |
| P2-17 | Ripard, intro to Linux DRM (Kernel Recipes'17) | [Bootlin PDF](https://bootlin.com/pub/conferences/2017/kr/ripard-drm/ripard-drm.pdf) | CC BY-SA 3.0 | Beginner-readable KMS history/design-intent complement to P2-03 |

## 3. Area coverage and remaining gaps [A]

**No included paper closes any probe-required flip OPEN `[A]`.**

| Work area | Best paper/doc backing | Gap that remains |
|---|---|---|
| Flip/vblank completion | P2-04 (+ P2-01 fence contract) | Windows DWM token semantics — no paper; stays probe/contract (U1) |
| TDR | P2-01 cross-driver fence contract | WDDM TDR flow is Microsoft Learn (excluded; cite-only) |
| Hardware queues | P2-02, P2-09, P2-10 | WDDM 2.4+ monitored-fence/hw-queue contract is Learn-only |
| VidMm/paging | P2-09 analogue | Exact VidMm policy unpublished; GVM transfers mechanisms, not constants |
| Display modeset / EVO | P2-03, P2-04, P2-17 | GA104 EVO specifics stay with open headers/code; no CC EVO paper |
| Present pacing / VRR | P2-16 policy rationale | No CC driver-level pacing paper; policy rests on open code + contract docs |
| GSP-RM boot | P-05 (engine/boot shape), P-05 §6 bootstrap context | No CC paper gives registers, RPC layouts or `0x801813` transport |
| Power/clock/thermal | P-12 (+ P-03 energy data) | Systems-level only; no PMU register/DVFS-control facts |
| MMU/GMMU | P-06, P-07 system-level UVM | No PTE formats/TLB geometry/fault registers; open headers/code only |
| Runlist/preemption, copy engine | None (P-05 mentions CE role) | Open code/manuals only; all on-topic papers failed the license rule |
| Compute/tensor cores | P-01, P-02, P-11, P-03/P-04 | Per-generation numeric/latency assumptions only |
| Rust kernel hygiene / fuzzing | P2-07, P2-08, P2-11, P2-15 / P2-12–P2-14 | No Windows WDK Rust or WDDM escape-fuzz paper |

## 4. Excluded papers and reports (not open source) [A]

**These are not cited as paper backing anywhere `[A]`;** the gaps they
leave are covered only by open code/manuals listed in the main doc.

| Excluded group | Why (license evidence) |
|---|---|
| arXiv default non-exclusive license only: Dissecting Volta (1804.06826), Turing T4 (1903.07486), Hopper (2501.12084, 2402.13499), GPU memory hierarchy (1509.02308), GPU lineage/async copy (2106.04979), tensor-core dissection (2206.02874), GCAPS/RTGPU/VUDA/Salus/CRAC/CRUM (2406.05221, 2401.16529, 2101.10463, 2605.01352, 1902.04610, 2008.10596, 1808.00117), MIG/TLB/FEPLB/DVFS (2404.18361, 2604.19654, 1610.01784, 2002.07795, 2110.00459, 2501.17752), Klein variable frame timing (2306.01691), HDR gamut (1711.08925) | Non-exclusive/free-to-read only; not a CC/open license; must not be cited as paper backing |
| USENIX papers: Gdev, GPUvm, TimeGraph, GPREEMPT, Empirical Study of Rust-for-Linux | USENIX free-to-read; authors retain copyright, no CC license |
| ACM/IEEE/Springer/Wiley publisher-copyright or author-PDF-only: GPUswap/GPrioSwap (VEE'15/SYSTOR'17), Bakita & Anderson (RTAS'24), Capodieci (EMSOFT'18/RTSS'18), Trans-FW (HPCA'23), Allen demand paging (TACO'24), Price CSRD, Slavenburg SID'20, DAMSEL paper text (ICPE'22), ASPLOS'14 address translation, EoSS SASS, ACSAC'24 Rust security, CHERI CCS'25 (CC BY-ND), StepStone/DR.FUZZ | No open license, or ND/NC form outside the acceptable set |
| CC BY-NC/ND variants: Data-Driven DVFS (2305.06782, CC BY-NC-ND 4.0), Lodger (2612.14113, CC BY-NC-SA 4.0) | Outside the acceptable license set |
| No explicit license on PDFs: Peres PMU power talks (XDC'13/OSPERT'13), Airlie nouveau/GSP LPC 2022–2023 slides, Open-IOV notes (page claims CC-BY-4.0 but repo is NOASSERTION) | No clear open license; conflicting terms treated as not clearly open |
| Microsoft Learn WDDM/VidMm/GpuMmu/TDR/HwFlipQueue pages as paper/copy source; NVIDIA whitepapers and docs.nvidia.com/developer.nvidia.com pages reviewed by the sweeps | Learn is **Class C** citation-only exception (not open source; short contract facts only, no copied text/tables). The specific reviewed NVIDIA whitepapers/docs pages carried no explicit open-source license and are excluded **unless that exact item carries an explicit open-source license** (per-item verification required; public/free-to-read alone is insufficient per DOC-1/AGENTS) |

## 5. Round-2 papers, talks and project docs (PAPER-1b) [A]

**Rows are new PAPER-1b items only `[A]`;** URL is the license-bearing
copy (cite LIPIcs only for Q-01/Q-02, arXiv versions stay excluded).
License is **per item/deck, not per venue**. **No flip or PKG OPEN
moves** with any Q item.

| ID | Item (venue/year) | URL | License | Backs work area / what it answers |
|---|---|---|---|---|
| Q-01 | GCAPS preemptive priority scheduling (ECRTS'24, LIPIcs Vol. 298, DOI 10.4230/LIPIcs.ECRTS.2024.14) | [Dagstuhl LIPIcs](https://drops.dagstuhl.de/entities/document/10.4230/LIPIcs.ECRTS.2024.14) | CC BY 4.0 | Runlist/TSG/timeslice/preemption structure on Tegra-class NVIDIA GPUs; SUBMIT_MODEL/CHANNEL_ALLOC mechanism backing (cite LIPIcs version only, not arXiv 2406.05221) |
| Q-02 | Hardware Compute Partitioning on NVIDIA GPUs (ECRTS'25, LIPIcs, DOI 10.4230/LIPIcs.ECRTS.2025.21) | [Dagstuhl LIPIcs PDF](https://drops.dagstuhl.de/storage/00lipics/lipics-vol335-ecrts2025/LIPIcs.ECRTS.2025.21/LIPIcs.ECRTS.2025.21.pdf) | CC BY 4.0 | Runlist as central arbiter, stream→channel mapping limits, TSG headers/timeslices, SM partitioning (distinct from excluded RTAS'24 Bakita & Anderson paper) |
| Q-03 | GVM elastic/isolated GPU sharing (ASPLOS'27, DOI 10.1145/3845814.3850071) | [samkumar.net PDF](https://www.samkumar.net/papers/gvm_asplos2027.pdf) | CC BY 4.0 | TSG scheduling offloaded to GSP, firmware RPCs for timeslice/preemption; VidMm/paging analogue + W1/W2 context (test code repo license to check at pull-in) |
| Q-04 | Understanding GPU Resource Interference One Level Deeper (ACM SoCC'25) | [ETH PDF](https://anakli.inf.ethz.ch/papers/gpu_interference_socc25.pdf) | CC BY 4.0 | Measured MPS/MIG/green-context interference; HW_QUEUE/submit-model honest performance assumptions |
| Q-05 | Descriptors Are Hard (XDC 2025 talk, Ekstrand) | [XDC 2025 slides](https://indico.freedesktop.org/event/10/contributions/402/attachments/243/327/2025-09-29%20-%20XDC%202025%20-%20Descriptors%20are%20Hard.pdf) | CC BY 4.0 (footer on every sampled page) | UMD descriptor-binding cost-model framing (Vulkan, not WDDM); only CC-footered XDC deck found |
| Q-06 | CUDA++ GB10 machine-code toolchain (Zenodo v2, 2026, DOI 10.5281/zenodo.23578452) | [zenodo.org/records/23677465](https://zenodo.org/records/23677465) | CC BY 4.0 | **Narrow use only:** existence proof that open kernel modules + signed firmware is the sanctioned runtime route; single-author preprint, M16 logs missing — never cite its measurements; code license check at pull-in |
| Q-07 | Navare, Atomic KMS to achieve DP compliance (FOSDEM'18) | [FOSDEM 2018 event page](https://archive.fosdem.org/2018/schedule/event/kms_dp/) | CC BY 2.0 Belgium (event page) | DP link-training failure vs atomic-commit failure distinction (generic DRM/i915 background for DP_LINK_MODEL/FLIP_CHAIN honesty) |
| Q-08 | Herbst, Nouveau status update (FOSDEM'20) | [FOSDEM 2020 event page](https://archive.fosdem.org/2020/schedule/event/nouveau/) | CC BY 2.0 Belgium (event page) | Orientation on nouveau capability boundaries only; no normative facts |
| Q-09 | Nouveau wiki (living docs) | [nouveau.freedesktop.org](https://nouveau.freedesktop.org/) | MIT (wiki index, unless a page says otherwise) | Chip codename/arch mapping and GSP/reclocking status orientation; self-declared approximate |
| Q-10 | envytools hardware docs (`docs/hw/`, 95 `.rst`: fifo/falcon/bus/display/memory) | [github.com/envytools/envytools](https://github.com/envytools/envytools) `docs/hw/` | MIT | Tertiary pre-Ampere text-doc corroboration for FIFO/Falcon/bus; stale 2023, never sole GA10x authority |
| Q-11 | Mesa NVK docs page | [docs.mesa3d.org/drivers/nvk.html](https://docs.mesa3d.org/drivers/nvk.html) | MIT (Mesa docs tree) | NVK requirements/enablement status only; page defers hardware truth to `open-gpu-doc` |
| Q-12 | Cooperative QoS scheduling for multitasking GPUs (IEEE Access 2020) | [ieeexplore.ieee.org/document/9049134](https://ieeexplore.ieee.org/document/9049134) | CC BY 4.0 (Crossref) | Generic two-level OS/device scheduling framing; no NVIDIA internals |
| Q-13 | GPGPU task scheduling in RPC-based GPU virtualization (Symmetry/MDPI 2021) | [mdpi.com/2073-8994/13/3/508](https://www.mdpi.com/2073-8994/13/3/508) | CC BY 4.0 (Crossref) | Caution that a general GPU thread cannot arbitrarily preempt/context-switch from the hypervisor side; RPC-virt only |
| Q-14 | Efficient GPU Cloud Architectures (Springer IJAMT 2024) | [link.springer.com/article/10.1007/s00170-023-11252-0](https://link.springer.com/article/10.1007/s00170-023-11252-0) | CC BY 4.0 (Crossref) | MIG scoping background only; no driver/virtualization internals |

**PAPER-1b ranked order `[A]`:** Q-01, Q-02, Q-03, Q-07, Q-05, Q-04,
Q-10, Q-09, Q-11, Q-06 (narrow only), Q-08, Q-12, Q-13, Q-14. The
Round-1 "no paper for runlist/preemption" gap is partially closed at
mechanism level (Q-01–Q-03); no register layouts and nothing
Windows-specific. WDDM TDR/scheduling still has no open-licensed paper.

### PAPER-1b exclusions (X-01–X-13, not open — do not use) [A]

**Excluded with reasons `[A]`;** license is per-deck, not per-venue, so
future pulls must check the specific PDF.

| ID | Excluded item | Reason |
|---|---|---|
| X-01 | Ekstrand Nouveau/NVK Update (XDC'25); Guillemard Mesh Shaders (XDC'24); Dadap Display Muxes (XDC'24); Baryshkov DP DRM Framework (XDC'25) | No CC license footer in PDF text extraction; free-to-read slides are not open |
| X-02 | Airlie LPC 2022/2023 nouveau/GSP decks | No license statement in either PDF (re-confirmed) |
| X-03 | LPC 2025 Nova GPU workshop talks | No slides on file; per-video CC license not verified |
| X-04 | Kernel Recipes talks incl. Peres graphics/Nouveau | Site/archive pages have no CC statement; individual YouTube attributions unverified |
| X-05 | Bakita UNC 2026 dissertation | No license statement, © author; free PDF only |
| X-06 | Gilman WPI 2021 thesis | Repository rights statement "In Copyright" |
| X-07 | Tanasić UPC/TDX 2017 dissertation | Private research/teaching use only, no commercial use — not open |
| X-08 | Pratheek IISc PhD thesis | Author retains all proprietary rights; archive/distribution only |
| X-09 | Delestrac HAL thesis (2024) | No CC license text found; unverifiable |
| X-10 | Missouri CPU–GPU cluster scheduling thesis | Repository page unreachable; license not verified |
| X-11 | TDR/WDDM scheduling literature beyond Microsoft Learn; 2009 WHDC TDR paper | Learn is cite-only; WHDC paper has no CC license — no open-licensed item found |
| X-12 | arXiv versions of GCAPS/Q-01-class works | arXiv non-exclusive; LIPIcs CC BY versions supersede them (cite LIPIcs only) |
| X-13 | FOSDEM 2016 "Compute Support for Nouveau" slides | Event-page license not individually re-verified; excluded until checked |
