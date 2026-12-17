# Round-2 open sources (SRC-1b and SRC-2b) [A]

Companion to [../OPEN_SOURCE_REFERENCES.md](../OPEN_SOURCE_REFERENCES.md),
synthesising SRC-1b and SRC-2b (`[A]`, 2026-12-17). Only clearly
open-licensed items are included, each with path/URL and license.
**No item here closes P1 `PRESENT_COUNT` production, P2 Windows UPDATE
ordering, P3 arm-time address, or the ReBAR Windows resize seat.**
Probe-required six and packaging OPENs stay open except where a named
discriminator is recorded below.

## 1. SRC-1b new sources N1–N22 [A]

**Rows are new file-level findings only `[A]`;** "touches" names the
OPEN/work area, or "none" for background cross-checks.

| ID | Source (path / URL) | License | What it answers | Touches OPEN |
|---|---|---|---|---|
| N1 | `open-gpu-doc` `ampere/host/ampere_interrupt_map.csv` (267 rows) + `turing/host/turing_interrupt_map.csv` (289) — [Pages](https://nvidia.github.io/open-gpu-doc/ampere/host/) | MIT (repo `LICENSE.md` ©2019) | Interrupt source→leaf→vector/MSI-X map | **W3** (GA104 vector) |
| N2 | `open-gpu-doc` `pascal/gp100-msi-intr.txt` | MIT | Pascal+ MSI-X controller migration (legacy `NV_PMC_INTR_*` removed; MODE/EN_SET/EN_CLEAR/SW added) | W3 controller shape |
| N3 | `open-gpu-doc` `pascal/gp100-mmu-format.pdf` (5 pp.), `pascal/BIT_DISPLAY_PTRS-U-BIT_DP_PTRS-d.pdf` (15 pp.), `pascal/gp100-fbpa.txt` | MIT (cite-and-summarize only; never embed PDF) | GMMU ancestor format; DP link-script pointer table | GMMU model, DP bring-up |
| N4 | `open-gpu-doc` `classes/display/clc37b.h` (`NVC37B_WINDOW_IMM_CHANNEL_DMA 0xC37B`, PUT/GET/UPDATE) + `clc67b.h` (`0xC67B`) | MIT SPDX | Window-Immediate DMA channel is a real channel class with PUT/GET/UPDATE | **P2 bit-12 context**; Windows topology order still open |
| N5 | `open-gpu-doc` `classes/display/clc371.h`, `clc673.h`, `clc671.h`, `clca71/73.h`, `cl867*`/`*71`/`*73` supervisor/display classes + `cl907dcrcnotif.h` | MIT | Supervisor channel + CRC-notify classes (CRC records are not UPDATE counts) | E5 SV context; Display-CRC; none for P1 |
| N6 | `open-gpu-doc` `Display-CRC/display-crc.txt` (per-head per-frame CRC capture) + `gk104-disable-underflow-reporting.txt`, `gk104-disable-graphics-power-gating.txt` | MIT ©2019 headers | Scanout-content verification oracle; underflow/power-gating notes | P4 quiesce verification aid; no address latch readback |
| N7 | `open-gpu-doc` `manuals/volta/gv100/` (23 files incl. `dev_display_head`, `dev_fifo`, `dev_mmu`, `pri_mmu_*`), `turing/tu102/dev_display_withoffset.ref.txt`, `turing/tu102/kind_macros.h`, `volta/gv100/kind_macros.h` | MIT ©2021/2014 headers | Volta/Turing display+FIFO+MMU manuals; kind (memory-format) macros | Cross-gen check for GA102; scanout layout |
| N8 | `open-gpu-doc` `classes/host/clc46f.h` (`TURING_CHANNEL_GPFIFO` points to `dev_pbdma` "User Control Registers"), `classes/dma-copy/clc9b5.h`, `classes/compute/clc9c0.h`, `cla0c0qmd.h` (QMD), `classes/3d/clc997.h`, `classes/twod/`, `inline-to-memory/`, `memory-to-memory-format/` (0039 memfmt) | MIT | GPFIFO user-control doc pointer; CE/compute/3D method surfaces; RAMHT-adjacent PUT/GET doc home | Submit-model/CE roadmap; row 13 pointer |
| N9 | `open-gpu-doc` `MME-MacroMethodExpander/tu104/` (`MME64Group_init.cpp`, `mmebitset.h`, `op.h`, `reg.h`, `pred.h`, `out.h` + README) | MIT ©2020 header | Macro-method expander reference implementation | Push-stream encoding cross-check |
| N10 | OGM `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080mc.h`: `MC_GET_ENGINE_NOTIFICATION_INTR_VECTORS 0x2080170d`, `MC_GET_STATIC_INTR_TABLE 0x2080170e`, `MC_GET_INTR_CATEGORY_SUBTREE_MAP 0x2080170f`, `MC_SERVICE_INTERRUPTS 0x20801702` | MIT SPDX / OGM `COPYING` | RM-side interrupt vector/table query | **W3** |
| N11 | OGM `ctrl2080/ctrl2080fifo.h` (`SET_GPFIFO 0x20801102`, `FIFO_GET_INFO 0x20801109`, `GET_USERD_LOCATION 0x2080110d`) + `ctrl2080bus.h` (`BUS_GET_PCI_BAR_INFO 0x20801803`, `MAP_BAR2 0x20801809`) | MIT | FIFO channel info; runtime RM BAR truth | W2-adjacent, RQ7 (read-only classes) |
| N12 | OGM `ctrl2080/ctrl2080ecc.h` (`ECC_GET_VOLATILE_COUNTS 0x20803401`, `GET_SRAM_UNIQUE_UNCORR_COUNTS 0x20803402`, `INJECT_ERROR 0x20803403`…) + `ctrl2080nvlink.h` (`NVLINK_GET_NVLINK_CAPS 0x20803001`, `GET_NVLINK_STATUS 0x20803002`) | MIT | First citable ECC/NVLink control wire params (read-mostly; `INJECT_ERROR` is MUTATING and must never be enabled) | ECC/NVLink honest-caps/telemetry scoping |
| N13 | OGM `ctrl0073/ctrl0073system.h` (`SYSTEM_GET_SCANLINE 0x730104`, `GET_VBLANK_COUNTER 0x730105`, `GET_VBLANK_ENABLE 0x730106`, `GET_SUPPORTED 0x730107`, `GET_CONNECT_STATE 0x730108`), `ctrl0073dfp.h` (`DFP_ASSIGN_SOR 0x731152`, ELD caps `0x731144`), `ctrl0073psr.h` (`PSR_GET_SR_PANEL_INFO 0x731602`) | MIT | RM scanline/vblank-counter readbacks; SOR assignment, ELD, PSR info | **U4** second truth source; gate-5 readback design |
| N14 | OGM `ctrl2080/ctrl2080gsp.h` command IDs: `GSP_GET_FEATURES 0x20803601`, `GET_RM_HEAP_STATS 0x20803602`, `GET_LIBOS_HEAP_STATS 0x20803604` | MIT | GSP feature/heap queries for boot-reserve sourcing | **W1** partial (no GFW/carve ranges yet) |
| N15 | Mesa `src/nouveau/nil/` (`tiling.rs` GOB types, `format.rs`, `nil_formats.csv`, `descriptor.rs`, `modifiers.rs`) — [tree](https://gitlab.freedesktop.org/mesa/mesa/-/tree/main/src/nouveau/nil) | MIT SPDX (`lib.rs`) | Image tiling/GOB/pitch formats (Fermi/Tegra 512 B, 64×8) | Scanout layout second source (P6-adjacent) |
| N16 | Mesa `src/nouveau/headers/` + `headers/nvidia/{classes,hwref,video}` + `update-from-open-gpu-doc.py` | MIT (per-file SPDX check) | Mechanically synced `open-gpu-doc` headers + hwref structs (`nv_push.h` helpers) | Provenance/sync procedure; push-stream helpers |
| N17 | Mesa `src/nouveau/mme/mme_tu104.*` + `mme_tu104_sim.c` + `src/nouveau/compiler/nak/` (Rust NIR→SASS) | MIT SPDX | TU104 macro-method simulator; shader ISA encoding | Push-stream cross-check; later UMD/compute scope |
| N18 | Linux `include/drm/display/drm_dp.h`: `DP_DPRX_FEATURE_ENUMERATION_LIST_CONT_1 0x2214` (`DP_ADAPTIVE_SYNC_SDP_SUPPORTED` bit0, `DP_AS_SDP_FIRST_HALF` bit1, `DP_AS_SDP_FAVT` bit2), `DP_DOWNSPREAD_CTRL 0x107` fixed-vtotal bit | MIT-style permission header (©2008 Keith Packard; no SPDX tag, cite register facts with attribution) | **DP Adaptive-Sync DPCD offsets** | **Row 16 DP half: resolved at offset level** |
| N19 | Linux `include/drm/display/drm_dp_helper.h`: `struct drm_dp_as_sdp` (DB0–DB8, cites DP 2.1 Tables 2-126/2-127), `drm_dp_as_sdp_supported()` | MIT-style (same, no SPDX tag) | Adaptive-Sync SDP wire layout + sink-capability predicate | Row 16 DP half: payload resolved; RM enable sequence still needs behavioral pin |
| N20 | Linux `Documentation/PCI/pcieaer-howto.rst`, `pci-error-recovery.rst` (GPL-2.0 SPDX) + `Documentation/driver-api/vfio.rst` (GPL-2.0) | GPL-2.0 | AER endpoint duties, error-recovery callback contract, VFIO mediation model | Power/AER spec + VM-confinement inputs (not ReBAR seat) |
| N21 | Linux `drivers/gpu/nova-core/gsp.rs`, `regs.rs` | GPL-2.0 SPDX (`driver.rs` head) | GSP client + register definitions in Rust (second implementation beside OGM C client) | GSP boot/RPC (W1/W2 context) |
| N22 | Linux `Documentation/gpu/nouveau.rst` kernel-doc targets: `nvkm/subdev/gsp/rm/r535/rpc.c` "GSP message queue element" + `include/nvkm/subdev/gsp.h` "GSP message handling policy" | `(GPL-2.0+ OR MIT)` | GSP message-queue wire layout anchor | GSP-RM RPC |

### SRC-1b ranked pull-ins [A]

**Ranks are SRC-1b's own `[A]`** (new items only): 1 N18+N19; 2 N1+N10;
3 N13; 4 N4; 5 N15; 6 N11; 7 N14+N21+N22; 8 N3; 9 N6; 10 N12; 11 N20;
12 N2/N5/N7/N8/N9/N16/N17 (background, pull on demand).

### SRC-1b closure/advance summary [A]

- **DP Adaptive-Sync DPCD:** **resolved at offset + SDP layout level**
  (N18/N19); GA104 sink/source enable sequence via RM
  (`DP_CTRL`/`DP_CONFIG_STREAM`) still needs a behavioral pin.
- **W3:** advances with N1+N2+N10 (two independent citable sources);
  GA104-specific vector pin still needs readback/probe.
- **U4:** advances with N13 (`SYSTEM_GET_SCANLINE 0x730104`,
  `GET_VBLANK_COUNTER 0x730105`) as a second truth source beside PDISP
  counters; choice still KMD-lead.
- **GSP boot/RPC, W1:** advances with N14 heap/feature queries + N21
  `gsp.rs` + N22 r535 queue doc; WPR/GFW/carve ranges still
  runtime-sourced.
- **Display RAMHT/ctxdma bind:** pointer-level advance via N8
  `clc46f.h` → GA100 `dev_pbdma` "User Control Registers" home; GSP-RM
  bind support still unproven.
- **Unchanged open:** P1 `PRESENT_COUNT` production (CRC-notify classes
  are different records), P2 Windows UPDATE order (N4 sharpens bit-12
  context only), P3 arm-time address (N6 CRC verifies content, not a
  latch readback), ReBAR Windows seat (N11 gives RM-reported BAR truth
  only).

### SRC-1b exclusions / negative findings [A]

**Not usable as settled evidence `[A]`:** `Documentation/gpu/nova-core.rst`
does not exist (404; do not cite); guessed VFIO/IOMMU doc paths 404
(real path N20); VFIO PCI error-recovery RFC series unmerged (proposal
context only, not settled contract); `open-gpu-doc` PDFs are
cite-and-summarize only (no embedding); `ctrl2080*` MUTATING commands
(`ECC_INJECT_ERROR`, `BUS_SET_PCIE_*`, `FIFO_DISABLE_CHANNELS`) are
citable for shape only and must never be enabled; all exclusions from
the main doc §3 still stand.

## 2. SRC-2b Microsoft open doc repositories [A]

**Rows are license-verified at the pinned commits `[A]`;** AGENTS.md
already allows public Microsoft WDK/Learn docs as contract references,
but the license is recorded here for every use. Attribution duty: cite
Microsoft + repo + page title/section.

| Source | URL / path | License | What it answers / backs |
|---|---|---|---|
| `MicrosoftDocs/windows-driver-docs-ddi` | [github.com/MicrosoftDocs/windows-driver-docs-ddi](https://github.com/MicrosoftDocs/windows-driver-docs-ddi) @ 7515063cea4c9e98db6a92986c5b4ddb0463fd16 | **CC BY 4.0** docs (`LICENSE`); **MIT** code (`LICENSE-CODE`) | `DXGK*` DDI contract pages: `DXGKCB_GETHANDLEDATA` (`STATUS_INVALID_HANDLE` on unresolved handle), `DXGKARG_ESCAPE` fields/returns, `DXGK_INTERRUPT_CRTC_VSYNC` latch semantics, `DXGKCB_NOTIFY_INTERRUPT` DIRQL + mandatory queued DPC + DMA-before-CRTC ordering, `DXGKARG_GETSCANLINE` fields, `DXGK_FLIPCAPS.FlipOnVSyncMmIo` obligations, `PresentDisplayOnly` `STATUS_PENDING`/TDR, `SetVidPnSourceVisibility` VSync rule |
| `MicrosoftDocs/windows-driver-docs` | [github.com/MicrosoftDocs/windows-driver-docs](https://github.com/MicrosoftDocs/windows-driver-docs) @ 9200c269a81be4c37b92a989e67b0dc64833b7eb | **CC BY 4.0** docs (`LICENSE`); **MIT** code (`LICENSE-CODE`) | Private-data validation mandate (`DxgkDdiEscape`/`CreateAllocation`/`QueryAdapterInfo`); pnputil return values + setupapi log guidance; INF encoding/LF rules, Version section, Manufacturer/COPYFLG; TDR lifecycle; HVCI memory-integrity checklist; SetVis/StartDevice power rules |
| `MicrosoftDocs/win32` | [github.com/MicrosoftDocs/win32](https://github.com/MicrosoftDocs/win32) `main` | **CC BY 4.0** (`LICENSE`) | SetupAPI error table: `-536870656` = `0xE0000100` = `ERROR_WRONG_INF_STYLE` |
| `microsoft/Windows-driver-samples` | [github.com/microsoft/Windows-driver-samples](https://github.com/microsoft/Windows-driver-samples) `main` | **MS-PL** — open but not MIT/CC BY; cite license name every time, reference-only | KMDOD sample pointer for display-only shape comparisons (already in main §1) |

### SRC-2b findings and closures [A]

- **`pnputil` / INF `-536870656`:** named `0xE0000100`
  `ERROR_WRONG_INF_STYLE` (win32 CC BY 4.0; note B-review line 467's
  `0xE0000240` hex is a different decimal code — decimal is
  authoritative). pnputil return-values page points to
  `setupapi.dev.log` and `LogLevel`; encoding (pure ASCII) and LF line
  endings are excluded causes per Microsoft docs. Remaining suspects:
  decorated Manufacturer line and catalog/INF pairing; close path is an
  offline `infverif` run on the exact packaged INF+CAT pair or a guest
  log capture (still open until then).
- **DXGK handle validation / escape:** validate-all-private-data
  mandate + `STATUS_INVALID_HANDLE` on unresolved handle + documented
  escape return codes (contract mostly closed; implementation pins
  remain ours).
- **Flip/vblank contracts:** CRTC_VSYNC contract clause, mandatory
  `DxgkCbQueueDpc` pairing, DMA-before-CRTC ordering, `GetScanLine`
  field contract, `FlipOnVSyncMmIo` obligations, `PresentDisplayOnly`
  async `STATUS_PENDING`/TDR, `Visible=FALSE` still generates VSync —
  contract half citable; GA104 hardware truth still needs probe pack.
- **HVCI/PE rules:** memory-integrity checklist (NX opt-in, NX pool, no
  RWX, no dynamic kernel code, 0x1000 section alignment, affected DDI
  list, Driver Verifier code-integrity flag) citable section-by-section;
  pass/fail for our `.sys` still needs its own gate/VM run.
- **Unchanged open:** `PRESENT_COUNT` production, Windows UPDATE order,
  arm-time address, ReBAR Windows resize seat, and every packaging OPEN
  (pnputil cause gains only a named discriminator and close path). No
  new hardware or `[VM]`/`[H]` claim.

### SRC-2b exclusions (not open — do not use as sources) [A]

**Excluded after license check `[A]`:**

| Excluded | Reason |
|---|---|
| Microsoft PE/COFF specification (`pecoff_v93` etc.) | "© 2016 Microsoft Corporation. All rights reserved"; only a limited patent covenant for compiler/linker/assembler tools — PE-format facts must come from repo PE measurements + open `llvm-objdump` behavior |
| VESA DisplayPort standards | Member-only download; leaked copies carry "DISTRIBUTION TO NON-MEMBERS IS PROHIBITED" |
| CTA-861 / HDMI specs | CTA DMCA position: standards "are not licensed under an open source license"; lawful route remains Linux `drm_edid.c` parse |
| PCI-SIG ECNs / Base Spec | Sole property of PCI-SIG click-through licence, "No license … is granted herein"; lawful route remains Linux `pci_regs.h` / `nvpcie.h` |
