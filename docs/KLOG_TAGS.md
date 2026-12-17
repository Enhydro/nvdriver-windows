# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 345
- Call sites resolved: 448
- Unresolved calls (parameter tags): 3
- Tags longer than 8 bytes: 65
- 8-byte-prefix collisions: 4
- Check violations: 0

## Long Tags (>8 bytes)

| Tag | Bytes | Sites |
|---|---|---|
| `AddDevice` | 9 | 1 |
| `AmpDspAll` | 9 | 1 |
| `AmpDspCli` | 9 | 1 |
| `AmpDspCon` | 9 | 1 |
| `AmpDspDev` | 9 | 1 |
| `AmpDspHds` | 9 | 1 |
| `AmpDspIns` | 9 | 2 |
| `AmpDspObj` | 9 | 1 |
| `AmpDspSti` | 9 | 1 |
| `AmpDspSub` | 9 | 1 |
| `AmpDspSup` | 9 | 1 |
| `AmpFreeCli` | 10 | 1 |
| `AmpInitDn` | 9 | 2 |
| `AmpMsgBad` | 9 | 1 |
| `AmpOutAct` | 9 | 1 |
| `AmpOutCon` | 9 | 1 |
| `AmpOutDfp` | 9 | 1 |
| `AmpReady570` | 11 | 1 |
| `AmpRecRst` | 9 | 1 |
| `AmpResume` | 9 | 1 |
| `AmpResume2` | 10 | 1 |
| `AmpRpcRsp` | 9 | 1 |
| `AmpRstBcr` | 9 | 1 |
| `AmpRstErr` | 9 | 1 |
| `AmpStName` | 9 | 1 |
| `AmpStatErr` | 10 | 1 |
| `AmpUnlDead` | 10 | 1 |
| `AmpUnlRpc` | 9 | 1 |
| `AmpUnlWpr` | 9 | 1 |
| `ChildStat` | 9 | 1 |
| `CreateCtx` | 9 | 1 |
| `CreateDev` | 9 | 1 |
| `CreateProc` | 10 | 1 |
| `DdiCrAlloc` | 10 | 1 |
| `DdiCrProc` | 9 | 1 |
| `DdiEscape` | 9 | 1 |
| `DdiOpenAl` | 9 | 1 |
| `DdiRender` | 9 | 1 |
| `DdiSubmit` | 9 | 1 |
| `EvoClasses` | 10 | 2 |
| `EvoHeadLk` | 9 | 1 |
| `ForeignAl` | 9 | 1 |
| `ForeignEs` | 9 | 1 |
| `GetDevInf` | 9 | 1 |
| `GspBadMsg` | 9 | 1 |
| `GspBcrErr` | 9 | 1 |
| `GspFspBsy` | 9 | 1 |
| `GspFspRep` | 9 | 1 |
| `GspGmcBad` | 9 | 1 |
| `GspImgOom` | 9 | 1 |
| `GspLeakDm` | 9 | 1 |
| `GspLogPut` | 9 | 1 |
| `GspNvdmUk` | 9 | 1 |
| `GspRepErr` | 9 | 1 |
| `GspShmOom` | 9 | 2 |
| `GspUnload` | 9 | 1 |
| `GspUnpErr` | 9 | 1 |
| `KdPresBad` | 9 | 2 |
| `RemoveDevice` | 12 | 1 |
| `SetRootPT` | 9 | 1 |
| `SetSrcMpo` | 9 | 1 |
| `StartBAR0` | 9 | 1 |
| `StartBAR1` | 9 | 1 |
| `StartBAR2` | 9 | 1 |
| `StopDevice` | 10 | 1 |

## 8-Byte Truncation Collisions

| Prefix | Tags |
|---|---|
| `AmpDspSu` | `AmpDspSub`, `AmpDspSup` |
| `AmpReady` | `AmpReady`, `AmpReady570` |
| `AmpResum` | `AmpResume`, `AmpResume2` |
| `StartBAR` | `StartBAR0`, `StartBAR1`, `StartBAR2` |

## All Call Sites

| Tag | Location | Kind | Doc comment above |
|---|---|---|---|
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1806` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:581` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:212` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:658` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:556` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:250` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:430` | record | // FWSEC-SB resets the GSP falcon, Booter Unload on SEC2 drops WPR2, then boot normally. |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:449` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:456` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:461` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:466` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:488` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:509` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:546` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:576` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:697` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:716` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:738` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:742` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:821` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1154` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1173` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1216` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1253` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1270` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1291` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1341` | record |  |
| `AmpDbg0` | `kernel-wddm/src/gsp_session/ampere.rs:1058` | record | // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO. |
| `AmpDbg1` | `kernel-wddm/src/gsp_session/ampere.rs:1065` | record |  |
| `AmpDbg2` | `kernel-wddm/src/gsp_session/ampere.rs:1072` | record |  |
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2846` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2707` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2831` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2721` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2809` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2789` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2685` | record | // with an RM failure status in the 8-digit klog rendering. |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2879` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2743` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2692` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2732` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2800` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2606` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2616` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2571` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:765` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2903` | record |  |
| `AmpFwVer` | `kernel-wddm/src/gsp_session/ampere.rs:519` | record |  |
| `AmpGmcRx` | `kernel-wddm/src/gsp_session/ampere.rs:886` | record |  |
| `AmpGspA` | `kernel-wddm/src/gsp_session/ampere.rs:955` | record_u64x2 |  |
| `AmpIcd0` | `kernel-wddm/src/gsp_session/ampere.rs:1082` | record_u64x2 |  |
| `AmpIcd1` | `kernel-wddm/src/gsp_session/ampere.rs:1085` | record_u64x2 |  |
| `AmpIcd2` | `kernel-wddm/src/gsp_session/ampere.rs:1088` | record_u64x2 |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:879` | record |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:1503` | record |  |
| `AmpLay1` | `kernel-wddm/src/gsp_session/ampere.rs:643` | record_u64x2 |  |
| `AmpLay2` | `kernel-wddm/src/gsp_session/ampere.rs:644` | record_u64x2 |  |
| `AmpLay3` | `kernel-wddm/src/gsp_session/ampere.rs:645` | record_u64x2 |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:852` | record |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:1409` | record |  |
| `AmpMsg` | `kernel-wddm/src/gsp_session/ampere.rs:1467` | record |  |
| `AmpMsgBad` | `kernel-wddm/src/gsp_session/ampere.rs:1444` | record |  |
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2540` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2512` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2502` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:790` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:1315` | record |  |
| `AmpPk0` | `kernel-wddm/src/gsp_session/ampere.rs:984` | record_u64x2 |  |
| `AmpPk1` | `kernel-wddm/src/gsp_session/ampere.rs:989` | record_u64x2 |  |
| `AmpPk2` | `kernel-wddm/src/gsp_session/ampere.rs:994` | record_u64x2 |  |
| `AmpPk3` | `kernel-wddm/src/gsp_session/ampere.rs:999` | record_u64x2 |  |
| `AmpPk4` | `kernel-wddm/src/gsp_session/ampere.rs:1004` | record_u64x2 |  |
| `AmpPk5` | `kernel-wddm/src/gsp_session/ampere.rs:1009` | record_u64x2 |  |
| `AmpR570L` | `kernel-wddm/src/gsp_session/ampere.rs:1295` | record_u64x2 |  |
| `AmpR570M` | `kernel-wddm/src/gsp_session/ampere.rs:1296` | record_u64x2 |  |
| `AmpR570Q` | `kernel-wddm/src/gsp_session/ampere.rs:1294` | record_u64x2 |  |
| `AmpReady` | `kernel-wddm/src/gsp_session/ampere.rs:935` | record |  |
| `AmpReady570` | `kernel-wddm/src/gsp_session/ampere.rs:1520` | record |  |
| `AmpRecRst` | `kernel-wddm/src/gsp_session/ampere.rs:434` | record |  |
| `AmpRecov` | `kernel-wddm/src/gsp_session/ampere.rs:442` | record |  |
| `AmpResume` | `kernel-wddm/src/gsp_session/ampere.rs:308` | record |  |
| `AmpResume2` | `kernel-wddm/src/gsp_session/ampere.rs:323` | record |  |
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3090` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:365` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:950` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:871` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1495` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:353` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3129` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3136` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3128` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3127` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3137` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:908` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:913` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1526` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1050` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2988` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2992` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3002` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3013` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2918` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2938` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2948` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2925` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2971` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2975` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2951` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:960` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2195` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:6344` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2551` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2651` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3433` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:8067` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4792` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:6075` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4491` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:5159` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6729` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3528` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3603` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6531` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:4407` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:4408` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:4409` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4522` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5959` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:4459` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:5119` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6800` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4892` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3674` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:5026` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:5027` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:5028` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:5029` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3744` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3783` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3792` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4988` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:6367` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:6091` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:7230` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:944` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1714` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2866` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2774` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:2041` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1769` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1773` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1796` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1812` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1841` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1852` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1872` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1880` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1712` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1720` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1664` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1686` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2313` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2320` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2322` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2372` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2383` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2390` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2392` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2757` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2778` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2782` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2049` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2077` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:2137` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2198` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2206` | record |  |
| `EvoIdx` | `kernel-wddm/src/gsp_session/ampere.rs:2273` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1926` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1930` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1937` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1942` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1952` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1960` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1974` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2266` | record | // SOR index gets its own record instead of the high half of `EvoOr` c. |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2294` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2296` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1697` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:158` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:185` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:189` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:193` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:198` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:201` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:210` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2454` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2668` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2172` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2180` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2244` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2246` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1890` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1975` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:951` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:958` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3282` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2048` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2120` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2071` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:2040` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4669` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6876` | record |  |
| `FrtsDmaA` | `kernel-wddm/src/ga10x_frts.rs:198` | record_u64x2 |  |
| `FrtsDmaB` | `kernel-wddm/src/ga10x_frts.rs:203` | record_u64x2 |  |
| `FrtsDmaC` | `kernel-wddm/src/ga10x_frts.rs:208` | record_u64x2 |  |
| `FrtsOff` | `kernel-wddm/src/ga10x_frts.rs:181` | record_u64x2 |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:46` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:53` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:71` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:80` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:85` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:91` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:95` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:108` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:119` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:122` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:143` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:146` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:150` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:153` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:159` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:177` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:191` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:193` | record |  |
| `FrtsRaw1` | `kernel-wddm/src/ga10x_frts.rs:164` | record_u64x2 | // Raw layout inputs (diagnostic): usable FB MiB, display fuse, VGA workspace reg, MMU lock lo/hi. |
| `FrtsRaw2` | `kernel-wddm/src/ga10x_frts.rs:169` | record_u64x2 |  |
| `FspWait` | `kernel-wddm/src/dxgk.rs:2026` | record |  |
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2641` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2932` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:3103` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1864` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:469` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1800` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1472` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:722` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:724` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1723` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:741` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:742` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:667` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2202` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2393` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:688` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2381` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2398` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2114` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2405` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2412` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:664` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:665` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1645` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1667` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1611` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1761` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:674` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1596` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1069` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2422` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:531` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1876` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1123` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:838` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:627` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:628` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:608` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1038` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1046` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1054` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:536` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1536` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:708` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1929` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1746` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1752` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1818` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:520` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:681` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1857` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:148` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1382` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1402` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1897` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1902` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:701` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1242` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1287` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1261` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:794` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:825` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:555` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:548` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:645` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:646` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:647` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:592` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:1018` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1738` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:277` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:5402` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:5407` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:5429` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:5390` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6611` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:5397` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:937` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:4400` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2760` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:4315` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:863` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:163` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:758` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:777` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:747` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:242` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:249` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2553` | record |  |
| `KdHpdFs` | `kernel-wddm/src/dxgk/display_hooks.rs:158` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:265` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:218` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:327` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:554` | record |  |
| `KdNoCol` | `kernel-wddm/src/dxgk.rs:8224` | record | // observable on the counter). |
| `KdNoGam` | `kernel-wddm/src/dxgk.rs:8189` | record | // Windows host by WI-8P; the fail-closed default above stands until then. |
| `KdNoMon` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:556` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:1043` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:987` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:991` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:109` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:287` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:4017` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:681` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2834` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7998` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:6303` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:4411` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:4412` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:4413` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:4414` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:6182` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:6189` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:6333` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:4106` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6691` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:5079` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:5077` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:5065` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:5067` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:5078` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:5038` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:5110` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:5045` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1912` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1929` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3696` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:4382` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:4428` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2731` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7705` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2673` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:8293` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2849` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2745` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2399` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3865` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3874` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:5215` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:8106` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3513` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3506` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:4008` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3675` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5635` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2882` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:3071` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:8171` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:3120` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3203` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3210` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3217` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3224` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:3135` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7961` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1879` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1882` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1883` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5897` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5944` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4746` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2249` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2277` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6553` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6542` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:6425` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7374` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7409` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:7345` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3887` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7858` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3587` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3657` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6756` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6786` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3926` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:5467` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:5468` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:5469` | record_u64x2 |  |
