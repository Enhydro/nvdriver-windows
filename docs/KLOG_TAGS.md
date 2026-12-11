# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 347
- Call sites resolved: 441
- Unresolved calls (parameter tags): 3
- Tags longer than 8 bytes: 67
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
| `AmpDspIns` | 9 | 2 |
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
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1763` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:558` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:212` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:635` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:533` | record |  |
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
| `AmpChn0` | `kernel-wddm/src/gsp_session/ampere.rs:2404` | record |  |
| `AmpChn1` | `kernel-wddm/src/gsp_session/ampere.rs:2426` | record |  |
| `AmpDbg0` | `kernel-wddm/src/gsp_session/ampere.rs:923` | record | // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO. |
| `AmpDbg1` | `kernel-wddm/src/gsp_session/ampere.rs:930` | record |  |
| `AmpDbg2` | `kernel-wddm/src/gsp_session/ampere.rs:937` | record |  |
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2700` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2577` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2685` | record |  |
| `AmpDspCore` | `kernel-wddm/src/gsp_session/ampere.rs:2281` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2591` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2663` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2643` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2555` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2725` | record |  |
| `AmpDspMs` | `kernel-wddm/src/gsp_session/ampere.rs:2268` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2613` | record |  |
| `AmpDspPb` | `kernel-wddm/src/gsp_session/ampere.rs:2216` | record |  |
| `AmpDspPb` | `kernel-wddm/src/gsp_session/ampere.rs:2230` | record |  |
| `AmpDspRoot` | `kernel-wddm/src/gsp_session/ampere.rs:2247` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2562` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2602` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2654` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2531` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2541` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2515` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:636` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2749` | record |  |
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
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2484` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2456` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2446` | record |  |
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
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:2929` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:248` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:256` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:816` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:737` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1318` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:236` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:2968` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:2975` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:2967` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:2966` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:2976` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:774` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:779` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1349` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:915` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2832` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2836` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2846` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2857` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2764` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2784` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2794` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2771` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2816` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2820` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2797` | record |  |
| `AmpWin0` | `kernel-wddm/src/gsp_session/ampere.rs:2356` | record |  |
| `AmpWin1` | `kernel-wddm/src/gsp_session/ampere.rs:2374` | record |  |
| `AmpWinAl` | `kernel-wddm/src/gsp_session/ampere.rs:2344` | record |  |
| `AmpWinPb` | `kernel-wddm/src/gsp_session/ampere.rs:2314` | record |  |
| `AmpWinPb` | `kernel-wddm/src/gsp_session/ampere.rs:2328` | record |  |
| `AmpWinSt` | `kernel-wddm/src/gsp_session/ampere.rs:2387` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:826` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2143` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:5571` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2458` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2544` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3046` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7106` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4144` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5302` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:3857` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:4443` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:5956` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3132` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3171` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:5758` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:3780` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:3781` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:3782` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:3885` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5186` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:3829` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4408` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6027` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4236` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3210` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4327` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4328` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4329` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4330` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3240` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3284` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3293` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4298` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:5594` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5318` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:6419` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1685` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2791` | record |  |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:1863` | record |  |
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
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2122` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2129` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2131` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2627` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:1871` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:1899` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:1959` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2020` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2028` | record |  |
| `EvoIdx` | `kernel-wddm/src/gsp_session/ampere.rs:2095` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1749` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1753` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1760` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1765` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1774` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1782` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1796` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2088` | record | // SOR index gets its own record instead of the high half of `EvoOr` c. |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2103` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2105` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1520` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:72` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:76` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:80` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:84` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:87` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:95` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2167` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:1994` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2002` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2066` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2068` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1713` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1924` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3032` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:367` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:414` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:1997` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2069` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2020` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:1989` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4024` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6103` | record |  |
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
| `GateKick` | `kernel-wddm/src/dxgk.rs:2827` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2889` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1813` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:417` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1657` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1332` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:652` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:654` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1580` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:667` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:668` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:599` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2150` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2260` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:620` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2248` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2265` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2063` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2272` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2279` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:596` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:597` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1503` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1525` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1469` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1618` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:606` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1454` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:965` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2289` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:478` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1733` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1015` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:762` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:568` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:569` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:553` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:936` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:943` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:950` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:483` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1394` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:640` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1786` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1603` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1609` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1675` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:467` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:613` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1714` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:142` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1245` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1265` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1754` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1759` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:633` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1123` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1164` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1141` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:718` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:749` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:502` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:495` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:580` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:581` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:582` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:539` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:917` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:4662` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:4667` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:4687` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:4650` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:5838` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:4657` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:3774` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2694` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:3704` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:657` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:168` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:552` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:571` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:541` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:247` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:254` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2460` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:270` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:213` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:351` | record |  |
| `KdNoMon` | `kernel-wddm/src/dxgk.rs:2780` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:829` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:777` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:109` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:282` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:3464` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:475` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2754` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7037` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:479` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:5530` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:3784` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:3785` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:3786` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:3787` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:5409` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:5416` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:5560` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:3547` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:5918` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4376` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4374` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4363` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4365` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4375` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4338` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4399` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4345` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1861` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1878` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3230` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:3800` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2666` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:6796` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2566` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:7255` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2769` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2680` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2325` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3335` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:4495` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7145` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3117` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3110` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3455` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3211` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:4875` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2804` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:2869` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7210` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:2904` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:2987` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:2994` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3001` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3008` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:2919` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7003` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1828` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1831` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1832` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5124` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5171` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4098` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2190` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2216` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:5780` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:5769` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:5652` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6509` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:6530` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:6480` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3347` | record |  |
| `UpdMonLI` | `kernel-wddm/src/dxgk.rs:7306` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:6900` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3157` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3193` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:5983` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6013` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3378` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:4722` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:4723` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:4724` | record_u64x2 |  |
