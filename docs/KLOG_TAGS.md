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
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:428` | record | // FWSEC-SB resets the GSP falcon, Booter Unload on SEC2 drops WPR2, then boot normally. |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:447` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:454` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:459` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:464` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:486` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:507` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:544` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:574` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:695` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:714` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:736` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:740` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:819` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1152` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1171` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1214` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1251` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1268` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1289` | record |  |
| `AmpBoot` | `kernel-wddm/src/gsp_session/ampere.rs:1339` | record |  |
| `AmpDbg0` | `kernel-wddm/src/gsp_session/ampere.rs:1056` | record | // Bootrom return code, RISCV_RPC, PRIV_ERR_{STAT,INFO,ADDR}, HUB_ERR_STAT, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO. |
| `AmpDbg1` | `kernel-wddm/src/gsp_session/ampere.rs:1063` | record |  |
| `AmpDbg2` | `kernel-wddm/src/gsp_session/ampere.rs:1070` | record |  |
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2824` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2685` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2809` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2699` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2787` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2767` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2663` | record | // with an RM failure status in the 8-digit klog rendering. |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2858` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2721` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2670` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2710` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2778` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2584` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2594` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2568` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:763` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2882` | record |  |
| `AmpFwVer` | `kernel-wddm/src/gsp_session/ampere.rs:517` | record |  |
| `AmpGmcRx` | `kernel-wddm/src/gsp_session/ampere.rs:884` | record |  |
| `AmpGspA` | `kernel-wddm/src/gsp_session/ampere.rs:953` | record_u64x2 |  |
| `AmpIcd0` | `kernel-wddm/src/gsp_session/ampere.rs:1080` | record_u64x2 |  |
| `AmpIcd1` | `kernel-wddm/src/gsp_session/ampere.rs:1083` | record_u64x2 |  |
| `AmpIcd2` | `kernel-wddm/src/gsp_session/ampere.rs:1086` | record_u64x2 |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:877` | record |  |
| `AmpInitDn` | `kernel-wddm/src/gsp_session/ampere.rs:1501` | record |  |
| `AmpLay1` | `kernel-wddm/src/gsp_session/ampere.rs:641` | record_u64x2 |  |
| `AmpLay2` | `kernel-wddm/src/gsp_session/ampere.rs:642` | record_u64x2 |  |
| `AmpLay3` | `kernel-wddm/src/gsp_session/ampere.rs:643` | record_u64x2 |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:850` | record |  |
| `AmpLogUp` | `kernel-wddm/src/gsp_session/ampere.rs:1407` | record |  |
| `AmpMsg` | `kernel-wddm/src/gsp_session/ampere.rs:1465` | record |  |
| `AmpMsgBad` | `kernel-wddm/src/gsp_session/ampere.rs:1442` | record |  |
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2537` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2509` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2499` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:788` | record |  |
| `AmpPcfg` | `kernel-wddm/src/gsp_session/ampere.rs:1313` | record |  |
| `AmpPk0` | `kernel-wddm/src/gsp_session/ampere.rs:982` | record_u64x2 |  |
| `AmpPk1` | `kernel-wddm/src/gsp_session/ampere.rs:987` | record_u64x2 |  |
| `AmpPk2` | `kernel-wddm/src/gsp_session/ampere.rs:992` | record_u64x2 |  |
| `AmpPk3` | `kernel-wddm/src/gsp_session/ampere.rs:997` | record_u64x2 |  |
| `AmpPk4` | `kernel-wddm/src/gsp_session/ampere.rs:1002` | record_u64x2 |  |
| `AmpPk5` | `kernel-wddm/src/gsp_session/ampere.rs:1007` | record_u64x2 |  |
| `AmpR570L` | `kernel-wddm/src/gsp_session/ampere.rs:1293` | record_u64x2 |  |
| `AmpR570M` | `kernel-wddm/src/gsp_session/ampere.rs:1294` | record_u64x2 |  |
| `AmpR570Q` | `kernel-wddm/src/gsp_session/ampere.rs:1292` | record_u64x2 |  |
| `AmpReady` | `kernel-wddm/src/gsp_session/ampere.rs:933` | record |  |
| `AmpReady570` | `kernel-wddm/src/gsp_session/ampere.rs:1518` | record |  |
| `AmpRecRst` | `kernel-wddm/src/gsp_session/ampere.rs:432` | record |  |
| `AmpRecov` | `kernel-wddm/src/gsp_session/ampere.rs:440` | record |  |
| `AmpResume` | `kernel-wddm/src/gsp_session/ampere.rs:308` | record |  |
| `AmpResume2` | `kernel-wddm/src/gsp_session/ampere.rs:323` | record |  |
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3069` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:365` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:948` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:869` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1493` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:353` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3108` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3115` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3107` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3106` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3116` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:906` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:911` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1524` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1048` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2967` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2971` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2981` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2992` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2897` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2917` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2927` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2904` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2950` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2954` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2930` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:958` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2176` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:6196` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2526` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2618` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3375` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7831` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4644` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5927` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4343` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:5011` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6581` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3464` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3539` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6383` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:4259` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:4260` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:4261` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4374` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5811` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:4311` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4971` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6652` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4744` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3610` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4878` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4879` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4880` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4881` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3680` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3719` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3728` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4840` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:6219` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5943` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:7044` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:908` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2888` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2752` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
| `EvoAct` | `kernel-wddm/src/gsp_session/ampere.rs:2039` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1767` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1771` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1794` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1810` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1839` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1850` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1870` | record |  |
| `EvoAlloc` | `kernel-wddm/src/gsp_session/ampere.rs:1878` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1710` | record |  |
| `EvoCaps` | `kernel-wddm/src/gsp_session/ampere.rs:1718` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1662` | record |  |
| `EvoClasses` | `kernel-wddm/src/gsp_session/ampere.rs:1684` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2311` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2318` | record |  |
| `EvoDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2320` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2370` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2381` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2388` | record |  |
| `EvoDpc` | `kernel-wddm/src/gsp_session/ampere.rs:2390` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2735` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2756` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2760` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2047` | record |  |
| `EvoHead` | `kernel-wddm/src/gsp_session/ampere.rs:2075` | record |  |
| `EvoHeadLk` | `kernel-wddm/src/gsp_session/ampere.rs:2135` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2196` | record |  |
| `EvoHot` | `kernel-wddm/src/gsp_session/ampere.rs:2204` | record |  |
| `EvoIdx` | `kernel-wddm/src/gsp_session/ampere.rs:2271` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1924` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1928` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1935` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1940` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1950` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1958` | record |  |
| `EvoKick` | `kernel-wddm/src/gsp_session/ampere.rs:1972` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2264` | record | // SOR index gets its own record instead of the high half of `EvoOr` c. |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2292` | record |  |
| `EvoOr` | `kernel-wddm/src/gsp_session/ampere.rs:2294` | record |  |
| `EvoRoot` | `kernel-wddm/src/gsp_session/ampere.rs:1695` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:158` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:185` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:189` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:193` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:198` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:201` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:210` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2451` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2646` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2170` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2178` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2242` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2244` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1888` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1956` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:915` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:922` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3292` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2029` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2101` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2052` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:2021` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4521` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6728` | record |  |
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
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2619` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2954` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:3113` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1845` | record |  |
| `GrBuf0` | `kernel-wddm/src/hw_exec.rs:603` | record |  |
| `GrBuf1` | `kernel-wddm/src/hw_exec.rs:610` | record |  |
| `GrBufErr` | `kernel-wddm/src/hw_exec.rs:593` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:624` | record |  |
| `GrOom` | `kernel-wddm/src/hw_exec.rs:656` | record |  |
| `GrProm` | `kernel-wddm/src/hw_exec.rs:803` | record |  |
| `GspBadMsg` | `kernel-wddm/src/gsp_session.rs:440` | record |  |
| `GspBcrErr` | `kernel-wddm/src/gsp_session.rs:1751` | record |  |
| `GspBlOff` | `kernel-wddm/src/gsp_session.rs:1423` | record |  |
| `GspBlSig` | `kernel-wddm/src/gsp_session.rs:693` | record_u64x2 |  |
| `GspCcatQ` | `kernel-wddm/src/gsp_session.rs:695` | record |  |
| `GspClrMb` | `kernel-wddm/src/gsp_session.rs:1674` | record |  |
| `GspCr0` | `kernel-wddm/src/gsp_session.rs:712` | record_u64x2 |  |
| `GspCr1` | `kernel-wddm/src/gsp_session.rs:713` | record_u64x2 |  |
| `GspDbg0` | `kernel-wddm/src/gsp_session.rs:638` | record |  |
| `GspDone` | `kernel-wddm/src/dxgk.rs:2183` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2344` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:659` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2332` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2349` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2095` | record |  |
| `GspFlt` | `kernel-wddm/src/gsp_session.rs:2356` | record |  |
| `GspFlt2` | `kernel-wddm/src/gsp_session.rs:2363` | record |  |
| `GspFrts0` | `kernel-wddm/src/gsp_session.rs:635` | record_u64x2 |  |
| `GspFrts1` | `kernel-wddm/src/gsp_session.rs:636` | record_u64x2 |  |
| `GspFsp16` | `kernel-wddm/src/gsp_session.rs:1596` | record |  |
| `GspFsp20` | `kernel-wddm/src/gsp_session.rs:1618` | record |  |
| `GspFspBsy` | `kernel-wddm/src/gsp_session.rs:1562` | record |  |
| `GspFspRep` | `kernel-wddm/src/gsp_session.rs:1712` | record |  |
| `GspFspSc` | `kernel-wddm/src/gsp_session.rs:645` | record |  |
| `GspFspTo` | `kernel-wddm/src/gsp_session.rs:1547` | record |  |
| `GspFwOk` | `kernel-wddm/src/gsp_session.rs:1020` | record |  |
| `GspGmc` | `kernel-wddm/src/gsp_session.rs:2373` | record |  |
| `GspGmcBad` | `kernel-wddm/src/gsp_session.rs:502` | record |  |
| `GspGmcRx` | `kernel-wddm/src/gsp_session.rs:1827` | record |  |
| `GspImgOom` | `kernel-wddm/src/gsp_session.rs:1074` | record |  |
| `GspLeakDm` | `kernel-wddm/src/gsp_session.rs:809` | record | // Keep DMA pinned rather than freeing memory while GSP could still touch it. |
| `GspLogI0` | `kernel-wddm/src/gsp_session.rs:598` | record_u64x2 |  |
| `GspLogI1` | `kernel-wddm/src/gsp_session.rs:599` | record_u64x2 |  |
| `GspLogPut` | `kernel-wddm/src/gsp_session.rs:579` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:989` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:997` | record |  |
| `GspNoFw` | `kernel-wddm/src/gsp_session.rs:1005` | record |  |
| `GspNvdmUk` | `kernel-wddm/src/gsp_session.rs:507` | record |  |
| `GspPcfg` | `kernel-wddm/src/gsp_session.rs:1487` | record |  |
| `GspPmc0` | `kernel-wddm/src/gsp_session.rs:679` | record |  |
| `GspReady` | `kernel-wddm/src/gsp_session.rs:1880` | record |  |
| `GspRepErr` | `kernel-wddm/src/gsp_session.rs:1697` | record |  |
| `GspRepTo` | `kernel-wddm/src/gsp_session.rs:1703` | record |  |
| `GspRiscv` | `kernel-wddm/src/gsp_session.rs:1769` | record |  |
| `GspRpcEr` | `kernel-wddm/src/gsp_session.rs:491` | record |  |
| `GspScr0` | `kernel-wddm/src/gsp_session.rs:652` | record |  |
| `GspSeqDn` | `kernel-wddm/src/gsp_session.rs:1808` | record |  |
| `GspSeqOp` | `kernel-wddm/src/gsp_session.rs:147` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1333` | record |  |
| `GspShmOom` | `kernel-wddm/src/gsp_session.rs:1353` | record |  |
| `GspStat0` | `kernel-wddm/src/gsp_session.rs:1848` | record_u64x2 |  |
| `GspStat1` | `kernel-wddm/src/gsp_session.rs:1853` | record_u64x2 |  |
| `GspTel0` | `kernel-wddm/src/gsp_session.rs:672` | record |  |
| `GspUcNo` | `kernel-wddm/src/gsp_session.rs:1193` | record |  |
| `GspUcOk` | `kernel-wddm/src/gsp_session.rs:1238` | record_u64x2 |  |
| `GspUcOom` | `kernel-wddm/src/gsp_session.rs:1212` | record |  |
| `GspUnlRx` | `kernel-wddm/src/gsp_session.rs:765` | record |  |
| `GspUnload` | `kernel-wddm/src/gsp_session.rs:796` | record |  |
| `GspUnpE2` | `kernel-wddm/src/gsp_session.rs:526` | record |  |
| `GspUnpErr` | `kernel-wddm/src/gsp_session.rs:519` | record |  |
| `GspWm0` | `kernel-wddm/src/gsp_session.rs:616` | record_u64x2 |  |
| `GspWm1` | `kernel-wddm/src/gsp_session.rs:617` | record_u64x2 |  |
| `GspWm2` | `kernel-wddm/src/gsp_session.rs:618` | record_u64x2 |  |
| `GspWprQ` | `kernel-wddm/src/gsp_session.rs:563` | record |  |
| `GspWprUp` | `kernel-wddm/src/gsp_session.rs:969` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1733` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:5254` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:5259` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:5281` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:5242` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6463` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:5249` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:901` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:4252` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2775` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:4175` | record |  |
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
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:3918` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:475` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2849` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7762` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:6155` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:4263` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:4264` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:4265` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:4266` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:6034` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:6041` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:6185` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:4007` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6543` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4931` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4929` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4917` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4919` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4930` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4890` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4962` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4897` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1893` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1910` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3632` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:4234` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:4280` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2746` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7469` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2640` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:8019` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2864` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2760` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2374` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3776` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:5067` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7870` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3449` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3442` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3909` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3611` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5487` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2904` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:3081` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7935` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:3130` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3213` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3220` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3227` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3234` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:3145` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7725` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1860` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1863` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1864` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5749` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5796` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4598` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2224` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2252` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6405` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6394` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:6277` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7167` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7197` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:7122` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3788` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7622` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3523` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3593` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6608` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6638` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3827` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:5319` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:5320` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:5321` | record_u64x2 |  |
