# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 345
- Call sites resolved: 449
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
| `AddDevice` | `kernel-wddm/src/dxgk.rs:1823` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:576` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:211` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:653` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:551` | record |  |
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
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2888` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2749` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2873` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2763` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2851` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2831` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2727` | record | // with an RM failure status in the 8-digit klog rendering. |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2921` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2785` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2734` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2774` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2842` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2648` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2658` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2613` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:765` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2945` | record |  |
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
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2582` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2554` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2544` | record |  |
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
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3132` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:365` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:950` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:871` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1495` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:353` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3171` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3178` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3170` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3169` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3179` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:908` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:913` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1526` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1050` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3030` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3034` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3044` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:3055` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2960` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2980` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2990` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2967` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:3013` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:3017` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2993` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:960` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2213` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:6458` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2573` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2673` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3468` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:8267` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4832` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:6189` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4531` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:5260` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6868` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3563` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3638` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6645` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:4447` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:4448` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:4449` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4562` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:6073` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:4499` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:5220` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6941` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4932` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk/power_log.rs:41` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:5066` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:5067` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:5068` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:5069` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3773` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3825` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3834` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:5028` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:6481` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:6205` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:7350` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:983` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1731` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2888` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2816` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:2083` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1811` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1815` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1838` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1854` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1883` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1894` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1914` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1922` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1754` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1762` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1706` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1728` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2355` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2362` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2364` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2414` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2425` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2432` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2434` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2799` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2820` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2824` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2091` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2119` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:2179` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2240` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2248` | record |  |
| `EvoIdx` | `kernel-wddm/src/gsp_session/ampere.rs:2315` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1968` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1972` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1979` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1984` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1994` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:2002` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:2016` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2308` | record | // SOR index gets its own record instead of the high half of `EvoOr` c. |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2336` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2338` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1739` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:158` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:185` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:189` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:193` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:198` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:201` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:210` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2496` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2710` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2214` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2222` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2286` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2288` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1932` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1993` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:990` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:997` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3317` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2066` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2138` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2089` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:2058` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4709` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:7024` | record |  |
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
| `FspWait` | `kernel-wddm/src/dxgk.rs:2044` | record |  |
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2683` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2954` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:3138` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1882` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:499` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1830` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1502` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:752` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:754` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1753` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:771` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:772` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:697` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2220` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2423` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:718` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2411` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2428` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2132` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2435` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2442` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:694` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:695` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1675` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1697` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1641` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1791` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:704` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1626` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1099` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2452` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:561` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1906` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1153` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:868` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:657` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:658` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:638` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1068` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1076` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1084` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:566` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1566` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:738` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1959` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1776` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1782` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1848` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:550` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:711` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1887` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:150` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1412` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1432` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1927` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1932` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:731` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1272` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1317` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1291` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:824` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:855` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:585` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:578` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:675` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:676` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:677` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:622` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:1048` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1755` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:278` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:5513` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:5518` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:5540` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:5501` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6725` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:5508` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:976` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:4440` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2782` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:4355` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:863` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:164` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:758` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:777` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:747` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:243` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:250` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk.rs:2575` | record |  |
| `KdHpdFs` | `kernel-wddm/src/dxgk/display_hooks.rs:158` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:266` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:218` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:327` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:554` | record |  |
| `KdNoCol` | `kernel-wddm/src/dxgk.rs:8428` | record | // observable on the counter). |
| `KdNoGam` | `kernel-wddm/src/dxgk.rs:8393` | record | // Windows host by WI-8P; the fail-closed refusal below stands until then. |
| `KdNoMon` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:556` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:1043` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:987` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:991` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:110` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:287` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:4059` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:681` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2856` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:8198` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:6417` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:4451` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:4452` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:4453` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:4454` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:6296` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:6303` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:6447` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:4148` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6799` | record |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6811` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:5119` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:5117` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:5105` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:5107` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:5118` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:5078` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:5211` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:5085` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1930` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1947` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk/power_log.rs:61` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:4422` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:4468` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2753` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7905` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2695` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:8497` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2871` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2767` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2419` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3907` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3916` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:5316` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:8306` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3548` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3541` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:4050` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk/power_log.rs:42` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5749` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2904` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:3106` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:8371` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:3155` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3238` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3245` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3252` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3259` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:3170` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:8161` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1897` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1900` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1901` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:6011` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:6058` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4786` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2267` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2297` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6667` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6656` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:6539` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7509` | record | // adapter lock (klog takes its own lock). |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7561` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:7505` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3929` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:8058` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3622` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3692` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6895` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6925` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3968` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:5578` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:5579` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:5580` | record_u64x2 |  |
