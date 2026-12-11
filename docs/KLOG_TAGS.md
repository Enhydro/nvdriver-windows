# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 338
- Call sites resolved: 437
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
| `KdPresBad` | 9 | 1 |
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
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1763` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:558` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:212` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:635` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:533` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:258` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:435` | record | // FWSEC-SB resets the GSP falcon, Booter Unload on SEC2 drops WPR2, then boot normally. |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:454` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:461` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:466` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:471` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:493` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:514` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:551` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:581` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:702` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:721` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:743` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:747` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:826` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1155` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1174` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1217` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1254` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1271` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1292` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1342` | record |  |
| `AmpDbg0` | `kernel-wddm/src/gsp_session/ampere.rs:1059` | record | // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO. |
| `AmpDbg1` | `kernel-wddm/src/gsp_session/ampere.rs:1066` | record |  |
| `AmpDbg2` | `kernel-wddm/src/gsp_session/ampere.rs:1073` | record |  |
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2797` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2658` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2782` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2672` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2760` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2740` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2636` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2822` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2694` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2643` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2683` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2751` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2567` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2577` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2551` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:770` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2846` | record |  |
| `AmpFwVer` | `kernel-wddm/src/gsp_session/ampere.rs:524` | record |  |
| `AmpGmcRx` | `kernel-wddm/src/gsp_session/ampere.rs:887` | record |  |
| `AmpGspA` | `kernel-wddm/src/gsp_session/ampere.rs:956` | record_u64x2 |  |
| `AmpIcd0` | `kernel-wddm/src/gsp_session/ampere.rs:1083` | record_u64x2 |  |
| `AmpIcd1` | `kernel-wddm/src/gsp_session/ampere.rs:1086` | record_u64x2 |  |
| `AmpIcd2` | `kernel-wddm/src/gsp_session/ampere.rs:1089` | record_u64x2 |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:880` | record |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:1500` | record |  |
| `AmpLay1` | `kernel-wddm/src/gsp_session/ampere.rs:648` | record_u64x2 |  |
| `AmpLay2` | `kernel-wddm/src/gsp_session/ampere.rs:649` | record_u64x2 |  |
| `AmpLay3` | `kernel-wddm/src/gsp_session/ampere.rs:650` | record_u64x2 |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:853` | record |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:1406` | record |  |
| `AmpMsg` | `kernel-wddm/src/gsp_session/ampere.rs:1464` | record |  |
| `AmpMsgBad` | `kernel-wddm/src/gsp_session/ampere.rs:1441` | record |  |
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2520` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2492` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2482` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:795` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:1316` | record |  |
| `AmpPk0` | `kernel-wddm/src/gsp_session/ampere.rs:985` | record_u64x2 |  |
| `AmpPk1` | `kernel-wddm/src/gsp_session/ampere.rs:990` | record_u64x2 |  |
| `AmpPk2` | `kernel-wddm/src/gsp_session/ampere.rs:995` | record_u64x2 |  |
| `AmpPk3` | `kernel-wddm/src/gsp_session/ampere.rs:1000` | record_u64x2 |  |
| `AmpPk4` | `kernel-wddm/src/gsp_session/ampere.rs:1005` | record_u64x2 |  |
| `AmpPk5` | `kernel-wddm/src/gsp_session/ampere.rs:1010` | record_u64x2 |  |
| `AmpR570L` | `kernel-wddm/src/gsp_session/ampere.rs:1296` | record_u64x2 |  |
| `AmpR570M` | `kernel-wddm/src/gsp_session/ampere.rs:1297` | record_u64x2 |  |
| `AmpR570Q` | `kernel-wddm/src/gsp_session/ampere.rs:1295` | record_u64x2 |  |
| `AmpReady` | `kernel-wddm/src/gsp_session/ampere.rs:936` | record |  |
| `AmpReady570` | `kernel-wddm/src/gsp_session/ampere.rs:1517` | record |  |
| `AmpRecRst` | `kernel-wddm/src/gsp_session/ampere.rs:439` | record |  |
| `AmpRecov` | `kernel-wddm/src/gsp_session/ampere.rs:447` | record |  |
| `AmpResume` | `kernel-wddm/src/gsp_session/ampere.rs:316` | record |  |
| `AmpResume2` | `kernel-wddm/src/gsp_session/ampere.rs:331` | record |  |
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3033` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:381` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:951` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:872` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1492` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:361` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3072` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3079` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3071` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3070` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3080` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:909` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:914` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1523` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1051` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2931` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2935` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2945` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2956` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2861` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2881` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2891` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2868` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2914` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2918` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2894` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:961` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2144` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:5845` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2481` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2573` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3127` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7429` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4304` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5576` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4003` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:4664` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6230` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3217` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3261` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6032` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:3919` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:3920` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:3921` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4034` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5460` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:3971` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4624` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6301` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4404` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3302` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4538` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4539` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4540` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4541` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3334` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3380` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3389` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4500` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:5868` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5592` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:6693` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1685` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2842` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2725` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:2038` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1766` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1770` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1793` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1809` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1838` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1849` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1869` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1877` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1709` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1717` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1661` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1683` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2310` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2317` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2319` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2369` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2380` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2388` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2390` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2708` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2729` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2733` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2046` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2074` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:2134` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2195` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2203` | record |  |
| `EvoIdx` | `kernel-wddm/src/gsp_session/ampere.rs:2270` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1923` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1927` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1934` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1939` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1949` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1957` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1971` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2263` | record | // SOR index gets its own record instead of the high half of `EvoOr` c. |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2291` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2293` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1694` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:166` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:193` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:197` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:201` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:206` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:209` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:218` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2434` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2622` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2169` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2177` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2241` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2243` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1887` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1924` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3113` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:367` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:414` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:1997` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2069` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2020` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:1989` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4181` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6377` | record |  |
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
| `FspWait` | `kernel-wddm/src/dxgk.rs:1975` | record |  |
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2602` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2882` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2947` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1813` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:428` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1739` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1411` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:681` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:683` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1662` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:700` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:701` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:626` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2151` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2344` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:647` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2332` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2349` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2063` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2356` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2363` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:623` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:624` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1584` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1606` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1550` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1700` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:633` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1535` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1008` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2373` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:490` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1815` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1062` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:797` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:586` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:587` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:567` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:977` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:985` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:993` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:495` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1475` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:667` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1868` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1685` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1691` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1757` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:479` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:640` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1796` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:146` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1321` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1341` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1836` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1841` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:660` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1181` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1226` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1200` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:753` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:784` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:514` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:507` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:604` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:605` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:606` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:551` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:957` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:4903` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:4908` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:4930` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:4891` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6112` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:4898` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:3912` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2729` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:3836` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:657` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:168` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:552` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:571` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:541` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:247` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:254` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2483` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:270` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:213` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:351` | record |  |
| `KdNoMon` | `kernel-wddm/src/dxgk.rs:2830` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:829` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:777` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:109` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:282` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:3579` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:475` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2803` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7360` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:479` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:5804` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:3923` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:3924` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:3925` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:3926` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:5683` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:5690` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:5834` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:3668` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6192` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4591` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4589` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4577` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4579` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4590` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4550` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4615` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4557` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1861` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1878` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3324` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:3940` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2700` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7072` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2595` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:7578` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2818` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2714` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2334` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3437` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:4720` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7468` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3202` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3195` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3570` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3303` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5136` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2858` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:2926` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7533` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:2964` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3047` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3054` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3061` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3068` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:2979` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7326` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1828` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1831` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1832` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5398` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5445` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4258` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2192` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2220` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6054` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6043` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:5926` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6783` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6804` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:6754` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3449` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7223` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3245` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3285` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6257` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6287` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3488` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:4968` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:4969` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:4970` | record_u64x2 |  |
