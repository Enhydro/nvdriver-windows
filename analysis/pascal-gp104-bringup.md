# GTX 1070 (GP104, Pascal, pre-GSP): bring-up gap analysis

Status: **planning note, nothing run on hardware.** Evidence tag `[A]` (static reading of this repo and of nouveau / open-gpu-kernel-modules).
Produced from a read-only subagent report on 2026-12-09; items marked **(verified)** I re-checked in the repo myself, the rest are the
agent's claims with file:line cited as given and NOT independently re-read.

## Where the repo stands
- **(verified)** `boot_pre_gsp_gpu` exists in `src/nvidia/src/gpu/pre_gsp/` but nothing in `kernel-wddm` calls it; the only live gate is
  `live_gsp_boot_supported()` (Blackwell 2 only). Pascal 0x1B81 is admitted in `hardware.rs` but the **INF has no `DEV_1B81` line**
  (only 1B06, GTX 1080 Ti) **(verified)**.
- Every `pre_gsp` module is checked only against `FakePreGspMmio`; no firmware is loaded anywhere (ACR, PMU, GR start falcons with no image).
- Display is a software model (`gpu/display/`): `commit_mode` sets flags and never touches MMIO; DCB parser exists but is not called by the driver.

## Defects to fix before any hardware test
1. `vbios_devinit.rs::ensure_devinit_posted` sets the POST-complete bit instead of running devinit **(verified)**: on an un-POSTed GPU the
   pipeline would continue with uninitialised clocks/memory. Must become real devinit or a hard refusal.
2. `acr.rs` uses WPR1 registers `0x1fa820/0x1fa824` **(code verified)**; the agent reports nouveau's gm200/gp102 ACR uses `0x100cd4`
   (`subdev/acr/gm200.c:53-61`) and only ga100 uses `0x1fa820` - **unconfirmed, re-read nouveau before changing**.
3. `mc.rs` toggles PDISP (bit 30) in its reset mask - unsafe on a GPU that is scanning out (agent claim).

## Nouveau reference for display-only (agent report, unverified line numbers)
- Chip wiring `engine/device/base.c` `nv134_chipset` (GP104). Devinit: POST flag `0x2240c` bit 1 (`devinit/gf100.c:102`); if not POSTed, `gm200_devinit_post`
  (`devinit/gm200.c:124-176`) runs a PMU DEVINIT image taken from the card's VBIOS (no linux-firmware blob). FB size from `0x100ce0` (`fb/gp102.c:44-55`).
  Display core/SOR/DP: `engine/disp/gp102.c` (no MODULE_FIREWARE). Signed firmware is needed only for compute (SEC2/ACR, FECS/GPCCS) and a conditional VPR scrubber.
- Top risks: card already POSTed after a VFIO function reset? real GP104 display register map absent from the repo; VRAM-size read reported as 0 on a P104 in
  `~/nvdriver-ref/nvdriver/docs/pascal-validation-2026-12-03/` (unreproduced); compute GR idle timeouts reported there too.

## Suggested order (agent's, not yet adopted)
Display-only: M0 read-only identity on silicon (BOOT0/42, `0x2240c`, `0x100ce0`, no writes) -> M1 real VBIOS read + DCB wiring -> M2 devinit decision -> M3 display core/SOR/DP -> M4 scanout.
Compute: MMU v2/BAR2 -> MC reset that spares display -> SEC2+ACR with gp104 blobs -> FECS/GPCCS + CE.
Note: the user's 1070 currently drives the host desktop (nvidia-580xx), so any silicon test of it needs a VM with it passed through (IOMMU group 15 is not cleanly passable) or a user decision on bare metal - a stop condition for the autonomous loop.
