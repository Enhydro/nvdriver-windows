# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 342
- Call sites resolved: 443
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
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1795` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:558` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:212` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:635` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:533` | record |  |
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
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2826` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2687` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2811` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2701` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2789` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2769` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2665` | record | // with an RM failure status in the 8-digit klog rendering. |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2859` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2723` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2672` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2712` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2780` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2586` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2596` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2570` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:765` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2883` | record |  |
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
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2539` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2511` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2501` | record |  |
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
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3070` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:365` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:950` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:871` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1495` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:353` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3109` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3116` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3108` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3107` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3117` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:908` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:913` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1526` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1050` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2968` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2972` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2982` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2993` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2898` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2918` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2928` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2905` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2951` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2955` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2931` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:960` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2176` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:6201` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2526` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2618` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3380` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7836` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4649` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5932` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4348` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:5016` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6586` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3469` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3544` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6388` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:4264` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:4265` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:4266` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4379` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5816` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:4316` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4976` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6657` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4749` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3615` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4883` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4884` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4885` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4886` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3685` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3724` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3733` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4845` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:6224` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5948` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:7049` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:935` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2888` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2754` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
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
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2737` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2758` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2762` | record |  |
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
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2453` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2648` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2172` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2180` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2244` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2246` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1890` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1956` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:942` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:949` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3296` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2029` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2101` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2052` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:2021` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4526` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6733` | record |  |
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
| `FspWait` | `kernel-wddm/src/dxgk.rs:2007` | record |  |
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2621` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2954` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:3117` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1845` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:456` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1783` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1455` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:709` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:711` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1706` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:728` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:729` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:654` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2183` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2376` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:675` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2364` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2381` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2095` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2388` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2395` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:651` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:652` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1628` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1650` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1594` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1744` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:661` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1579` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1052` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2405` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:518` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1859` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1106` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:825` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:614` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:615` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:595` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1021` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1029` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1037` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:523` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1519` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:695` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1912` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1729` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1735` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1801` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:507` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:668` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1840` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:147` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1365` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1385` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1880` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1885` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:688` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1225` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1270` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1244` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:781` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:812` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:542` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:535` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:632` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:633` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:634` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:579` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:1001` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1733` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:5259` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:5264` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:5286` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:5247` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6468` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:5254` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:928` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:4257` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2775` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:4180` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:657` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:168` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:552` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:571` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:541` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:247` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:254` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2528` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:270` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:213` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:351` | record |  |
| `KdNoMon` | `kernel-wddm/src/dxgk.rs:2876` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:837` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:781` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:785` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:109` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:282` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:3923` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:475` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2849` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7767` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:6160` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:4268` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:4269` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:4270` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:4271` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:6039` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:6046` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:6190` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:4012` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6548` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4936` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4934` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4922` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4924` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4935` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4895` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4967` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4902` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1893` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1910` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3637` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:4239` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:4285` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2746` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7474` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2640` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:8024` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2864` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2760` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2374` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3781` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:5072` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7875` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3454` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3447` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3914` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3616` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5492` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2904` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:3085` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7940` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:3134` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3217` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3224` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3231` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3238` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:3149` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7730` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1860` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1863` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1864` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5754` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5801` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4603` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2224` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2252` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6410` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6399` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:6282` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7172` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7202` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:7127` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3793` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7627` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3528` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3598` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6613` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6643` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3832` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:5324` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:5325` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:5326` | record_u64x2 |  |
