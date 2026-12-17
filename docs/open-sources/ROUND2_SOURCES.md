# Round-2 open sources (SRC-1b and SRC-2b) [A]

Companion to [../OPEN_SOURCE_REFERENCES.md](../OPEN_SOURCE_REFERENCES.md),
synthesising SRC-1b and SRC-2b (`[A]`, 2026-12-17). **Class key:** rows
below are **Class O** where a pinned repo license is recorded (MIT,
GPL-2.0, MIT-style, CC BY 4.0 / CC BY-SA, CC BY 2.0 BE, or pinned
MicrosoftDocs repo CC BY 4.0 docs / MIT code); **Class C** is the
AGENTS.md public-Microsoft-doc / public-industry-spec citation
exception (not open source, short contract facts only, no copied
prose/tables) — see the main doc. Only clearly open-licensed items are
pulled in, each with path/URL and license. **No item here closes P1
`PRESENT_COUNT` production, P2 Windows UPDATE ordering, P3 arm-time
address, or the ReBAR Windows resize seat.** Probe-required six and
packaging OPENs stay open except where a named discriminator is
recorded below.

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

**Rows are license-verified at the pinned commits `[A]` (Class O —
open-licensed docs/code; the online Learn site without a stated repo
license is Class C citation-only per the main doc);** AGENTS.md already
allows public Microsoft WDK/Learn docs as contract references, but the
license is recorded here for every use. Attribution duty: cite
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

## 3. SRC-2b deep-round addendum [A]

**Deep-round findings are from the same pinned MicrosoftDocs repos
(CC BY 4.0 docs / MIT code) unless marked otherwise `[A]`;** the
engagement performed **403 discrete web searches total** (corrected
count; earlier per-batch counts are superseded). No flip/PKG OPEN is
closed and no hardware/VM claim is added.

### pnputil / INF — new discriminators and rules [A]

**All rows are CC BY 4.0 Microsoft doc facts `[A]`; PKG-1 remains open
until a setupapi log or offline `infverif` run.**

| Finding | What it settles / changes |
|---|---|
| `SetupOpenAppendInfFileW` | Older-format INF can also yield `WRONG_INF_STYLE`; still need the setupapi log to pin the element |
| Code 1199 / `TargetOSVersion` decoration | `NTarch.major.minor.producttype.suitemask.build` required from Win10 1607+; our `NTamd64.10.0...17763` matches format — missing build number is **not** our suspect |
| `Rank` / `SignerScore` in setupapi log | Log carries rank/signer score per signature type (`0xSSGGTHHH`); capture both on the next guest attempt to see whether test-signed cat is scored |
| Staging ≠ installation | Driver store staging precedes device installation (`SetupCopyOEMInf` path that `pnputil /add-driver` exercises) |
| Run-from-store subdir rule (dirid 13) | `SourceDisksFiles` subdir must match `DestinationDirs` subdir; no renaming a dirid-13 file; no `DelFiles` on dirid-13 files — verify generated include has no subdir mismatch/rename (ours is flat `DefaultDestDir=13`) |
| Driver-type taxonomy | Desktop legacy vs Universal (`infverif /u`) vs Windows (`infverif /w`); we target desktop legacy — do not chase DCH for this style error |
| Primitive drivers / DefaultInstall | `DefaultInstall` is for non-device services only; our device INF has none (verified by grep); do not add one |
| INX/Stampinf | We ship no KMDF and no INX; do not "fix" the INF with stampinf tokens (`infverif /stampinf` exists if ever pre-stamped) |

### Flip / vblank / interrupt — contracts sharpened [A]

**All rows are Microsoft contract facts (windows-driver-docs-ddi
CC BY 4.0) `[A]`; hardware truth still needs probe/VM.**

- **ISR call whitelist is exactly two:** at ISR the KMD may call only
  `DxgkCbQueueDpc` and `DxgkCbNotifyInterrupt`; any other OS call in a
  future ISR violates the stated contract.
- **DPC singularity:** `DXGKDDI_DPC_ROUTINE` runs at DISPATCH_LEVEL;
  only one DPC can be scheduled per adapter at a time (queue
  collapses, does not stack) — pins `note_dpc_drained` cadence model.
- **Missed-fence recovery (S5-relevant):** `DXGKDDI_QUERYCURRENTFENCE`
  may be called when the last fence was missed; an unreported fence
  must be reported via `NotifyInterrupt` before returning.
- **ControlInterrupt lineage:** v1 (only CRTC_VSYNC), v2/v3 with
  `DXGK_INTERRUPT_STATE` whose enum is inverted (`ENABLE=0`,
  `DISABLE=1`) vs v1 BOOLEAN. `DXGK_DRIVERCAPS.IndependentVidPnVSync`
  must be 0 unless ControlInterrupt3 is supported (else OS fails
  adapter init).
- **VSync control pairing:** supporting "Saving Energy with VSync
  Control" requires **both** ControlInterrupt and GetScanLine
  pointers; half-implemented pair is non-conformant.
- **Hardware Flip Queue (WDDM 3.0):** OS calls `DxgkDdiCancelFlips`
  with a PresentId range; `DXGKARG_CANCELFLIPS.PresentIdCancelled`
  reports synchronously cancelled flips; async cancels surface via
  VSync interrupt. `DxgkDdiUpdateFlipQueueLog` is called **at DIRQL**
  in the interrupt sync context. `DxgkDdiUpdateNativeFenceLogs`:
  KMD must insert a memory barrier into each HWQueue so log-entry
  writes are committed (a third Microsoft-stated barrier obligation,
  distinct from the PUT doorbell fence).
- **Submit/fence plumbing:** `DXGKARG_SUBMITCOMMAND` carries the same
  `SubmissionFenceId` in Patch and SubmitCommand; ISR reads the
  completed fence id from GPU then calls NotifyInterrupt.
  `NullRendering` simulates insertion + fence interrupt without DMA
  (test-relevant).
- **Periodic frame notification:** `DXGKDDI_CREATEPERIODICFRAMENOTIFICATION`
  (`VidPnTargetId`, `Time`, `NotificationID`) plus HLK VSync-interval
  precision tests are OS-level consumers of a real scanline clock
  (requirements text, no offsets).

### Handles / submission — validation surface completed [A]

**All rows are Microsoft contract facts (CC BY 4.0) `[A]`.**

- `GetHandleData`, `GetHandleParent`, `EnumHandleChildren` share the
  failure rule: NULL ⇒ fail current DDI with `STATUS_INVALID_HANDLE`.
  `AcquireHandleData`/`ReleaseHandleData` are the refcount pair the KMD
  brackets reads with.
- `DXGKARG_VALIDATESUBMITCOMMAND` buffer may be only partially
  validated; tail is uninitialized, size fields are the trust boundary
  (never read past `CommandBufferSize`) — submit-seat validator pin.
- Threading and Synchronization Level Two: some Level-2 calls from UMD
  require `DXGKARG_ESCAPE.Flags.HardwareAccess`; an escape without it
  at the wrong level is a contract breach, not just policy.

### Segments / aperture / IoMmu — rows 4/5 sharpened [A]

**All rows are Microsoft contract facts (CC BY 4.0) `[A]`.**

- `AccessedPhysically` forces contiguous segment placement or
  aperture mapping.
- IOMMU DMA Remapping: without `AccessedPhysically`, an aperture
  allocation is silently upgraded to the implicit system-memory
  segment and receives no `MAP_APERTURE` calls — planner must model
  this explicitly.
- Device Paging Queues + Tile Resources: `DXGK_OPERATION_COPY_PAGE_TABLE_ENTRIES`
  (14, WDDM 2.0); `D3DKMTUpdateGpuVirtualAddress` updates execute only
  after the context signals the given monitored fence (fence-gated
  page-table update).
- IOMMU-based GPU Isolation: non-VidMm reserved ranges queried via
  `DXGK_QUERYADAPTERINFOTYPE` after physical caps, incl.
  `DXGKQAITYPE_FRAMEBUFFERSAVESIZE` (power-transition save area) —
  power-model caps candidate.

### Child/monitor and DPCD route [A]

**Microsoft contract pages are CC BY 4.0 `[A]`; DPCD *offsets* remain
closed by VESA licence, while SRC-1b N18/N19 record the Linux header
offsets for DP Adaptive-Sync.**

- `DXGKDDI_DPAUXIOTRANSMISSION` (Win10 2004+) reads/writes DPCD of
  directly attached devices; `DXGKDDI_DPSBMTRANSMISSION` for branch
  devices. HLK "Verify DisplayPort" requires `DXGK_DP_INTERFACE`
  support from WDDM 2.7. Confirms Windows DPCD transport shape;
  VESA spec offsets remain excluded (SRC-1b `drm_dp.h` `0x2214` +
  `drm_dp_as_sdp` are the open offset/packet source).
- `DXGK_CHILD_CAPABILITIES`: `AcpiUid`, `IntegratedDisplayChild`,
  `ChildUid` stability; container ID via
  `DxgkDdiQueryChildStatus.ChildContainerID.Status` set once, never
  changes — child-model pin citations.

### TDR — two new obligations [A]

**Microsoft contract facts (CC BY 4.0) `[A]`.**

- *TDR in Windows 8 and Later*: per-engine reset via
  `ResetEngine(Ordinal)`; paging packets are resubmitted with
  **original fence IDs in original order** after reset — any future
  ResetEngine seat must preserve that order.
- *TDR Debuggability Improvements* (WDDM 3.2): VSYNC-timeout payload
  carries driver time-of-VSYNC-interrupt + expected next VSYNC;
  `DxgkDdiCollectDbgInfo` payload = latest `DxgkDdiResetEngine` params
  (klog fields; not a licence to synthesize interrupts).

### HVCI / PE — enforcement discriminator found [A]

**Microsoft contract/tooling facts (CC BY 4.0 docs) `[A]`; `.sys`
pass/fail still needs its own gate/VM run.**

- Code Analysis for Drivers warning **C30029**: `MmMapIoSpace()` is a
  banned API (use `MmMapIoSpaceEx`); C30030–C30035 are the
  executable-allocation family. Audit KMD MMIO mapping calls by name.
- Code Integrity Operational log:
  `Applications and Services Logs\Microsoft\Windows\CodeIntegrity\Operational`,
  compatibility events generally **Event ID 3087** — HVCI
  discriminator for any future VM run (analogous to setupapi.dev.log).
- Memory integrity / KMCI, Microsoft recommended driver block rules,
  and Kernel DMA Protection (drivers without DMA-remapping support
  blocked while locked) complete spec citations; none certifies our
  binary.
- HLK HVCI three-step protocol order: Driver Verifier flag → memory
  integrity enabled system → HLK readiness test.

### HLK test names worth tracking (requirements, not results) [A]

**These are HLK requirement names only, not run results `[A]`:**
`Verify DisplayPort` (DP interface ≥ WDDM 2.7) ·
`WDDM Pass Through - QueryResidency` · `WDDM2 - LockConfirm Test -
Confirm Contents through BAR1` (BAR1 CPU-write persistence across
paging; scanout-backing assumption) · `VM WDDM2 - Page Fault Test -
Induce Fault 9/11` (invalid GPUVA recovery) · periodic-frame-
notification VSync precision tests · `Driver Compatibility with HVCI`
three-step protocol.

### Updated bottom line after deep round [A]

**Status remains static `[A]`; no probe/VM evidence is claimed.**

| OPEN item | After deep round |
|---|---|
| pnputil cause | +Rank/SignerScore log fields, +code 1199 decoration rule (ours clean), +staging≠install separation, +dirid-13 subdir/rename rules. Still open until setupapi.dev.log or offline `infverif` on packaged INF+CAT |
| Handles/escape | +Acquire/Release refcount pair, +EnumHandleChildren failure rule, +partial-validate tail rule, +HardwareAccess level gate (contract closed; implementation pins remain) |
| Flip/vblank | +ISR two-call whitelist, +single-DPC rule, +QueryCurrentFence recovery, +CancelFlips range semantics, +DIRQL flip-log flush, +NativeFence barrier obligation, +ControlInterrupt3/IndependentVidPnVSync caps rule; hardware truth still probe |
| Segments/IoMmu/TDR | +AccessedPhysically/IOMMU implicit-upgrade trap, +fence-gated page-table updates, +framebuffer save-area caps query, +ResetEngine paging resubmit original fence order; no OPEN closure |
| HVCI/PE | +C30029 banned API table, +CodeIntegrity Event 3087 discriminator, +three-step protocol order; pass/fail still needs its own gate/VM run |
| DPCD (OQ-NEW-5 DP) | Windows DPCD transport DDIs + HLK requirement confirmed; VESA spec remains excluded; open offsets live in SRC-1b `drm_dp.h`/`drm_dp_as_sdp` (row 16) |
| ReBAR Windows seat | OS renegotiation described, no miniport resize opt-in found — seat still open, observe-only stands |

### Count correction and final hardware-flip-queue batch [A]

**Count correction: 403 discrete web searches total `[A]`** (387 stood
before the final 16-search batch; all earlier per-batch counts are
superseded). Final-batch findings are Microsoft contract facts
(CC BY 4.0 docs, pinned repos) unless marked otherwise; **no other OPEN
changes state**.

| Finding | What it settles / pins |
|---|---|
| `DXGKDDI_SETINTERRUPTTARGETPRESENTID` | OS specifies the target `PresentId` that must raise the VSync interrupt when its flip completes; called at DIRQL in sync with SetVidPnSourceAddress/VSync handling — the missing link between queued flips and exactly-one VSync notify; OS, not the KMD counter, picks the interrupt target |
| Queued-flip VSync reporting is a **range** | `CrtcVSyncWithMultiPlaneOverlay3.pMultiPlaneOverlayVSyncInfo` points to the range of previously unreported PresentIds from the flip queue log (v2 reported only the single last-completed PresentId per plane); cancel example: request cancel from N+2, KMD sets `PresentIdCancelled` to N+3 and completes N+2 as usual; synchronous range must be continuous |
| Flip log lifecycle | `DxgkDdiSetFlipQueueLogBuffer` runs at IRQL PASSIVE; OS guarantees log pointer before first SetVidPnSourceAddress for that plane/source; driver writes one `DXGK_FLIPQUEUE_LOG_ENTRY` per completed or cancelled flip per plane per active source; returns next free index via `FirstFreeFlipQueueLogEntryIndex` |
| Immediate-flip promotion | `MaxImmediateFlipLine` (PLANE3): -1 disables promotion; if current line < MaxImmediateFlipLine, a VSYNC flip converts to immediate and `FlipConvertedToImmediate` must be set |
| Support-check lineage | `CheckMultiPlaneOverlaySupport3` (WDDM 2.1+) replaces v1/v2; WDDM 2.3 drivers must check `SDRWhiteLevel` and return unsupported if SDR brightness cannot be adjusted; `DxgkCbMultiPlaneOverlayDisabled` is the fallback signal |
| Caps / VSYNC keep-phase | `D3DKMT_WDDM_3_0_CAPS.HwFlipQueueSupportState` (DXGK_FEATURE_SUPPORT_*) is user-mode-visible flip-queue state; `DXGK_VIDSCHCAPS.HwQueuePacketCap`; `DXGK_CRTC_VSYNC_STATE.DXGK_VSYNC_DISABLE_KEEP_PHASE` (=1) means interrupts off but driver must guarantee re-entry lands on a valid VBLANK boundary (ControlInterrupt2 arg) |
