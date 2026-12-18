# klog Tag Dictionary

Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` static mechanical audit. klog.rs record/record_u64x2/record_str take tag: &[u8] and write the whole slice; no 8-byte limit or truncation exists in the writer or readback paths, so >8-byte tags and 8-byte-prefix collisions are warnings unless --strict-length is given.

- Unique tags: 346
- Call sites resolved: 450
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
| `AddDevice` | `kernel-wddm/src/dxgk/init.rs:492` | record |  |
| `AdmBad` | `kernel-wddm/src/admin.rs:469` | record |  |
| `AdmBig` | `kernel-wddm/src/admin.rs:593` | record |  |
| `AdmErr` | `kernel-wddm/src/admin.rs:546` | record |  |
| `AdmUn` | `kernel-wddm/src/admin.rs:444` | record |  |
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
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1856` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk/lifecycle.rs:408` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk/paging.rs:382` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2289` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk/adapter_info.rs:69` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk/adapter_info.rs:169` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:724` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk/allocation.rs:1090` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk/allocation.rs:457` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk/allocation.rs:926` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk/allocation.rs:61` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk/allocation.rs:686` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk/interrupt.rs:156` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk/vidpn.rs:379` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk/vidpn.rs:454` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk/scheduling.rs:743` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk/adapter_info.rs:767` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk/adapter_info.rs:768` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk/adapter_info.rs:769` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk/allocation.rs:142` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk/allocation.rs:810` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk/allocation.rs:29` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk/allocation.rs:646` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk/escape.rs:59` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk/allocation.rs:571` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk/power_log.rs:41` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:1042` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:1043` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:1044` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:1045` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk/scheduling.rs:47` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:814` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:823` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk/scheduling.rs:87` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk/scheduling.rs:579` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk/allocation.rs:944` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk/escape.rs:468` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:1053` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk/init.rs:400` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk/vidpn.rs:138` | record |  |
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
| `FbSize` | `kernel-wddm/src/dxgk/lifecycle.rs:188` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:1060` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:1067` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk/vidpn.rs:316` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk/lifecycle.rs:261` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk/lifecycle.rs:333` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk/lifecycle.rs:284` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk/lifecycle.rs:253` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk/allocation.rs:329` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk/escape.rs:142` | record |  |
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
| `FspWait` | `kernel-wddm/src/dxgk/lifecycle.rs:239` | record |  |
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2683` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:383` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:577` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk/lifecycle.rs:77` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:786` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:793` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:776` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:807` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:853` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:1000` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:506` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1837` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1509` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:759` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:761` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1760` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:778` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:779` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:704` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk/lifecycle.rs:415` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2430` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:725` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2418` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2435` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk/lifecycle.rs:327` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2442` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2449` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:701` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:702` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1682` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1704` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1648` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1798` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:711` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1633` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1106` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2459` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:568` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1913` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1160` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:875` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:664` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:665` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:645` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1075` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1083` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1091` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:573` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1573` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:745` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1966` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1783` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1789` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1855` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:557` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:718` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1894` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:150` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1419` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1439` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1934` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1939` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:738` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1279` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1324` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1298` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:831` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:862` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:592` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:585` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:682` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:683` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:684` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:629` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:1055` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/init.rs:424` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:279` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1647` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1741` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1784` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk/scheduling.rs:219` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk/scheduling.rs:224` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk/scheduling.rs:246` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk/scheduling.rs:207` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1849` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk/scheduling.rs:823` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1831` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1957` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk/scheduling.rs:214` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1390` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:2263` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1609` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:2101` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:2139` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:1046` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk/adapter_info.rs:760` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk/vidpn.rs:32` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk/adapter_info.rs:675` | record |  |
| `KdCommit` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:864` | record |  |
| `KdCtlInt` | `kernel-wddm/src/dxgk/kmdod.rs:165` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:759` | record |  |
| `KdEnRet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:778` | record |  |
| `KdEnum` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:748` | record |  |
| `KdFn1` | `kernel-wddm/src/dxgk/kmdod.rs:244` | record |  |
| `KdFn2` | `kernel-wddm/src/dxgk/kmdod.rs:251` | record |  |
| `KdHpd` | `kernel-wddm/src/dxgk/adapter_info.rs:71` | record |  |
| `KdHpdFs` | `kernel-wddm/src/dxgk/display_hooks.rs:158` | record |  |
| `KdInit` | `kernel-wddm/src/dxgk/kmdod.rs:267` | record |  |
| `KdIsSup` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:218` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:327` | record |  |
| `KdMonMd` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:555` | record |  |
| `KdNoCol` | `kernel-wddm/src/dxgk/display.rs:300` | record | // observable on the counter). |
| `KdNoGam` | `kernel-wddm/src/dxgk/display.rs:265` | record | // Windows host by WI-8P; the fail-closed refusal below stands until then. |
| `KdNoMon` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:557` | record |  |
| `KdPres` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:1044` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:988` | record |  |
| `KdPresBad` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:992` | record |  |
| `KdQai` | `kernel-wddm/src/dxgk/kmdod.rs:111` | record |  |
| `KdRecFn` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:287` | record |  |
| `KdSegGeo` | `kernel-wddm/src/dxgk/adapter_info.rs:379` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:682` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk/vidpn.rs:106` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk/adapter_info.rs:900` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk/paging.rs:341` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk/adapter_info.rs:771` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk/adapter_info.rs:772` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk/adapter_info.rs:773` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk/adapter_info.rs:774` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk/paging.rs:220` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk/paging.rs:227` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk/paging.rs:371` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk/adapter_info.rs:468` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk/scheduling.rs:856` | record |  |
| `Preempt` | `kernel-wddm/src/dxgk/scheduling.rs:868` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:1095` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:1093` | record | // Entry 0 too (P1-9): records entry 0 so the CDD Blt destination VA can be matched against entries 0 and 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:1081` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:1083` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:1094` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:1054` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk/scheduling.rs:120` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:1061` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk/lifecycle.rs:125` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk/lifecycle.rs:142` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk/power_log.rs:61` | record |  |
| `QAI` | `kernel-wddm/src/dxgk/adapter_info.rs:742` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk/adapter_info.rs:788` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk/adapter_info.rs:249` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:1472` | record |  |
| `QcfFlip` | `kernel-wddm/src/vblank_chain.rs:1642` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk/adapter_info.rs:191` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk/display.rs:369` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk/vidpn.rs:121` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk/vidpn.rs:17` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk/lifecycle.rs:633` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:896` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:905` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk/paging.rs:49` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:1494` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk/vidpn.rs:364` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk/vidpn.rs:357` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk/adapter_info.rs:370` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk/power_log.rs:42` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk/paging.rs:86` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:333` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:545` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk/display.rs:240` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk/vidpn.rs:154` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk/vidpn.rs:237` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk/vidpn.rs:244` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk/vidpn.rs:251` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk/vidpn.rs:258` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk/vidpn.rs:169` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk/lifecycle.rs:880` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk/lifecycle.rs:92` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk/lifecycle.rs:95` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk/lifecycle.rs:96` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk/allocation.rs:748` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk/allocation.rs:795` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk/allocation.rs:411` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk/lifecycle.rs:464` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk/lifecycle.rs:494` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk/scheduling.rs:765` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk/scheduling.rs:754` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk/scheduling.rs:637` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:1244` | record | // adapter lock (klog takes its own lock). |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:1307` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:1240` | record |  |
| `Unload` | `kernel-wddm/src/dxgk/init.rs:497` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk/adapter_info.rs:862` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk/interrupt.rs:183` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk/vidpn.rs:438` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk/vidpn.rs:508` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk/escape.rs:43` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk/adapter_info.rs:288` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk/scheduling.rs:284` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk/scheduling.rs:285` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk/scheduling.rs:286` | record_u64x2 |  |
