# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 331
- Call sites resolved: 420
- Unresolved calls (parameter tags): 3
- Tags longer than 8 bytes: 68
- 8-byte-prefix collisions: 5
- Check violations: 0

## Long Tags (>8 bytes)

| Tag | Bytes | Sites |
|---|---|---|
| `AddDevice` | 9 | 1 |
| `AmpDspAll` | 9 | 1 |
| `AmpDspCli` | 9 | 1 |
| `AmpDspCon` | 9 | 1 |
| `AmpDspCore` | 10 | 1 |
| `AmpDspDev` | 9 | 1 |
| `AmpDspHds` | 9 | 1 |
| `AmpDspIns` | 9 | 1 |
| `AmpDspObj` | 9 | 1 |
| `AmpDspRoot` | 10 | 1 |
| `AmpDspSti` | 9 | 1 |
| `AmpDspSub` | 9 | 1 |
| `AmpDspSup` | 9 | 1 |
| `AmpFreeCli` | 10 | 1 |
| `AmpInitDn` | 9 | 2 |
| `AmpMsgBad` | 9 | 1 |
| `AmpOutAct` | 9 | 1 |
| `AmpOutCon` | 9 | 1 |
| `AmpOutDfp` | 9 | 1 |
| `AmpOutSor` | 9 | 1 |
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
| `AmpDspCo` | `AmpDspCon`, `AmpDspCore` |
| `AmpDspSu` | `AmpDspSub`, `AmpDspSup` |
| `AmpReady` | `AmpReady`, `AmpReady570` |
| `AmpResum` | `AmpResume`, `AmpResume2` |
| `StartBAR` | `StartBAR0`, `StartBAR1`, `StartBAR2` |

## All Call Sites

| Tag | Location | Kind | Doc comment above |
|---|---|---|---|
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1711` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:557` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:219` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:631` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:538` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:133` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:308` | record | // FWSEC-SB resets the GSP falcon, Booter Unload on SEC2 drops WPR2, then boot normally. |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:327` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:333` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:337` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:341` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:363` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:384` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:421` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:450` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:570` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:588` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:609` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:613` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:692` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1005` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1024` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1064` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1094` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1107` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1126` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1176` | record |  |
| `AmpChn0` | `kernel-wddm/src/gsp_session/ampere.rs:2388` | record |  |
| `AmpChn1` | `kernel-wddm/src/gsp_session/ampere.rs:2410` | record |  |
| `AmpDbg0` | `kernel-wddm/src/gsp_session/ampere.rs:923` | record | // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO. |
| `AmpDbg1` | `kernel-wddm/src/gsp_session/ampere.rs:930` | record |  |
| `AmpDbg2` | `kernel-wddm/src/gsp_session/ampere.rs:937` | record |  |
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2689` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2564` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2674` | record |  |
| `AmpDspCore` | `kernel-wddm/src/gsp_session/ampere.rs:2265` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2578` | record |  |
| `AmpDspDp` | `kernel-wddm/src/gsp_session/ampere.rs:2629` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2658` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2638` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2537` | record |  |
| `AmpDspMs` | `kernel-wddm/src/gsp_session/ampere.rs:2252` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2600` | record |  |
| `AmpDspPb` | `kernel-wddm/src/gsp_session/ampere.rs:2200` | record |  |
| `AmpDspPb` | `kernel-wddm/src/gsp_session/ampere.rs:2214` | record |  |
| `AmpDspRoot` | `kernel-wddm/src/gsp_session/ampere.rs:2231` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2549` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2589` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2649` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2508` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2518` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2492` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:636` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2707` | record |  |
| `AmpFwVer` | `kernel-wddm/src/gsp_session/ampere.rs:394` | record |  |
| `AmpGmcRx` | `kernel-wddm/src/gsp_session/ampere.rs:752` | record |  |
| `AmpGspA` | `kernel-wddm/src/gsp_session/ampere.rs:821` | record_u64x2 |  |
| `AmpIcd0` | `kernel-wddm/src/gsp_session/ampere.rs:947` | record_u64x2 |  |
| `AmpIcd1` | `kernel-wddm/src/gsp_session/ampere.rs:950` | record_u64x2 |  |
| `AmpIcd2` | `kernel-wddm/src/gsp_session/ampere.rs:953` | record_u64x2 |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:745` | record |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:1326` | record |  |
| `AmpLay1` | `kernel-wddm/src/gsp_session/ampere.rs:517` | record_u64x2 |  |
| `AmpLay2` | `kernel-wddm/src/gsp_session/ampere.rs:518` | record_u64x2 |  |
| `AmpLay3` | `kernel-wddm/src/gsp_session/ampere.rs:519` | record_u64x2 |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:718` | record |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:1237` | record |  |
| `AmpMsg` | `kernel-wddm/src/gsp_session/ampere.rs:1290` | record |  |
| `AmpMsgBad` | `kernel-wddm/src/gsp_session/ampere.rs:1269` | record |  |
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2451` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2439` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2429` | record |  |
| `AmpOutSor` | `kernel-wddm/src/gsp_session/ampere.rs:2463` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:661` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:1150` | record |  |
| `AmpPk0` | `kernel-wddm/src/gsp_session/ampere.rs:849` | record_u64x2 |  |
| `AmpPk1` | `kernel-wddm/src/gsp_session/ampere.rs:854` | record_u64x2 |  |
| `AmpPk2` | `kernel-wddm/src/gsp_session/ampere.rs:859` | record_u64x2 |  |
| `AmpPk3` | `kernel-wddm/src/gsp_session/ampere.rs:864` | record_u64x2 |  |
| `AmpPk4` | `kernel-wddm/src/gsp_session/ampere.rs:869` | record_u64x2 |  |
| `AmpPk5` | `kernel-wddm/src/gsp_session/ampere.rs:874` | record_u64x2 |  |
| `AmpR570L` | `kernel-wddm/src/gsp_session/ampere.rs:1130` | record_u64x2 |  |
| `AmpR570M` | `kernel-wddm/src/gsp_session/ampere.rs:1131` | record_u64x2 |  |
| `AmpR570Q` | `kernel-wddm/src/gsp_session/ampere.rs:1129` | record_u64x2 |  |
| `AmpReady` | `kernel-wddm/src/gsp_session/ampere.rs:801` | record |  |
| `AmpReady570` | `kernel-wddm/src/gsp_session/ampere.rs:1343` | record |  |
| `AmpRecRst` | `kernel-wddm/src/gsp_session/ampere.rs:312` | record |  |
| `AmpRecov` | `kernel-wddm/src/gsp_session/ampere.rs:320` | record |  |
| `AmpResume` | `kernel-wddm/src/gsp_session/ampere.rs:191` | record |  |
| `AmpResume2` | `kernel-wddm/src/gsp_session/ampere.rs:206` | record |  |
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:2887` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:248` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:256` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:816` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:737` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1318` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:236` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:2926` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:2933` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:2925` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:2924` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:2934` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:774` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:779` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1349` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:915` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2790` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2794` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2804` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2815` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2722` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2742` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2752` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2729` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2774` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2778` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2755` | record |  |
| `AmpWin0` | `kernel-wddm/src/gsp_session/ampere.rs:2340` | record |  |
| `AmpWin1` | `kernel-wddm/src/gsp_session/ampere.rs:2358` | record |  |
| `AmpWinAl` | `kernel-wddm/src/gsp_session/ampere.rs:2328` | record |  |
| `AmpWinPb` | `kernel-wddm/src/gsp_session/ampere.rs:2298` | record |  |
| `AmpWinPb` | `kernel-wddm/src/gsp_session/ampere.rs:2312` | record |  |
| `AmpWinSt` | `kernel-wddm/src/gsp_session/ampere.rs:2371` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:826` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1658` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2058` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:4800` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:1918` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2202` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2288` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:2606` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:5972` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:3569` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:4567` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:3327` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:3820` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:5102` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:2644` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:2686` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:4932` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:3250` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:3251` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:3252` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:3355` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:4497` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:3299` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:3785` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:5159` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:3636` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:2706` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:3715` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:3716` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:3717` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:3718` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:2726` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:2753` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:2762` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:3686` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:4822` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:4582` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:5493` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1642` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2506` | record |  |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:1858` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1592` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1596` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1619` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1635` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1664` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1675` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1695` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1703` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1535` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1543` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1487` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1509` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2106` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2113` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2115` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2615` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:1866` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:1894` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:1954` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2015` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2023` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1749` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1753` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1760` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1765` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1774` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1782` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1796` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2080` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2087` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2089` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1520` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:72` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:76` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:80` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:84` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:87` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:95` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2151` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:1989` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:1997` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2061` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2063` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1713` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1861` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:272` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:337` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:381` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:179` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:1929` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:1993` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:1949` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:237` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:1923` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:3475` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:5200` | record |  |
| `FrtsDmaA` | `kernel-wddm/src/ga10x_frts.rs:188` | record_u64x2 |  |
| `FrtsDmaB` | `kernel-wddm/src/ga10x_frts.rs:193` | record_u64x2 |  |
| `FrtsDmaC` | `kernel-wddm/src/ga10x_frts.rs:198` | record_u64x2 |  |
| `FrtsOff` | `kernel-wddm/src/ga10x_frts.rs:172` | record_u64x2 |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:43` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:50` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:67` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:75` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:80` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:86` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:90` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:102` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:112` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:115` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:134` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:137` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:141` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:144` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:150` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:168` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:181` | record |  |
| `FrtsPrb` | `kernel-wddm/src/ga10x_frts.rs:183` | record |  |
| `FrtsRaw1` | `kernel-wddm/src/ga10x_frts.rs:155` | record_u64x2 | // Raw layout inputs (diagnostic): usable FB MiB, display fuse, VGA workspace reg, MMU lock lo/hi. |
| `FrtsRaw2` | `kernel-wddm/src/ga10x_frts.rs:160` | record_u64x2 |  |
| `FspWait` | `kernel-wddm/src/dxgk.rs:1909` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1757` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:590` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:597` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:558` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:638` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:779` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:396` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1627` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1302` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:626` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:628` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1550` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:641` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:642` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:573` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2065` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2222` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:594` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2210` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2227` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:1989` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2234` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2241` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:570` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:571` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1473` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1495` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1439` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1588` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:580` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1424` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:935` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2251` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:452` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1703` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:985` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:732` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:542` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:543` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:527` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:906` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:913` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:920` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:457` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1364` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:614` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1756` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1573` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1579` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1645` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:441` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:587` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1684` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:130` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1215` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1235` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1724` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1729` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:607` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1093` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1134` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1111` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:690` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:719` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:476` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:469` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:554` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:555` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:556` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:513` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:887` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1663` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:265` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1455` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1549` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1590` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:4017` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:4022` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:4042` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:4005` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1651` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:5009` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1637` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1754` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:4012` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1112` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1898` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1417` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1277` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1315` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:3244` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2409` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:3174` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:517` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:163` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:463` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:479` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:453` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:233` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:240` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2204` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:255` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:178` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:306` | record |  |
| `KdNoMon` | `kernel-wddm/src/dxgk.rs:2495` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:669` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:626` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:107` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:245` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:2933` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:400` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2469` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:102` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:89` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:5910` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:438` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:4761` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:3254` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:3255` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:3256` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:3257` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:4649` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:4656` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:4789` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:3017` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:5081` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:3764` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:3762` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:3751` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:3753` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:3763` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:3726` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:3733` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1802` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1818` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:3270` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2381` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:6107` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2484` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2395` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2134` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:2804` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:3850` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:6004` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:2924` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:2707` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:4213` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2519` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:2545` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:6062` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:2571` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:2586` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1771` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1774` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1775` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:4440` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:4482` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:3528` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2100` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:4954` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:4943` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:4832` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:5549` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:2816` | record |  |
| `UpdMonLI` | `kernel-wddm/src/dxgk.rs:6155` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:101` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:111` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:171` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:5823` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:5145` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:2847` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:4077` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:4078` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:4079` | record_u64x2 |  |
