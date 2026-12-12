# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 342
- Call sites resolved: 442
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
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2790` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2651` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2775` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2665` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2753` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2733` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2629` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2815` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2687` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2636` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2676` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2744` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2560` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2570` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2544` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:770` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2839` | record |  |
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
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2513` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2485` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2475` | record |  |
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
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3026` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:381` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:951` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:872` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1492` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:361` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3065` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3072` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3064` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3063` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3073` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:909` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:914` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1523` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1051` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2924` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2928` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2938` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2949` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2854` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2874` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2884` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2861` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2907` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2911` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2887` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:961` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2144` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:5846` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2481` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2573` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3127` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7430` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4305` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5577` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4004` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:4665` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6231` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3217` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3261` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6033` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:3920` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:3921` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:3922` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4035` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5461` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:3972` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4625` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6302` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4405` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3302` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4539` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4540` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4541` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4542` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3334` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3380` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3389` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4501` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:5869` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5593` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:6694` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:683` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1685` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2842` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2718` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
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
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2387` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2389` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2701` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2722` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2726` | record |  |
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
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2427` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2615` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2169` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2177` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2241` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2243` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1887` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1924` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:690` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:697` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3113` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:1997` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2069` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2020` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:1989` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4182` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6378` | record |  |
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
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2595` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2882` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2947` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1813` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:429` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1740` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1412` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:682` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:684` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1663` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:701` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:702` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:627` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2151` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2333` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:648` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2321` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2338` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2063` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2345` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2352` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:624` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:625` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1585` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1607` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1551` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1701` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:634` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1536` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1009` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2362` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:491` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1816` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1063` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:798` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:587` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:588` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:568` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:978` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:986` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:994` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:496` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1476` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:668` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1869` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1686` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1692` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1758` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:480` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:641` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1797` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:147` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1322` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1342` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1837` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1842` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:661` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1182` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1227` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1201` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:754` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:785` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:515` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:508` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:605` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:606` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:607` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:552` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:958` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:4904` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:4909` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:4931` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:4892` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6113` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:4899` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:676` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:3913` | record |  |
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
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7361` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:5805` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:3924` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:3925` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:3926` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:3927` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:5684` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:5691` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:5835` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:3668` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6193` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4592` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4590` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4578` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4580` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4591` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4551` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4616` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4558` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1861` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1878` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3324` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:3895` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:3941` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2700` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7073` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2595` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:7579` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2818` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2714` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2334` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3437` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:4721` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7469` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3202` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3195` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3570` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3303` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5137` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2858` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:2926` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7534` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:2964` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3047` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3054` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3061` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3068` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:2979` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7327` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1828` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1831` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1832` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5399` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5446` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4259` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2192` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2220` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6055` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6044` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:5927` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6784` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6805` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:6755` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3449` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7224` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3245` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3285` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6258` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6288` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3488` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:4969` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:4970` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:4971` | record_u64x2 |  |
