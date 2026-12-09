# Ampere (GA10x) GSP-RM boot: notes from public NVIDIA open-gpu-kernel-modules

Status: **partial, in progress** (part 1: orchestration, WPR layout, Booter contract).

## Evidence and provenance

- **Evidence tag: `[A]` public-source static reading.** This is NOT observed stock Windows driver behavior (`[T]`/`[O]`)
  and NOT silicon-verified. Nothing here has run on a GA104 yet beyond the identity probe recorded in `HANDOFF.md`.
- Source: NVIDIA `open-gpu-kernel-modules` **620.85.02** (commit `f691356`, 2026-12-01), MIT-licensed, cloned outside this
  repo to `~/nvdriver-ref/open-gpu-kernel-modules`. Paths below are relative to `src/nvidia/src/kernel/gpu/gsp/arch/`.
- Clean-room rule: this file is a written description. No source text, headers or firmware are copied into the repo.
  Implementations must be written from this description and cross-checked against the cited lines.
- Ampere is **not** a separate boot flow: GA102 reuses the Turing (`_TU102`) sequence and overrides only a few hooks.
  GA100 has its own small file (`ampere/kernel_gsp_ga100.c`, not yet read).
- Windows-specific behavior (R620 Windows `nvlddmkm.sys`) is not covered by these sources; parity with it remains open.

## 1. What GA102 overrides (`ampere/kernel_gsp_ga102.c`)

- `kgspConfigureFalcon_GA102` (`:66-98`): GSP falcon is configured with register base = `NV_PGSP`, RISC-V register base =
  `NV_FALCON2_GSP_BASE`, FBIF base = `NV_PGSP_FBIF_BASE`, **boots from HS (`bBootFromHs = true`)**, no PMC enable mask, not
  a PMC device engine. CrashCat monitoring enabled unless confidential compute/secure-AI is on.
- `kgspGetGspRmBootUcodeStorage_GA102` (`:101-127`): selects the PROD or DBG boot-ucode image/descriptor pair depending on
  whether the GPU is in debug mode (`kgspIsDebugModeEnabled`, `tu102.c:103`), except on platforms that use a common
  image (GH100, GB20X, some GB10X, GR10X - none of them Ampere). For GA104 retail: **PROD pair**.
- Everything else for GA10x comes from the Turing implementation below.

## 2. Boot orchestration (`turing/kernel_gsp_tu102.c`)

`kgspPrepareForBootstrap_TU102` (`:272-295`): only checks that this is a GSP-client build and that the GSP RISC-V core is
enabled; fails `NOT_SUPPORTED` otherwise. No hardware writes.

`kgspBootstrap_TU102` (`:349-434`), normal boot, in order:
1. If a scrubber ucode exists, run it first (`kgspExecuteScrubberIfNeeded`, `:361-364`).
2. Normal-boot-only setup (`:370-384`):
   a. If the FRTS size is > 0 (`kgspGetFrtsSize`, `:1443`): reset the GSP falcon (`kflcnReset`), then run **FWSEC with the
      FRTS command**, passing `frtsOffset` from the WPR meta (`kvbiosExecuteFwsecFrtsCmd`, `:377`). On GA100 FRTS size is 0.
   b. Reset the GSP falcon **into RISC-V** mode (`kflcnResetIntoRiscv`, `:380`).
   c. Write the LibOS init-arguments physical address into GSP mailboxes: low 32 bits to `NV_PGSP_FALCON_MAILBOX0`, high
      32 bits to `..._MAILBOX1` (`kgspProgramLibosBootArgsAddr_TU102`, `:239-250`).
3. Run **Booter Load** on SEC2 with the sysmem physical address of the WPR metadata (`:387-393`, args from
   `_kgspGetBooterLoadArgs`, `:303-324`: normal = WPR-meta address; SR resume = SR-meta address; GC6 exit / SR with WPR in
   sysmem = 0).
4. Write the boot ucode's `appVersion` (from the RISC-V ucode descriptor) to `NV_PFALCON_FALCON_OS` (`:395-397`).
5. Verify the RISC-V CPU started, or that the processor is suspended waiting for kernel RM (`:399-410`); otherwise
   `NV_ERR_NOT_READY`.
6. Normal boot: initialize the GSP status queue, then send the init RPCs (system info in, static info out)
   (`GspStatusQueueInit`, `kgspSendInitRpcs`, `:414-425`). Resume/GC6 instead wait for "RM resume done".

Teardown `kgspTeardown_TU102` (`:474-508`): pre-Hopper = run FWSEC-SB to restore pre-OS apps, then **Booter Unload** to tear
down WPR2 (details in section 4).

## 3. WPR metadata layout (`kgspPopulateWprMeta_TU102`, `tu102.c:558-755`)

Output structure `GspFwWprMetaV1`, asserted to be **exactly 256 bytes** (`:575`). Layout is computed **top-down from the end
of framebuffer**; this diagram is from the source comment (`:531-548`), top to bottom:

```
fbSize (end of FB, 1 MiB aligned)
  VGA workspace
vbiosReservedOffset (64K?-aligned)
  (alignment gap)
gspFwWprEnd (128 KiB aligned)
  FRTS data           (frtsOffset; frtsSize == 0 on GA100)
  boot binary         (bootBinOffset, 4 KiB aligned)
  GSP firmware ELF    (gspFwOffset, 64 KiB aligned)
  GSP-RM WPR heap     (gspFwHeapOffset, 1 MiB aligned)
  WPR metadata        (gspFwWprStart, 128 KiB aligned, 1 MiB reserved)
  non-WPR heap        (nonWprHeapOffset == gspFwRsvdStart)
```

Algorithm (all `tu102.c` lines):
1. `fbSize` = usable FB size (`:583`).
2. VGA workspace (`:590-605`): if the fuses allow display and a VGA workspace base exists and lies below
   `fbSize - PRAMIN size`, move it to `fbSize - 0x20000`; if there is no display/VGA base, use `fbSize - PRAMIN size`.
   `vgaWorkspaceSize = fbSize - vgaWorkspaceOffset`.
3. MMU lock (`:607-614`): read the VBIOS-set MMU lock range; if valid, `vbiosReservedOffset = min(mmuLockLo, vgaWorkspaceOffset)`,
   else `= vgaWorkspaceOffset`.
4. `sizeOfRadix3Elf` = GSP firmware image size (`:617`).
5. `gspFwWprEnd` = `align_down(vbiosReservedOffset - wprEndMargin, 128 KiB)` (`:620`); `wprEndMargin` from
   `kgspGetWprEndMargin` (`:1359`, **not yet read**).
6. `frtsSize` from `kgspGetFrtsSize`; `frtsOffset = gspFwWprEnd - frtsSize` (`:622-623`).
7. `bootBinOffset = align_down(frtsOffset - sizeOfBootloader, 0x1000)` (`:626-627`).
8. `gspFwOffset = align_down(bootBinOffset - sizeOfRadix3Elf, 0x10000)` (`:633`).
9. Heap sizing (`:639-648`): `nonWprHeapSize` = 1 MiB-aligned `kgspGetNonWprHeapSize`; `wprMetaSize` = 1 MiB-aligned 256 B;
   pre-heap = meta + non-WPR heap; post-heap = 1 MiB-aligned `(fbSize - gspFwOffset)`; WPR heap size =
   `kgspGetFwHeapSize(pre, post)` (**not yet read**). `gspFwHeapOffset = align_down(gspFwOffset - wprHeapSize, 1 MiB)`;
   `gspFwHeapSize = align_down(gspFwOffset - gspFwHeapOffset, 1 MiB)`.
10. vGPU heap partition count (`:651-662`): non-zero only with vGPU GSP offload; **0 for a normal GA104**.
11. `gspFwWprStart = gspFwHeapOffset - wprMetaSize` (`:669`); `nonWprHeapOffset = gspFwWprStart - nonWprHeapSize`;
    `gspFwRsvdStart = nonWprHeapOffset` (`:672-675`).
12. Sysmem addresses (`:678-683`): `sysmemAddrOfRadix3Elf` = physical address of the radix-3 firmware descriptor;
    `sysmemAddrOfBootloader` = physical address of the boot-ucode memory descriptor.
13. Bootloader offsets from the RISC-V ucode descriptor (`:686-688`): `bootloaderCodeOffset = monitorCodeOffset`,
    `bootloaderDataOffset = monitorDataOffset`, `bootloaderManifestOffset = manifestOffset`.
14. Signature (`:690-694`): if a signature buffer exists, record its sysmem address and size.
15. CrashCat queue (`:696-704`): if allocated in sysmem, record address and size.
16. Header fields (`:718-727`): `bootCount = 0`, `verified = 0`, `revision = GSP_FW_WPR_META_REVISION`,
    `magic = GSP_FW_WPR_META_MAGIC`, `pagingConfig`, and the clock-boost flag unless disabled by registry or a specific
    board (PCI `10de:20bb`/`10de:14a1`, an A100-class board - irrelevant to the 3070).

**Open (must read before implementing):** constants `WPR_ALIGNMENT`, `GSP_FW_WPR_META_MAGIC/REVISION`, the exact
`GspFwWprMetaV1` field order/offsets (header in `inc/`/`published/`), `kgspGetWprEndMargin`, `kgspGetNonWprHeapSize`,
`kgspGetFwHeapSize`, `kgspGetFrtsSize`. Existing repo code `init_wpr_meta_gh100` (`src/nvidia/src/gpu/gsp_boot.rs:263`) is
the Hopper/Blackwell variant and must not be reused blindly: the repo's own comment says TU102-AD10x uses a different
initializer.

## 4. Booter contract (`turing/kernel_gsp_booter_tu102.c`)

Booter is a signed ucode that runs on **SEC2** (not on GSP) and sets up WPR2 and loads/verifies GSP-RM.
- `s_executeBooterUcode_TU102` (`:33-79`): reads SEC2 mailboxes 0/1 (for logging), sets mailbox0/1 to the arguments, runs
  the ucode through the generic HS-falcon executor (`kgspExecuteHsFalcon`, **not yet read**), then requires the returned
  mailbox0 to be **0**; any non-zero value is a Booter error (`NV_ERR_GENERIC`).
- `kgspExecuteBooterLoad_TU102` (`:81-122`): mailbox0 = low 32 bits, mailbox1 = high 32 bits of the WPR-meta (or SR-meta)
  **system-memory physical address**, both 0 when the address is 0. Always **resets the SEC2 falcon first** (`:109`).
- `kgspExecuteBooterUnloadIfNeeded_TU102` (`:124-192`): mailbox0/1 default `0xFF`; skipped entirely if WPR2 is not up
  (`kgspIsWpr2Up`, `:1048`); resets SEC2; for suspend-resume passes the SR-meta address in the mailboxes; after the run it
  requires WPR2 **down** (non-GC6) or **still up** (GC6 enter).

## 5. Implications for this repo (not yet acted on)

- `boot_gb202_fsp_and_gsp_rm` (`src/nvidia/src/gpu/gsp_transport.rs:375`) is FSP/CoT-based and Blackwell-gated. Ampere needs a
  different orchestrator: scrubber (if present) -> FWSEC-FRTS (GSP falcon) -> reset into RISC-V -> LibOS args in GSP
  mailboxes -> Booter Load on SEC2 -> FALCON_OS -> RISC-V active check -> status queue + init RPCs.
- The existing `ga10x_gsp.rs` has only an ELF/bootloader locator; there is no SEC2 HS-falcon executor for Ampere (the only
  SEC2 code is pre-GSP, `pre_gsp/falcon.rs`).
- Firmware inputs for GA104: GSP-RM image, **booter_load**, **booter_unload**, bootloader/RISC-V ucode descriptor, and the
  FWSEC image (source to be confirmed, see below). Linux's `linux-firmware` already carries `nvidia/ga104/gsp/{booter_load,booter_unload,
  bootloader,gsp}-570.144.bin.zst` (seen on this host); the Windows R620 driver's packaging of these is **unverified**.
  FWSEC source: see section 5g (VBIOS ROM).

## 5b. GA102 HS-falcon executor (`ampere/kernel_gsp_falcon_ga102.c`) - `[A]`

Used to run Booter Load/Unload on SEC2 (`kgspExecuteHsFalcon_GA102`, `:184-299`). Requires a "boot from HS" ucode in
**system memory** (`:203-211`); callers must reset the falcon first (`:173`). Sequence:
1. Disable context requests (`kflcnDisableCtxReq`, `:213`).
2. FBIF `TRANSCFG(0)` read-modify-write: target = coherent sysmem, mem type = physical (`:216-219`).
3. DMA command template: read (not write), size 256 B, ctxdma 0 (`:222-225`).
4. **IMEM DMA** (`:228-243`): IMEM flag set, SEC=1; source = ucode phys + `codeOffset - imemVa`; dest = `imemPa`; fb offset = `imemVa`;
   length `imemSize`.
5. **DMEM DMA** (`:246-272`): IMEM flag clear, SEC=0; if `dmemVa` valid also set DMTAG; source = ucode phys + `dataOffset` (minus `dmemVa`
   when valid, with fb offset = `dmemVa`); dest = `dmemPa`; length `dmemSize`.
6. **BROM/PKC setup** (`_kgspSetupPkcParams`, `:154-165`) through the falcon's second-register block (RISC-V base):
   `BROM_PARAADDR(0)` = `hsSigDmemAddr`; `BROM_ENGIDMASK` = engine-id mask; `BROM_CURR_UCODE_ID.VAL` = ucode id;
   `MOD_SEL.ALGO` = RSA3K.
7. `BOOTVEC` = `imemVa`; write MAILBOX0/1 if requested (`:278-284`); start CPU; wait for halt (default timeout); read MAILBOX0/1 back
   (`:287-296`).
DMA helper `s_dmaTransfer_GA102` (`:104-151`): wait until request queue not full; write `DMATRFBASE = (src >> 8) low32`, `DMATRFBASE1 =
(src >> 8) high32 & 0x1FF`; then per 256-byte block (`FLCN_BLK_ALIGNMENT`): wait not-full, write `DMATRFMOFFS` (dest), `DMATRFFBOFFS`
(fb offset), `DMATRFCMD`; finally wait for **engine idle** (GA10x has no TCM tagging). Poll bits are `DMATRFCMD.FULL` and `.IDLE`.

Also present: `kgspLoadAndExecuteHsBinary_GA102` (`:311-402`), a variant GSP uses to ask the host to run an HS binary (LOCAL_FB target,
then core resume). Not needed for first boot.

**Open:** numeric register offsets and bit positions (`NV_PFALCON_FALCON_DMATRF*`, `FBIF_TRANSCFG`, `BROM_*`, `MOD_SEL`) live in the
generated `published/ampere/ga102/dev_falcon_v4.h`, `dev_falcon_second_pri.h`, `dev_fbif_v4.h`; they must be read from there (or from
`~/nvdriver-ref` headers) before coding. Ucode descriptor fields (`imemPa/imemVa/imemSize/codeOffset/dmemPa/dmemVa/dmemSize/dataOffset/
hsSigDmemAddr/engineIdMask/ucodeId`) come from the Booter firmware's header; layout not yet read.

## 5c. Stock Windows driver packages (static file facts) - `[A]`

Downloaded from NVIDIA's public servers into `~/nvdriver-ref/stock-windows/<ver>/` (outside the repo; nothing copied in).
Installer SHA-256: 621.47 `8b85d8d1...cd7cd5`, 582.78 `b1e687cc...e8dae`. `bsdtar` opens the installers directly.
`Display.Driver/nvlddmkm.sys` SHA-256: 621.47 `65d6a3f5...03774` (102 285 544 B), 582.78 `ae938460...ca78a3` (110 691 560 B).

| file | 621.47 (R620) | 582.78 (R580) |
|---|---|---|
| `gsp_ga10x.bin` | 18 294 936 B | 75 024 368 B |
| `gsp_tu10x.bin` | 16 708 496 B | 30 479 448 B |
| `ucodes_ga10x.bin` | 56 128 512 B | absent |
| `ucodes_tu10x.bin` | 12 532 480 B | absent |

- R620 `gsp_ga10x.bin` is an ELF with a `.fwimage` section and per-arch `.fwsignature_*` sections including
  **`.fwsignature_ga10x`** (so the earlier suspicion that R620 lacks it is wrong). Its embedded symbol names show it is the GA10x
  LibOS RISC-V firmware image built from `r620`.
- R620 splits the boot ucodes out into `ucodes_{ga10x,tu10x}.bin`; their container format (where Booter Load/Unload and the
  bootloader live) is **not yet parsed**. Next REA target, together with how `nvlddmkm.sys` locates and loads them.
- Not examined yet: any stock-driver runtime behavior (`[T]/[O]` needs real runs).
- **Real-file parse (static, `[A]`):** the repo's `GspElfImage::parse(.., ArchFamily::Ampere, false)` parses the real R620 `gsp_ga10x.bin`:
  version `620.85.01`, `.fwsignature_ga10x` = `0x1000` bytes, `.fwimage` = `0x1166000` bytes (~18.3 MB). Pinned by a host-gated test in
  `gpu/gsp_image.rs` (skipped when the file is absent).

## 5d. Falcon reset / RISC-V control (GA10x) - `[A]`, implemented in `gpu/ga10x_falcon_ctl.rs`

Dispatch facts (from a read-only subagent report; register values re-checked by me against `published/ampere/ga102/*.h`): there is
no GA102-specific `kflcnReset`; `kflcnReset_TU102` (`kernel_falcon_tu102.c:177-194`) serves GA10x, with per-engine hardware reset
(`kgspResetHw_TU102` `kernel_gsp_tu102.c:763`, `ksec2ResetHw_TU102` `kernel_sec2_tu102.c:64`) and GA102 variants of reset-into-RISC-V
(`kernel_falcon_ga102.c:84-95`).
Sequence: pre-reset wait on `HWCFG2.RESET_READY` (bounded, timeout ignored) -> `ENGINE.RESET=1` -> 10 reads of ENGINE -> `RESET=0` ->
10 reads -> wait `HWCFG2.MEM_SCRUBBING==0` -> (RISC-V only) `RISCV_BCR_CTRL = CORE_SELECT_RISCV|VALID|BRFETCH`.
Bases: GSP `0x110000` (engine `0x1103c0`, RISC-V base `0x111000`, FBIF `0x110600`); SEC2 `0x840000` (engine `0x8403c0`, RISC-V base `0x841000`,
FBIF `0x840600`). `HWCFG2` rel `0xf4` (RISCV bit10, MEM_SCRUBBING bit12, RESET_READY bit31); `RISCV_CPUCTL` rel `0x388` (HALTED bit4,
ACTIVE_STAT bit7); `RISCV_BCR_CTRL` rel `0x668`. Not implemented: `PFALCON.RM=chipId0` write after falcon reset.
Note: GA10x scrub wait polls `HWCFG2`, not `DMACTL` (the TU102 variant).

## 5e. WPR metadata V1, heap sizing, ELF sections - `[A]`, implemented in `gpu/ga10x_wpr_meta.rs`

GA10x uses `GspFwWprMetaV1` via the TU102 path (struct `gsp_fw_wpr_meta_v1.h`, field order and offsets verified by me: `bootCount`@200,
crash queue@224, flags@241, `verified`@248). `MAGIC=0xdc3aae21371a60b3`, `REVISION=1`, `VERIFIED=0xa0a0a0a0a0a0a0a0`, `FLAGS_CLOCK_BOOST=bit0`,
`WPR_ALIGNMENT=128 KiB` (`gsp_fw_wpr_meta.h:212-219`, `gsp_init_args.h:31`).
From the subagent report (constants not all independently re-read): FRTS size on GA10x = 1 MiB (`kgspGetFrtsSize_TU102`, GA100 = 0);
non-WPR heap = align_up(1 MiB GSP portion + PMU reserved non-WPR size, 64 KiB) then 1 MiB (PMU reserved value NOT found);
WPR heap = 7 MiB OS carveout + 8 MiB base + align_up(96 KiB x GB, 1 MiB) + 96 MiB client alloc + 55 MiB ucode reclaim, clamped to
[37, 265] MiB (`kernel_gsp.c:8648`, `gsp_fw_heap.h`); scrubber clamp not modelled. WPR end margin (`kgspGetWprEndMargin_TU102`,
`kernel_gsp_tu102.c:1359-1417`) is 0 unless a registry override or a previous boot attempt applies.
ELF sections: `.fwversion`, `.fwimage`, `.fwlogging`, `.fwsignature_ga10x` (prefix `.fwsignature_` + family `ga10x`; `kernel_gsp.c:7658-7760`).
`RM_RISCV_UCODE_DESC` is 96 fixed bytes of u32 fields (version@0 ... appVersion@28, manifestOffset@32, monitorDataOffset@40,
monitorCodeOffset@48; derived by the agent, not yet re-verified).

## 5f. `ucodes_ga10x.bin` container (R620) - observed structure only, meaning NOT established

Header: magic `NVUCODES`, u32 version 1, u32 count `0x4c7` (1223), 0x30-byte header, then 24-byte records `{u32 4, u32 id<<8, u32 value, 0, 0, 0}`
(values repeat: `0x16c`, `0x5a100`, `0x5cc00`, `0x27100`). Interpretation requires disassembling `nvlddmkm.sys` (Ghidra analysis of R620
in progress under `~/nvdriver-ref/ghidra-projects/`).

## 5g. GFW boot, WPR2, FWSEC-FRTS, scrubber, debug mode - `[A]`, checks implemented in `gpu/ga10x_gfw.rs`

From a read-only subagent report; register addresses re-verified by me against the published headers (WPR2 LO/HI `0x1fa824/0x1fa828`
VAL=bits 31:4 = address>>12; PLM `0x118128`; GFW_BOOT = `SCRATCH_GROUP_05(0)` = `0x118234` PROGRESS 7:0 = `0xff`; `VBIOS_SCRATCH(0x0e)` = `0x1438`
FRTS_ERR_CODE 31:16).
- **FWSEC source: the VBIOS ROM** (only producer is `kvbiosExtractFwsecUcode`, `kern_vbios.c:1213-1265`; no driver-supplied FWSEC found).
  This resolves the open question in section 5 (reported by the agent; the ROM-parse bodies were not all read). BIT token `0x70` -> falcon ucode
  table; AppID `0x05` always accepted, else `0x45` (FWSEC_DBG, debug fuse) or `0x85` (FWSEC_PROD). FRTS cmd id `0x15`, SB `0x19`
  (`kern_vbios_tu102.c:91-92`); FRTS region offset is in 4 KiB units (`frtsOffset>>12`, size `0x100` = 1 MiB).
- FRTS runs through `kgspExecuteHsFalcon_GA102` on the GSP falcon with no mailboxes; success = scratch error NONE, `WPR2_HI.VAL!=0`,
  `WPR2_LO.VAL == frtsOffset>>12` (`kern_vbios_tu102.c:997-1034`).
- GFW boot wait: GSP falcon halted (2.05 s total budget), PLM bit0 set, progress `0xff`. `kgspIsWpr2Up` = `WPR2_HI.VAL != 0`.
- Scrubber is AD102-family only; GA10x has none (a NULL HAL if ever allocated - flagged, unconfirmed). Debug mode =
  `NV_FUSE_OPT_SECURE_GSP_DEBUG_DIS` (`0x82074c` bit0 == 0; an earlier note said `0x2174c`, which was wrong, found by VM run #4) .
- GSP "started" check after Booter: RISC-V ACTIVE (`0x111388` bit7) OR GSP MAILBOX0 bit31 (processor suspended); then status queue init and
  `GSP_INIT` RPC (`kernel_gsp_tu102.c:401-425`).
- Not found: `s_vbiosPatchInterfaceData` body (how the FRTS command is patched into FWSEC DMEM), `NV_WPR_BLOCK_GRANULARITY`.

## 5h. FWSEC parsing, signature choice, DMEM patch - `[A]`, implemented in `gpu/ga10x_fwsec.rs`

Chain: BIT header (byte scan for `0xB8FF`+`"BIT\0"`, checksum of `HeaderSize` bytes == 0; `kern_vbios.c:401-452`) -> token `0x70` v2 size>=4
(data ptr read WITHOUT the expansion-ROM offset) -> falcon ucode table at `expansionRomOffset + FalconUcodeTablePtr` (hdr: ver 1, hdr>=6, entry>=6)
-> entry app id `0x05` or `0x45` (debug) / `0x85` (prod) -> descriptor at `expansionRomOffset + DescPtr` (header: bit0 available, bits 15:8
version, 31:16 size) (`kern_vbios.c:466-690`). V3 desc (44 B) maps to the HS ucode fields (`kern_vbios.c:913-940`, re-verified): codeOffset 0,
imem{Size,Pa,Va} from IMEMLoadSize/PhysBase/VirtBase, dataOffset = imemSize, dmem{Size,Pa} from DMEMLoadSize/PhysBase, dmemVa invalid,
hsSigDmemAddr = PKCDataOffset, ucodeId, engineIdMask, interfaceOffset. Stored image = `descOffset + descSize` (IMEM then DMEM, 256-aligned size);
signature blob = the `descSize - 44` bytes after the desc, 384-byte RSA-3K signatures.
Signature choice (`kern_vbios_tu102.c:864-891`): version = highest set bit of fuse register `0x8241c0 + 4*(ucodeId-1)` + 1 (0 if none); mask
`1<<version` must be in `SignatureVersions`; offset = 384 x set bits below it; copied to DMEM at `hsSigDmemAddr`.
FRTS command (44 B): READ_VBIOS_DESC {1, 24, gfwImageOffset 0, gfwImageSize 0, flags 2} + FRTS_REGION {1, 20, frtsOffset>>12, 0x100, media FB=2}.
DMEM patch (`kern_vbios_tu102.c:663-768`): interface table at `interfaceOffset` (hdr 4 B, entries 8 B stride, entryCount>=2); entry id `4` =
DMEM mapper (64 B; `cmd_in_buffer_offset`@8, `cmd_in_buffer_size`@12, `init_cmd`@44); write cmd at `cmd_in_buffer_offset`, set `init_cmd`.
Deviation (deliberate): the Rust bounds-checks `cmd_in_buffer_offset + len` and rejects an undersized input buffer; NVIDIA checks
`entry.dmemOffset + len` and only logs the size problem. Only V3 descriptors supported; V2 (boot-with-loader) is rejected.
Not verified against a real VBIOS: the 3070's own ROM layout (expansion-ROM offset, descriptor version) is unknown until read from the card.

## 5i. Composition: stage-one bootstrap - implemented in `gpu/ga10x_boot.rs` (`[A]` + offline fake only)

`bootstrap()` follows `kgspBootstrap_TU102` (`:349-410`): [FRTS>0: GSP falcon reset -> FWSEC HS run -> FRTS result check] -> GSP reset into RISC-V
-> LibOS args into GSP MAILBOX0/1 -> SEC2 reset -> Booter Load HS run with the WPR-meta address in SEC2 MAILBOX0/1 -> require SEC2 MAILBOX0 == 0 ->
GSP `FALCON_OS` = appVersion -> require RISC-V active or GSP MAILBOX0 bit31. NOT covered: status queue init and the `GSP_INIT` RPC (stage two, reuse the
existing transport), the optional scrubber (AD10x only), GFW-boot wait before this (`ga10x_gfw::gfw_boot_complete` exists, not yet sequenced), and
everything the caller must stage first (images in sysmem, patched FWSEC DMEM + signature, WPR meta, LibOS args). The Booter Load ucode and the
bootloader/RISC-V descriptor still need the `ucodes_ga10x.bin` / `gsp_ga10x.bin` containers decoded (Ghidra REA pending).

## 6. Still to read (next iterations)

1. ~~HS falcon executor~~ done (5b). Remaining: `kgspExecuteCoreResume` (`turing/kernel_gsp_falcon_tu102.c:457`) and falcon reset/reset-into-RISC-V (`kflcnReset`, `kflcnResetIntoRiscv`, in `kernel/gpu/falcon/arch/`).
2. Register headers `published/ampere/ga102/dev_falcon_v4.h` etc. (offsets/bitfields).
3. `tu102.c`: `kgspResetHw` (`:763`), `kgspIsWpr2Up` (`:1048`), `kgspWaitForGfwBootOk` (`:1060`), scrubber (`:1333`),
   `kgspGetWprEndMargin` (`:1359`), `kgspGetFrtsSize` (`:1443`).
4. FWSEC-FRTS command execution (`kvbiosExecuteFwsecFrtsCmd`), VBIOS parsing for the FWSEC image.
5. Heap-size helpers and the WPR meta struct definition.
6. GSP init RPCs and status queue (already partly present in the repo for GB202).

## 5j. Stock R620 firmware file selection and loading (Ghidra headless, nvlddmkm.sys 621.47) [A]

- One selector function (image VA 0x1400f80e0) maps (file kind, chip-family code) to an ANSI file name: kind 0 -> `gsp_*.bin`, 1 -> `gsp_log_*.bin`, 2 -> `ucodes_*.bin`. Family codes 1-3 select the `tu10x` set; codes 4,5,6,8,9,10,11,12 select the `ga10x` set (so Ampere, Ada and the other GA10x-class chips all use `ucodes_ga10x.bin`). Anything else yields an empty name and an error.
- Its caller (0x1400f7e40) joins the driver's own directory path with that name, opens it with `ZwCreateFile` (read access), queries its size with `ZwQueryInformationFile` (class 5, standard info), rejects size 0 or >= 4 GiB, allocates a pool buffer of exactly that size and reads the whole file with `ZwReadFile`. So the container is read whole into non-paged-style memory and parsed from memory; no mapping/streaming.
- The scalar search for the 64-bit `NVUCODES` magic found no immediate compare; the container parser is elsewhere.
- Chip-family code derivation (in the adapter-start routine at 0x1400f5dd0, which is the only caller of the loader): code = f(boot42 >> 20, masked 0x3f0 for the architecture group, low nibble for the member): group 0x160 -> 1 or 2 (2 if member > 6); group 0x170 -> 3 if member == 0 (GA100) else 4 (GA102..GA107, so **GA104 = 4 -> `ga10x`**); 0x180 -> 6; 0x190 -> 5; 0x1a0 -> 8 (11 for members 0xb/0xc); 0x1b0 -> 9 (12 if member > 10); 0x1c0 -> 10. Loading is only attempted when a "firmware enabled" flag is set.
- The same routine reads registry values `EnableGpuFirmware` (default 0x12 when absent; bit 4 is cleared by an internal predicate) and `EnableGpuFirmwareLogs` (default 2), loads the driver directory via `IoQueryFullDriverPath` (truncating at the last backslash), then loads `gsp` (kind 0) and `ucodes` (kind 2) - failing the start if either is missing when GSP is required - and the log image (kind 1) only if logs are enabled. It then hands the buffers (pointer+size pairs) to the RM init structure at 0x1568-sized local, setting per-engine ucode slots with ids 0xa1, 0xb, 0x45, 0xc, 0x100 when a table of 16-byte entries is present (non-zero pointer -> pointer, size, size2, id). Those ids are the engine/ucode ids the later Booter/FWSEC selection uses; the container parse itself is in the callee invoked with that structure (decompile run `621.47-funcs3.c` pending).
- Implication for our driver: we need the same load-from-driver-directory path (ZwCreateFile/ZwReadFile from kernel-wddm at PASSIVE_LEVEL, buffer via ExAllocatePool2) for `gsp_ga10x.bin` and `ucodes_ga10x.bin`; both stay outside the repo and are supplied by the user's own stock driver install.

## 5k. `ucodes_ga10x.bin` container layout (621.47, measured on the user's own copy) [A]

Structural facts verified by parsing the file (56,128,512 B); nothing copied into the repo:
- Header 0x30 B: u32 `0x4355564e` `0x5345444f` ("NVUCODES"), u32 version = 1, u32 slot count = 0x4c7 (1223), u32 x2 of unknown purpose (`0xfe003951`, `0x1d258e32`: looks like a build id/hash), rest zero.
- Slot table at 0x30: 0x4c7 slots of 24 B = {u32 size, u32 0, u32 0, u32 0, u32 kind (observed always 4 when used), u32 file offset}. 864 slots are used, 359 are all-zero (indexed table with holes: used runs such as 0-7, 12-19, 21-24, 27-36, 75-144, 258-266, 276-309, ... 68 runs, e.g. slots 0/1 are 0x16c B, slot 2 is 0x5a100 B).
- Table ends at 0x72d8; first payload at 0x7300; payloads are packed in increasing offset order with 0x100 alignment and tile the file up to 0x3587360 (file size 0x3587400), so the file is a flat blob store: a slot is not self-describing.
- Payload kinds are mixed: small headers (0x60 B, 0x24 B, 0x54 B, 0x0c B, 4 B), signature-like 0x100/0x180/0x300/0x400-ish blobs, and large code/data images (0x2c000, 0x21f30, 0x5a100). Which slot is Booter Load/Unload, FWSEC, SEC2 RTOS etc. is NOT encoded in the file: it comes from per-chip index tables inside `nvlddmkm.sys` (the RM init structure receives buffer pointers and ucode ids 0xa1, 0xb, 0x45, 0xc, 0x100, see 5j).
- Consequence: to use this container we must recover the slot-index tables from the driver (Ghidra), or take Booter/bootloader images from another source. Open: which of the ids 0xa1/0xb/0x45/0xc/0x100 is the Booter-Load on GA10x.

## 5l. Real VBIOS dumps from the user's cards (sysfs `rom`, 2026-12-09) [A]

- Dumped with the user's approval via `/sys/bus/pci/devices/<bdf>/rom` (root, enable/read/disable) to `~/Downloads` and copied to `~/nvdriver-ref/vbios/` (outside the repo): RTX 3070 (`10de:2484`, PNY `196e:136e`) 156,672 B, SHA-256 `8a133093...cbbb`; GTX 1070 (`10de:1b81`, Gigabyte `1458:3701`) 131,072 B, SHA-256 `f9d33bb2...50fb`.
- 3070 image chain: image 0 = x86 legacy at 0x0 (0xfe00 B, PCIR device 0x2484), image 1 = EFI (type 3) at 0xfe00 (0x16600 B, last). BIT header at 0x1b0 (17 tokens, token size 6, so pointers are 16-bit); the 0x70 falcon-data token (v2, size 4) points at 0x3f7, which holds the dword 0x705c3. That is the falcon ucode table offset, and it lies beyond the 0x26400 B dump, so **the sysfs walk stops before the extended image that holds FWSEC**. The parser correctly reports `Truncated` (test `real_3070_sysfs_dump_lacks_the_falcon_ucode_table...`).
- To obtain the whole ROM, either read the PROM window through BAR0 (stock RM does this, 0x300000 mirror) or use a full TechPowerUp image of the same family; the BAR0 read touches the live GPU (3070 is owned by the running VM) so it was NOT attempted.
- Not yet checked: the same chain walk and BIT token list for the 1070 dump (Pascal has no FWSEC; its ucode table / devinit script is relevant for the pre-GSP path).

## 5m. Full RTX 3070 VBIOS read through BAR0 PROM by our own driver (VFIO VM, 2026-12-09) [A]

- Method: `kernel-wddm/src/vbios_dump.rs` (diagnostic) + core `gpu/vbios_rom.rs` read the 1 MiB PROM window at BAR0 0x300000 in StartDevice on the passed-through 3070 and wrote it to `C:\Windows\Temp\nvwin_vbios_174A1000.rom`; copied out, guest and host SHA-256 `89ace2b6...257f2`, saved outside the repo as `~/nvdriver-ref/vbios/rtx3070-pny-196e-136e-full.rom` (and `~/Downloads/`). The earlier sysfs dump is an exact prefix. The ROM did not need the shadow-bit change to be read (logged line `VbiosDmp` complete, no error); data extends to 0xea303.
- Layout: x86 image 0x0 (0xfe00), EFI image 0xfe00 (0x16600), NVIDIA header at 0x26400, further extended images with `NPDS` at 0x26540, 0x2ba20, 0x33032, 0xb7c20; ROM directory marker `RFRD` at 0x3354e; BIT at 0x1b0; last data at 0xea303.
- BIT 0x70 falcon-data token (v2, 16-bit pointer 0x3f7) holds 0x705c3. Brute force over bases found exactly ONE base where it lands on a valid falcon ucode table (ver 1, hdr 6, entry 6, 16 entries): **base 0x16600** -> table at 0x86bc3. The rule that yields 0x16600 is not understood (it equals the EFI image's length field); treat it as empirical for this ROM until confirmed on another ROM or against the stock reader.
- Table entries seen: app ids 0x45 (FWSEC debug) and 0x85 (FWSEC prod) with target 0x07, plus 0x49/0x89 and others.
- `parse_fwsec(rom, 0x16600, 0x1b0, debug)` succeeds for both: IMEM 0xde00 B + DMEM 0x800 B = stored 0xe600 B, HS sig DMEM addr 0x5a4, engine-id mask 0x400, ucode id 9, 3 signatures x 384 B (versions mask 7), DMEM interface at 0x1c. Prod image at 0x42e14 (274196), debug image at 0x34fe8 (214120). Test `parses_real_3070_full_rom_when_present_on_linux_host`.
- Still open: confirm GA10x FWSEC ucode_id/engine mask semantics against the HS-falcon reader (5b), and derive the base rule.

## 5n. Booter (SEC2) image format and load contract, from nouveau + public Linux blobs [A]

Sources: nouveau `nvkm/falcon/{fw.c,ga100.c,ga102.c,gm200.c}`, `nvkm/subdev/gsp/{ga102.c,tu102.c}`, `include/nvfw/{fw.h,hs.h}`, `gsp/rm/r535/gsp.c` (research by a haiku subagent, then re-checked by me against the real file `~/nvdriver-ref/firmware-linux/ga102-booter_load-570.144.bin` and `ga100.c` directly). Implemented offline in `gpu/ga10x_booter.rs` `[V]` (not run on hardware).
- File = `bin_hdr` (24 B: magic 0x10de, ver, size, header_offset 0x18, data_offset, data_size) -> `hs_header_v2` at header_offset (36 B: sig_prod_offset, sig_prod_size, patch_loc ptr, patch_sig ptr, meta ptr, meta size, num_sig ptr, load-header ptr, load-header size; *ptr fields are file offsets of u32 values*) -> meta {fuse_ver, engine_id, ucode_id} -> `hs_load_header_v2` (os_code off/size, os_data off/size, num_apps, apps[16 B each: off, size, data_off, data_size]).
- Measured on booter_load-570.144 (ga102): payload 0xec00 at file 0x378 = os_data 0x8a00 + 0x6200; app0 IMEM {0x100, 0x8900}; 2 production signatures x 0x180; patch location 0x8a10 (payload-relative, so DMEM-side signature offset = 0x8a10 - 0x8a00 = 0x10); meta {fuse 1, engine 1, ucode 3}. booter_unload: payload 0x9d00, 2 signatures.
- Signature choice (`ga100_flcn_fw_signature`, verified in source): fuse register = base + 4*(ucode_id-1) with base 0x824140 (engine bit 0), 0x824100 (bit 2) or 0x8241c0 (bit 10); if non-zero: idx = image_fuse_ver - fls(reg) (error if image older than device fuse), else last signature. nouveau does not bounds-check; our parser does.
- Falcon load/boot on SEC2 (`falcon/ga102.c:112-146`, `gm200.c:217-246`): BROM regs 0x210 <- dmem_sign, 0x19c <- engine_id, 0x198 <- ucode_id, 0x180 <- 1; mailbox 0 (0x040) <- WPR-meta addr low (mailbox 1 high), 0x104 <- boot addr (= app0 offset), 0x100 <- 2 (start); poll 0x100 bit 0x10 (halt) up to 2 s; success = mailbox0 reads back 0. Same register set as `ga10x_hs_falcon.rs` already implements.
- GSP bootloader (`bootloader-*.bin`, not an nvfw_bl_desc): bin_hdr then `RM_RISCV_UCODE_DESC` (21 x u32: version, bootloaderOffset/Size, bootloaderParamOffset/Size, riscvElfOffset/Size, appVersion, manifestOffset/Size, monitorDataOffset/Size, monitorCodeOffset/Size, bIsMonitorEnabled, swbromCode/Data offset+size, fbReservedSize, bSignedAsCode); monitorCodeOffset/monitorDataOffset/manifestOffset/appVersion feed the WPR meta, appVersion is written to GSP FALCON_OS (0x80), then RISC-V active (0x388 bit 7) is checked. (Offsets of the 21 fields are summed from the struct, not compiler-verified; real-file check still to do.)
- Version risk: the only local blobs are Linux 570.144 (and 535.113.01); our GSP image is R620 (620.85). Whether a 570 Booter accepts a 620 WPR meta is unknown and can only be settled in the VM. The Windows `ucodes_ga10x.bin` slot mapping (5k) remains the way to get the matching R620 Booter.

### 5n-b. GSP RISC-V bootloader descriptor verified on a real file [A][V]
`gpu/ga10x_bootloader.rs` (written by a haiku subagent, reviewed and re-run by me) parses `bootloader-*.bin`. On the real public `ga102-bootloader-570.144.bin` the RM_RISCV_UCODE_DESC is: version 5; bootloader 0x5000 (+0x880) and its param block 0x5880 (+0x10); no ELF (offset/size 0); appVersion 0; manifest 0x0 (+0x800), monitor data 0x800 (+0x1000), monitor code 0x1800 (+0x2900), monitor enabled 1; no swbrom; fbReservedSize 0x6000; signedAsCode 0. Payload 0x6000 B at file 0x6c, and the file is exactly 0x606c long (the header's bin_size 0x6100 overstates it, so bin_size is ignored). Manifest, monitor data and monitor code tile the first 0x4100 payload bytes with no gaps, which supports the field order. These are the values the WPR meta takes (monitorCodeOffset -> bootloaderCodeOffset, monitorDataOffset -> bootloaderDataOffset, manifestOffset -> bootloaderManifestOffset; appVersion -> GSP FALCON_OS).

## 5o. Existing stage-two code and what an Ampere port can reuse (haiku survey of this repo, not independently re-read) [A]

- The LIVE Blackwell path is `kernel-wddm/src/gsp_session.rs::try_start_live` (called from dxgk.rs StartDevice); `gsp_transport.rs::boot_gb202_fsp_and_gsp_rm` has only test callers and uses a different, R580-style RPC set (0x48/0x49/0x41/0x4a, 88-byte FMC) than the live R620 path (GMCAPI `GSP_INIT` TLV, 256-byte FMC).
- Live-path order: pre-stage LibOS log rings + shm queues + RMARGS + LibOS args + WPR meta; build GspSystemInfo and push the `GSP_INIT` TLV into the cmdq WITHOUT ringing the doorbell; FSP handshake / CoT / FMC (Blackwell-only); wait `gsp_released`, check RISC-V active; THEN publish queue pointers (`NV_PGSP_MSGQ_TAIL_0` <- msgq read ptr, `NV_PGSP_QUEUE_HEAD_0` <- cmdq write ptr), pump until the `GSP_INIT` response / `GSP_INIT_DONE`, run `GSP_RUN_CPU_SEQUENCER` (0x1002) payloads, mark Ready. No SET_REGISTRY in the live path.
- Arch-independent and reusable for Ampere: `Queues::new`/`write_headers_r620`/`write_rm_args_r620_ext`, `write_libos3_rmargs_r620_full`, `parse_riscv_bootloader` (ga10x_gsp.rs), `GspSystemInfo::encode_r620_gsp_init_tlv`, `pack_gmcapi_620`, `execute_rpc_sequencer`, `GspRadix3Layout::compute`, ring read/write helpers, doorbell register constants (`NV_PGSP_QUEUE_HEAD_0` 0x110c00, `CMDQ_TAIL_0` 0x110c04, `QUEUE_TAIL_0` 0x110c80, `MSGQ_TAIL_0` 0x110c84).
- Blackwell-specific (all of fsp.rs, the FSP/FMC/BCR steps, `live_gsp_boot_supported`, `try_start_live` guard) must be replaced for GA10x by FWSEC-FRTS + Booter-on-SEC2 + `ga10x_boot::bootstrap` (already offline-built, unwired).
- Suspected defects in the existing live path (to confirm before touching Blackwell code): (1) `GspReady` is logged unconditionally after a `GSP_INIT_DONE` break even if the init response/static info was never received (gsp_session.rs ~1653-1724); (2) `BootPhase` is set directly instead of via `advance`; (3) hard-coded GB202 PCI ids in the GSP system info (vendor/device 0x2b85_10de, subsystem 0x1761_19da, rev 0xa1, config mirror 0x92000) must come from the probed identity for GA10x; (4) two conflicting FRTS offsets (0xC0_0000 vs 0x92_0000); (5) `gsp_live.rs` defines `NV_PGSP_QUEUE_TAIL_0` = 0x110c04 (the cmdq tail) while `gsp_rpc.rs` defines it as 0x110c80; (6) `ArchFamily::Ampere` is in neither `requires_gsp` nor `is_pre_gsp`; (7) the default `SequencerHost::delay_us` is a no-op.
- Plan: do NOT refactor the Blackwell live path blind. Add an Ampere stage-two orchestrator in `src/nvidia` (offline-tested with fakes) that reuses the helpers above, fixes the Ready gating, and takes PCI ids from the identity; then add a separate Ampere branch in `kernel-wddm` that stages memory and calls it.

## 5p. Expansion-ROM offset rule and FRTS staging - `[A]` + offline test `[V]`

The "empirical" FWSEC table base 0x16600 is the RM's `expansionRomOffset` (`s_locateExpansionRoms`, `kern_vbios_tu102.c:363-490`): walk the PCI
image chain (NPDE sub-image length / last-image overrides), `expansionRomOffset = offset(first code-type 0xE0 image) - size(first code-type 0x00
image)`. On the user's 3070 ROM: 0x26400 - 0xfe00 = 0x16600. Implemented as `ga10x_fwsec::expansion_rom_offset`, asserted against the real ROM.
Also added `ga10x_fwsec::stage_frts_image` (copy image, patch signature by fuse version, patch FRTS command) and `ga10x_boot::run_frts`
(FWSEC-FRTS alone, usable as a first silicon probe). Real-ROM note: the production signature slot 0 is all-zero, slots 1-2 are real.
Offline only; nothing run on silicon.

## 5q. First silicon result: FWSEC-FRTS on the RTX 3070 (VFIO VM run #8, `[VM]`)

FWSEC-FRTS ran and passed `check_frts_result` on GA104 (WPR2 up at `0x1FFE00000`). Three bugs found on the way, all fixed: (1) debug-fuse register is
`0x82074c` not `0x2174c`; (2) `memmgrReadMmuLock` exists only for GA100, so GA102-GA107 ignore the MMU lock (the raw lock registers hold a 256 MiB..7.9 GiB
region that must NOT bound the layout); (3) `kflcnReset_TU102` includes `kflcnSwitchToFalcon_GA102` (BCR core select falcon, wait VALID) and a `FALCON_RM =
PMC_BOOT_0` write; without them falcon registers read `0xbadf5620`. Also: klog `record()` truncates to 32 bits (use `record_u64x2`), and a failed FWSEC attempt leaves
GFW progress at 1 until the guest restarts (guest-internal restart resets the passed-through GPU).

## 5r. First silicon result: Ampere stage one through Booter Load + GSP RISC-V start (VFIO VM run #10, `[VM]`)

`bootstrap` completes on the RTX 3070: FWSEC-FRTS -> GSP reset into RISC-V -> Booter Load (SEC2, WPR-meta address in MAILBOX0/1, result MAILBOX0 == 0) -> FALCON_OS -> RISC-V active.
Bug found on the way: Booter BOOTVEC must be `app[0].offset` (nouveau `ga102_gsp_booter_ctor`, `boot_addr`), I had 0; with BOOTVEC 0 SEC2 halted without touching MAILBOX0.
Facts: Linux 570.144 ga102 booter_load + bootloader work with the R620 (621.47) `gsp_ga10x.bin` ELF; layout constants for GA104 (confirmed from generated HALs): non-WPR heap 1 MiB, PMU
reserved 0, FW heap 167 MiB at 8 GiB (clamped by the 256 MiB prescrub rule, no 265 MiB cap on the calculated path), boost flag set, paging 0, end margin 0.
Next: status queue link + GMCAPI GSP_INIT (stage two), then Ready gating, sysmem flush, unload.
