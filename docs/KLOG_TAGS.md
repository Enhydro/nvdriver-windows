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
| `AmpDspAll` | `kernel-wddm/src/gsp_session/ampere.rs:2801` | record |  |
| `AmpDspCli` | `kernel-wddm/src/gsp_session/ampere.rs:2662` | record |  |
| `AmpDspCon` | `kernel-wddm/src/gsp_session/ampere.rs:2786` | record |  |
| `AmpDspDev` | `kernel-wddm/src/gsp_session/ampere.rs:2676` | record |  |
| `AmpDspHds` | `kernel-wddm/src/gsp_session/ampere.rs:2764` | record |  |
| `AmpDspHm` | `kernel-wddm/src/gsp_session/ampere.rs:2744` | record |  |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2640` | record | // with an RM failure status in the 8-digit klog rendering. |
| `AmpDspIns` | `kernel-wddm/src/gsp_session/ampere.rs:2835` | record |  |
| `AmpDspObj` | `kernel-wddm/src/gsp_session/ampere.rs:2698` | record |  |
| `AmpDspSti` | `kernel-wddm/src/gsp_session/ampere.rs:2647` | record |  |
| `AmpDspSub` | `kernel-wddm/src/gsp_session/ampere.rs:2687` | record |  |
| `AmpDspSup` | `kernel-wddm/src/gsp_session/ampere.rs:2755` | record |  |
| `AmpEdOk` | `kernel-wddm/src/gsp_session/ampere.rs:2561` | record |  |
| `AmpEdRaw` | `kernel-wddm/src/gsp_session/ampere.rs:2571` | record_u64x2 |  |
| `AmpEdid` | `kernel-wddm/src/gsp_session/ampere.rs:2545` | record |  |
| `AmpFlush` | `kernel-wddm/src/gsp_session/ampere.rs:763` | record |  |
| `AmpFreeCli` | `kernel-wddm/src/gsp_session/ampere.rs:2859` | record |  |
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
| `AmpOutAct` | `kernel-wddm/src/gsp_session/ampere.rs:2514` | record |  |
| `AmpOutCon` | `kernel-wddm/src/gsp_session/ampere.rs:2486` | record |  |
| `AmpOutDfp` | `kernel-wddm/src/gsp_session/ampere.rs:2476` | record |  |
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
| `AmpRpcRsp` | `kernel-wddm/src/gsp_session/ampere.rs:3046` | record |  |
| `AmpRstBcr` | `kernel-wddm/src/gsp_session/ampere.rs:365` | record |  |
| `AmpRstErr` | `kernel-wddm/src/gsp_session/ampere.rs:373` | record |  |
| `AmpSec2A` | `kernel-wddm/src/gsp_session/ampere.rs:948` | record_u64x2 | // SEC2: MAILBOX0:MAILBOX1, CPUCTL:HWCFG2; GSP: MAILBOX0:MAILBOX1, RISCV_CPUCTL:FALCON_OS. |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:869` | record |  |
| `AmpSeqDn` | `kernel-wddm/src/gsp_session/ampere.rs:1493` | record |  |
| `AmpSeqOp` | `kernel-wddm/src/gsp_session/ampere.rs:353` | record |  |
| `AmpStBar` | `kernel-wddm/src/gsp_session/ampere.rs:3085` | record |  |
| `AmpStFb` | `kernel-wddm/src/gsp_session/ampere.rs:3092` | record |  |
| `AmpStHnd` | `kernel-wddm/src/gsp_session/ampere.rs:3084` | record |  |
| `AmpStLen` | `kernel-wddm/src/gsp_session/ampere.rs:3083` | record |  |
| `AmpStName` | `kernel-wddm/src/gsp_session/ampere.rs:3093` | record |  |
| `AmpStat0` | `kernel-wddm/src/gsp_session/ampere.rs:906` | record_u64x2 |  |
| `AmpStat1` | `kernel-wddm/src/gsp_session/ampere.rs:911` | record_u64x2 |  |
| `AmpStatErr` | `kernel-wddm/src/gsp_session/ampere.rs:1524` | record |  |
| `AmpTrc` | `kernel-wddm/src/gsp_session/ampere.rs:1048` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2944` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2948` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2958` | record |  |
| `AmpUnlBu` | `kernel-wddm/src/gsp_session/ampere.rs:2969` | record |  |
| `AmpUnlDead` | `kernel-wddm/src/gsp_session/ampere.rs:2874` | record |  |
| `AmpUnlMb` | `kernel-wddm/src/gsp_session/ampere.rs:2894` | record |  |
| `AmpUnlOk` | `kernel-wddm/src/gsp_session/ampere.rs:2904` | record |  |
| `AmpUnlRpc` | `kernel-wddm/src/gsp_session/ampere.rs:2881` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2927` | record |  |
| `AmpUnlSb` | `kernel-wddm/src/gsp_session/ampere.rs:2931` | record |  |
| `AmpUnlWpr` | `kernel-wddm/src/gsp_session/ampere.rs:2907` | record |  |
| `AmpWpr2` | `kernel-wddm/src/gsp_session/ampere.rs:958` | record_u64x2 |  |
| `Bar1Blk` | `kernel-wddm/src/hw_exec.rs:1739` | record |  |
| `Bar1Cfg` | `kernel-wddm/src/dxgk.rs:2176` | record |  |
| `BuildPg` | `kernel-wddm/src/dxgk.rs:6186` | record |  |
| `CePb` | `kernel-wddm/src/hw_exec.rs:2025` | record |  |
| `ChildRel` | `kernel-wddm/src/dxgk.rs:2526` | record |  |
| `ChildStat` | `kernel-wddm/src/dxgk.rs:2618` | record |  |
| `CommitVP` | `kernel-wddm/src/dxgk.rs:3365` | record |  |
| `CrHwCtx` | `kernel-wddm/src/dxgk.rs:7821` | record |  |
| `CreateAl` | `kernel-wddm/src/dxgk.rs:4634` | record |  |
| `CreateCtx` | `kernel-wddm/src/dxgk.rs:5917` | record |  |
| `CreateDev` | `kernel-wddm/src/dxgk.rs:4333` | record |  |
| `CreateProc` | `kernel-wddm/src/dxgk.rs:5001` | record |  |
| `CtrlInt` | `kernel-wddm/src/dxgk.rs:6571` | record |  |
| `CtrlInt2` | `kernel-wddm/src/dxgk.rs:3454` | record |  |
| `CtrlInt3` | `kernel-wddm/src/dxgk.rs:3529` | record |  |
| `D3dSub` | `kernel-wddm/src/dxgk.rs:6373` | record_u64x2 |  |
| `DdiCnt1` | `kernel-wddm/src/dxgk.rs:4249` | record |  |
| `DdiCnt2` | `kernel-wddm/src/dxgk.rs:4250` | record |  |
| `DdiCnt3` | `kernel-wddm/src/dxgk.rs:4251` | record |  |
| `DdiCrAlloc` | `kernel-wddm/src/dxgk.rs:4364` | record |  |
| `DdiCrCtx` | `kernel-wddm/src/dxgk.rs:5801` | record |  |
| `DdiCrDev` | `kernel-wddm/src/dxgk.rs:4301` | record |  |
| `DdiCrProc` | `kernel-wddm/src/dxgk.rs:4961` | record |  |
| `DdiEscape` | `kernel-wddm/src/dxgk.rs:6642` | record |  |
| `DdiOpenAl` | `kernel-wddm/src/dxgk.rs:4734` | record |  |
| `DdiPower` | `kernel-wddm/src/dxgk.rs:3600` | record |  |
| `DdiPres0` | `kernel-wddm/src/dxgk.rs:4868` | record |  |
| `DdiPres1` | `kernel-wddm/src/dxgk.rs:4869` | record |  |
| `DdiPres2` | `kernel-wddm/src/dxgk.rs:4870` | record |  |
| `DdiPres3` | `kernel-wddm/src/dxgk.rs:4871` | record |  |
| `DdiQDEG` | `kernel-wddm/src/dxgk.rs:3670` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3709` | record |  |
| `DdiQEng` | `kernel-wddm/src/dxgk.rs:3718` | record |  |
| `DdiRender` | `kernel-wddm/src/dxgk.rs:4830` | record |  |
| `DdiSubmit` | `kernel-wddm/src/dxgk.rs:6209` | record |  |
| `DestrCtx` | `kernel-wddm/src/dxgk.rs:5933` | record |  |
| `DgkEsErr` | `kernel-wddm/src/dxgk.rs:7034` | record |  |
| `DpcRuns` | `kernel-wddm/src/vblank_chain.rs:849` | record |  |
| `DxgkInit` | `kernel-wddm/src/dxgk.rs:1709` | record |  |
| `EnumCofn` | `kernel-wddm/src/dxgk.rs:2888` | record |  |
| `Evo4a` | `kernel-wddm/src/gsp_session/ampere.rs:2729` | record | // This branch is before channel allocation and has no EVO method or RM write path. |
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
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2712` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2733` | record |  |
| `EvoGate` | `kernel-wddm/src/gsp_session/ampere.rs:2737` | record |  |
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
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2428` | record |  |
| `EvoSafe` | `kernel-wddm/src/gsp_session/ampere.rs:2623` | record | // closed before their first RM allocation. |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2170` | record |  |
| `EvoSup` | `kernel-wddm/src/gsp_session/ampere.rs:2178` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2242` | record |  |
| `EvoTyp` | `kernel-wddm/src/gsp_session/ampere.rs:2244` | record |  |
| `EvoWinDg` | `kernel-wddm/src/gsp_session/ampere.rs:1888` | record | // Failure diagnostics: Core and this Window's control pages and the NvDisplay window mask/count registers. |
| `FbSize` | `kernel-wddm/src/dxgk.rs:1956` | record |  |
| `FlipTokI` | `kernel-wddm/src/vblank_chain.rs:856` | record |  |
| `FlipTokR` | `kernel-wddm/src/vblank_chain.rs:863` | record |  |
| `FlipVis` | `kernel-wddm/src/dxgk.rs:3285` | record |  |
| `FlrBus` | `kernel-wddm/src/pci.rs:299` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:364` | record |  |
| `FlrDone` | `kernel-wddm/src/pci.rs:411` | record |  |
| `FlrNoStk` | `kernel-wddm/src/pci.rs:198` | record |  |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2029` | record | // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance. |
| `FlrPend` | `kernel-wddm/src/dxgk.rs:2101` | record |  |
| `FlrPost` | `kernel-wddm/src/dxgk.rs:2052` | record |  |
| `FlrQry` | `kernel-wddm/src/pci.rs:263` | record |  |
| `FlrTrig` | `kernel-wddm/src/dxgk.rs:2021` | record |  |
| `ForeignAl` | `kernel-wddm/src/dxgk.rs:4511` | record |  |
| `ForeignEs` | `kernel-wddm/src/dxgk.rs:6718` | record |  |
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
| `G5Deny` | `kernel-wddm/src/gsp_session/ampere.rs:2596` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:2954` | record |  |
| `GateKick` | `kernel-wddm/src/dxgk.rs:3106` | record |  |
| `GetDevInf` | `kernel-wddm/src/dxgk.rs:1845` | record |  |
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
| `GspDone` | `kernel-wddm/src/dxgk.rs:2183` | record |  |
| `GspErr` | `kernel-wddm/src/gsp_session.rs:2333` | record_str |  |
| `GspErr0` | `kernel-wddm/src/gsp_session.rs:648` | record |  |
| `GspEvt` | `kernel-wddm/src/gsp_session.rs:2321` | record |  |
| `GspEvt2` | `kernel-wddm/src/gsp_session.rs:2338` | record |  |
| `GspFlr` | `kernel-wddm/src/dxgk.rs:2095` | record |  |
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
| `HookMJ` | `kernel-wddm/src/dxgk.rs:1733` | record |  |
| `HookMJ` | `kernel-wddm/src/dxgk/kmdod.rs:282` | record |  |
| `HwCh` | `kernel-wddm/src/hw_exec.rs:1530` | record |  |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1624` | record | // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32! |
| `HwEng` | `kernel-wddm/src/hw_exec.rs:1667` | record |  |
| `HwHgp0` | `kernel-wddm/src/dxgk.rs:5244` | record_u64x2 |  |
| `HwHgp1` | `kernel-wddm/src/dxgk.rs:5249` | record_u64x2 |  |
| `HwHsib` | `kernel-wddm/src/dxgk.rs:5271` | record |  |
| `HwHung` | `kernel-wddm/src/dxgk.rs:5232` | record |  |
| `HwInst` | `kernel-wddm/src/hw_exec.rs:1732` | record |  |
| `HwNoCh` | `kernel-wddm/src/dxgk.rs:6453` | record |  |
| `HwSch` | `kernel-wddm/src/hw_exec.rs:1714` | record |  |
| `HwSelf` | `kernel-wddm/src/hw_exec.rs:1840` | record |  |
| `HwSgp` | `kernel-wddm/src/dxgk.rs:5239` | record_u64x2 |  |
| `HwSibs` | `kernel-wddm/src/hw_exec.rs:1161` | record |  |
| `HwTout` | `kernel-wddm/src/hw_exec.rs:1999` | record |  |
| `HwTsg` | `kernel-wddm/src/hw_exec.rs:1492` | record |  |
| `HwVaAl` | `kernel-wddm/src/hw_exec.rs:1340` | record |  |
| `HwVaPd` | `kernel-wddm/src/hw_exec.rs:1378` | record |  |
| `HwVblank` | `kernel-wddm/src/vblank_chain.rs:842` | record |  |
| `IndChild` | `kernel-wddm/src/dxgk.rs:4242` | record |  |
| `IsSupVPn` | `kernel-wddm/src/dxgk.rs:2775` | record |  |
| `KdAdpCap` | `kernel-wddm/src/dxgk.rs:4165` | record |  |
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
| `KdSegGeo` | `kernel-wddm/src/dxgk.rs:3908` | record |  |
| `KdSet` | `kernel-wddm/src/dxgk/kmdod/vidpn.rs:475` | record |  |
| `KdStopP` | `kernel-wddm/src/dxgk/stop_trace.rs:48` | record |  |
| `KdSupChk` | `kernel-wddm/src/dxgk.rs:2849` | record |  |
| `KdVsCtl` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:108` | record |  |
| `KdVsync` | `kernel-wddm/src/dxgk/kmdod/vsync.rs:86` | record |  |
| `NodeMeta` | `kernel-wddm/src/dxgk.rs:7752` | record |  |
| `PciLoc` | `kernel-wddm/src/pci.rs:476` | record |  |
| `PgFlush` | `kernel-wddm/src/dxgk.rs:6145` | record |  |
| `PgOps1` | `kernel-wddm/src/dxgk.rs:4253` | record |  |
| `PgOps2` | `kernel-wddm/src/dxgk.rs:4254` | record |  |
| `PgOps3` | `kernel-wddm/src/dxgk.rs:4255` | record |  |
| `PgOps4` | `kernel-wddm/src/dxgk.rs:4256` | record |  |
| `PgUpd0` | `kernel-wddm/src/dxgk.rs:6024` | record |  |
| `PgUpd1` | `kernel-wddm/src/dxgk.rs:6031` | record |  |
| `PgXfer` | `kernel-wddm/src/dxgk.rs:6175` | record |  |
| `PhysAdpH` | `kernel-wddm/src/dxgk.rs:3997` | record_u64x2 |  |
| `Preempt` | `kernel-wddm/src/dxgk.rs:6533` | record |  |
| `PresAd` | `kernel-wddm/src/dxgk.rs:4921` | record |  |
| `PresAd0` | `kernel-wddm/src/dxgk.rs:4919` | record | // Entry 0 too (P1-9): confirms whether the CDD Blt destination VA (0x30000?) is entry 0 or entry 2. |
| `PresAl0` | `kernel-wddm/src/dxgk.rs:4907` | record |  |
| `PresAl1` | `kernel-wddm/src/dxgk.rs:4909` | record |  |
| `PresAs` | `kernel-wddm/src/dxgk.rs:4920` | record |  |
| `PresFl` | `kernel-wddm/src/dxgk.rs:4880` | record |  |
| `PresHwQ` | `kernel-wddm/src/dxgk.rs:4952` | record |  |
| `PresRc` | `kernel-wddm/src/dxgk.rs:4887` | record |  |
| `ProbeErr` | `kernel-wddm/src/dxgk.rs:1893` | record |  |
| `ProbeOK` | `kernel-wddm/src/dxgk.rs:1910` | record |  |
| `PwrPlan` | `kernel-wddm/src/dxgk.rs:3622` | record |  |
| `QAI` | `kernel-wddm/src/dxgk.rs:4224` | record | // 2026-12-11 16:57). Fail-closed: log only, never break. |
| `QAI` | `kernel-wddm/src/dxgk.rs:4270` | record |  |
| `QDevDesc` | `kernel-wddm/src/dxgk.rs:2746` | record |  |
| `QcfC` | `kernel-wddm/src/dxgk.rs:7459` | record |  |
| `QcsC` | `kernel-wddm/src/dxgk.rs:2640` | record |  |
| `QryConnC` | `kernel-wddm/src/dxgk.rs:8009` | record |  |
| `RecMonM` | `kernel-wddm/src/dxgk.rs:2864` | record |  |
| `RecVidPn` | `kernel-wddm/src/dxgk.rs:2760` | record |  |
| `RemoveDevice` | `kernel-wddm/src/dxgk.rs:2374` | record |  |
| `ResetEng` | `kernel-wddm/src/dxgk.rs:3766` | record |  |
| `RootPtSz` | `kernel-wddm/src/dxgk.rs:5057` | record |  |
| `RstHwEng` | `kernel-wddm/src/dxgk.rs:7860` | record |  |
| `ScanC` | `kernel-wddm/src/dxgk.rs:3439` | record |  |
| `ScanDiv` | `kernel-wddm/src/dxgk.rs:3432` | record |  |
| `Seg4Arg` | `kernel-wddm/src/dxgk.rs:3899` | record_u64x2 |  |
| `SetPwr` | `kernel-wddm/src/dxgk.rs:3601` | record |  |
| `SetRootPT` | `kernel-wddm/src/dxgk.rs:5477` | record |  |
| `SetSrcAd` | `kernel-wddm/src/dxgk.rs:2904` | record |  |
| `SetSrcMpo` | `kernel-wddm/src/dxgk.rs:3074` | record |  |
| `SetTimng` | `kernel-wddm/src/dxgk.rs:7925` | record |  |
| `SetVis` | `kernel-wddm/src/dxgk.rs:3123` | record |  |
| `SetVisC` | `kernel-wddm/src/dxgk.rs:3206` | record |  |
| `SetVisD` | `kernel-wddm/src/dxgk.rs:3213` | record |  |
| `SetVisE` | `kernel-wddm/src/dxgk.rs:3220` | record |  |
| `SetVisI` | `kernel-wddm/src/dxgk.rs:3227` | record |  |
| `SetVisN` | `kernel-wddm/src/dxgk.rs:3138` | record |  |
| `SrpPlan` | `kernel-wddm/src/dxgk.rs:7715` | record |  |
| `StartBAR0` | `kernel-wddm/src/dxgk.rs:1860` | record_u64x2 |  |
| `StartBAR1` | `kernel-wddm/src/dxgk.rs:1863` | record_u64x2 |  |
| `StartBAR2` | `kernel-wddm/src/dxgk.rs:1864` | record_u64x2 |  |
| `StdAlBad` | `kernel-wddm/src/dxgk.rs:5739` | record |  |
| `StdAlloc` | `kernel-wddm/src/dxgk.rs:5786` | record |  |
| `StdCrAl` | `kernel-wddm/src/dxgk.rs:4588` | record |  |
| `StopDevice` | `kernel-wddm/src/dxgk.rs:2224` | record |  |
| `StopPlan` | `kernel-wddm/src/dxgk.rs:2252` | record |  |
| `SubGp` | `kernel-wddm/src/dxgk.rs:6395` | record |  |
| `SubOth` | `kernel-wddm/src/dxgk.rs:6384` | record | // non-GPFIFO metadata into the GB202 host engine. |
| `Submit` | `kernel-wddm/src/dxgk.rs:6267` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7157` | record |  |
| `TdrPlan` | `kernel-wddm/src/dxgk.rs:7187` | record |  |
| `TdrRst` | `kernel-wddm/src/dxgk.rs:7112` | record |  |
| `Unload` | `kernel-wddm/src/dxgk.rs:3778` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:105` | record | // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched. |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:115` | record |  |
| `VbiosDmp` | `kernel-wddm/src/vbios_dump.rs:178` | record |  |
| `VidPnHW` | `kernel-wddm/src/dxgk.rs:7612` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3513` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:3583` | record |  |
| `VsCtlMd` | `kernel-wddm/src/dxgk.rs:6598` | record |  |
| `WarpEsc` | `kernel-wddm/src/dxgk.rs:6628` | record |  |
| `WarpQai0` | `kernel-wddm/src/dxgk.rs:3817` | record |  |
| `Wlk0` | `kernel-wddm/src/dxgk.rs:5309` | record_u64x2 |  |
| `Wlk1` | `kernel-wddm/src/dxgk.rs:5310` | record_u64x2 |  |
| `Wlk2` | `kernel-wddm/src/dxgk.rs:5311` | record_u64x2 |  |
