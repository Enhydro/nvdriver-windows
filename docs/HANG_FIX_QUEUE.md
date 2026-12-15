# Hang Fix Queue — Deduped Ranked Hypotheses for Explorer/DWM AppHang 1002 [A]

**[A]** Consolidation of `DWM_SESSION_MODEL.md`, `SETVIS_LOOP_ANALYSIS.md`,
`UMD_HANG_AUDIT.md`, `CAPS_HANDSHAKE_AUDIT.md`, `PRESENT_HANG_AUDIT.md`,
`ACTIVATION_FAILURE_AUDIT.md`, `DDI_STUB_TRIAGE.md`, and
`BLOCKING_CALLS_AUDIT.md`, scored against the probe-run promises in
`VM_RUN_OBSERVATIONS.md`. Static consolidation only: no build, no VM, no
hardware claim (`[VM]`/`[H]` UNVERIFIED for every row).

**Status rule used here:** `LANDED-MAIN` means the fix's code is present at
base `53cb4966` (verified by reading the handler/counter sites cited), even
where the SHA quoted in a source doc is only on a lane branch — several fixes
were reapplied/rebased equivalents (`PresHwQ`, `KdDetCtl` accept, CI
`KdCiUns`, UMD panic-unwind). `ON-BRANCH` names the branch. `OPEN` = no fix
code at base. A `VM_RUN_OBSERVATIONS.md` row is a *promise*, not a result:
"retires" below means "that observation, if recorded, settles this row".

Incident signature (one definition for all rows): desktop visible, mouse
works, `explorer.exe` Application Hang 1002, no bugcheck, no TDR;
`SetVidPnSourceVisibility(FALSE)` ≈29,920× (`SetVisN` total `0x74e0`), zero
TRUE, `FlipVis` sampled rows all `req=0` **[O]** per
`SETVIS_LOOP_ANALYSIS.md:3` / `DWM_SESSION_MODEL.md:9`.

## Ranked queue (deduped)

| ID | Hypothesis / fix | Status at `53cb4966` | Exact discriminator(s) in one klog capture | Retired by (`VM_RUN_OBSERVATIONS.md` row) |
|---|---|---|---|---|
| Q1 | **No hardware vblank / flip completion despite `FlipCaps=0x2` (`FlipOnVSyncMmIo`, load-bearing: 0 breaks start #153).** `SetVidPnSourceAddress` records metadata only; DWM flip wait never completes; nothing pends for TDR. Merges ACT-R1, CAPS-H2, PRESENT-F2/F3, DWM ranks 1–2, SETVIS-H2. | **PARTIAL / OPEN-enabling.** Fake full-WDDM timer removed (landed); `vblank_chain` ISR/DPC seats on main (`dxgk.rs:7139 isr_claim_and_notify`, DPC drain `:7166`); but C4 `ProgramFlip` EVO write is deny-by-default, `flip_program.rs:1-7`, `program_flip_ready` never set true on main (OQ-P1). Sub-items OQ-C4 (arm-time inherited address, N4) and N3 (same-round late-DMA ordering) open. | `SetVisN` TRUE>0; proven-address CRTC_VSYNC notify records with `PhysicalAddress` (order vs first `SetVidPnSourceAddress`); `HwVblank` accepted (`vblank_chain.rs:938`), `DpcRuns` (`:945`), `FlipTokR` (`:959`), `ScanDiv`/`ScanC` (`dxgk.rs:3505,3512`); `CommitVP` a/b/c/d arm/flush counters (`dxgk.rs:3414-3433`); `KdAddrGt(src,segment,err)` + `KdCommitR(affected,flags,mcc,ready)` (`dxgk.rs:3063`, `vidpn.rs:649`). Caveat: `KdVsync` tag is the *display-only* timer counter (`vsync.rs:86`), not proof of a CRTC notify. | **R1** (flip run; failure cell = known pre-gate-5 signature), **OQ-C4**, **N3**, plus chain-health rows **K3** (`DpcRuns` exactly once per claim, ring-dropped=0) and **K4** (`HwVblank` resumes after Reset/RestartFromTimeout, reset drill only), **flip_refused** accessor vs log (KD read; not yet klog-emitted). |
| Q2 | **Blink rule: visible-without-latched-address.** Presenter mirror rejects TRUE (`NullAddress`); model-visible never reached. Part of Q1 cluster (DWM rank 2, PRESENT-F3/F7). | **OPEN** (same gate-5 latch as Q1). Note DDI still returns SUCCESS for TRUE 0..3 (log-only mirror, `SETVIS_LOOP_ANALYSIS.md:15`) — see contradiction C8. | `FlipVis` model codes vs `SetVisN` TRUE counts; `KdAddrGt` appearing before first TRUE = commit→address→visible order healthy. | **R1** (indirectly; no dedicated row). |
| Q3 | **VSync enable via v1 `ControlInterrupt` never starts a source** (SETVIS-H2). Timer only ever started from CI2 type-3; now timer removed for full-WDDM, so enables remain unsourced until Q1 lands (ACT T-g N8/N9, PRESENT-F2). | **OPEN** (absorbed into Q1). CI2/CI3 unsupported-type honesty landed separately as Q20. | `CtrlInt` type-3 enables present with no `CtrlInt2` type-3; `SetVisI` gap buckets (below). | None dedicated (gap). Observed via Q1/R1 run. |
| Q4 | **`SetVidPnSourceVisibility(D3DDDI_ID_ALL,FALSE)` rejected** — ids ≥4 incl. `0xFFFFFFFF` returned `INVALID_PARAMETER`, blank-all never confirmed (SETVIS-H1 = ACT-R4). Fix P-GLM-19 (+ symmetric TRUE, G5-7 F3). | **LANDED-MAIN** (`KdVisAll` both directions, `dxgk.rs:3288`; `SetVisC` FAll bucket `:3218`). Presence of ID_ALL on this DDI still UNVERIFIED. | `SetVisC` FAll growing while F0/F1 flat ⇒ was H1; `KdVisAll` d=0 blank / d=1 show. Cadence: `SetVisI(<1ms,1–16,17–100,>100ms)` + `SetVisE(TAll,TOther,CommitTotal,total)` (`dxgk.rs:3225-3239`). | None dedicated (gap) — SETVIS decision table `SETVIS_LOOP_ANALYSIS.md:44`. |
| Q5 | **`QueryCurrentFence` always 0** — presents never retire (SETVIS-H3 = DWM rank 3). | **LANDED-MAIN** (tracker `last_completed_fence`, `dxgk.rs:7499-7522`, publishes before return; cf. `PRESENT_HANG_AUDIT.md:7`, `ACTIVATION_FAILURE_AUDIT.md:39`). Original premise superseded — contradiction C6. | Fence return vs submitted fence ids in same capture; no dedicated tag (gap). | None dedicated (gap). |
| Q6 | **`DxgkDdiGetScanLine` nested `state_lock` self-deadlock** — first call spins at DISPATCH forever (UMD-H1, introduced `5088d71`). | **LANDED-MAIN (equivalent).** Single lock at `dxgk.rs:3495`, scanline from `vblank_chain::scanline_at_now` `:3496`. Cited fix `4e66838` itself is on branch `wt/pi1` only. See contradiction C9 on same-boot coexistence with Q1 signature. | No tag for the deadlock itself; absence of a frozen caller + `ScanDiv` transitions / `ScanC` advancing is the positive evidence. | None dedicated (gap) — UMD audit verification step 3 (`UMD_HANG_AUDIT.md:204-206`); partially R1's `ScanDiv`. |
| Q7 | **`DxgkDdiPresentToHwQueue` SUCCESS-drop** — present+fence silently dropped (UMD-H2 = ACT-R6 = DWM rank 4 conditional). Fix G6-8: honest refusal. | **LANDED-MAIN (equivalent), effect UNVERIFIED.** `NtStatus::NOT_SUPPORTED` (`dxgk.rs:5027`) + first-6 `PresHwQ` diagnostic (`:5025`). `NOT_SUPPORTED` is off-table for this DDI **[D]** caveat (ACT L49). Cited diagnostic `ca755bc` is `wt/pi1`-only. Create/SubmitHwQueue unchanged. | `PresHwQ` count (`==0` ⇒ path never reached, observation vacuous); fallback `DdiPresent` records. | **VM-2** (flip run class). Failure = 0x119 / device-lost storm / DWM crash loop correlated with `PresHwQ` ⇒ revert. |
| Q8 | **Wrong/no/stock/scaffold UMD deployed** (INF staging fragility; plain package silently reverts registry to `nvwgf2umx.dll`; precedent #160 dwm crash-loop). Merges UMD-H3+H4, CAPS precondition. | **OPEN on main; fix ON-BRANCH.** Main INF still registers stock names (`packaging/inf/nvdriver_wddm.inf:155-157`). No-UMD INF change is `wt/inf-safe-subset` @`a80a02d3` (not ancestor of `53cb4966`); UMD audit's own recommendation was explicitly not applied. | Not klog: guest registry `InstalledDisplayDrivers`/`UserModeDriverName`, loaded modules of dwm/explorer, packaging `PACKAGE_UMD=` line. | None (gap) — no `VM_RUN_OBSERVATIONS.md` row covers deployment identity. Until resolved, Q10–Q12 (UMD-side rows) may be moot. |
| Q9 | **No hardware-sourced vblank notify path (ISR stub / frozen raster).** PRESENT-F5/F6: ISR returned 0, `GetScanLine` frozen, legacy counter suspect. | **PARTIAL-ON-MAIN.** ISR seat landed (`dxgk.rs:7121-7144`: claim+ack+`CRTC_VSYNC` notify+`QueueDpc`, TRUE only after dismiss); frozen-until-anchor scanline is the truthful pre-anchor state (ACT T-g N10). End-to-end completion still gated by Q1's ProgramFlip seat. PRESENT doc's F5/F6 present-tense is stale vs base — contradiction C3. | `ScanDiv`/`ScanC` (scanline advancing across queries); `HwVblank`/`DpcRuns`. | **R1**, **K3**. |
| Q10 | **UMD present stream fills (`CmdStream<1024>`, ~64 presents) then `Present` = `E_OUTOFMEMORY` forever** (CAPS-H1). Fix: wrap-on-full (reset+tracker clear, one retry). | **LANDED-MAIN** (`present_wraps_when_stream_is_full`, `umd/.../ddi_state.rs:836`). | None (UMD-internal; no klog tag). Only observable as UMD `Present` return codes in dwm. | None (gap). Moot if Q8 lands as no-UMD. |
| Q11 | **UMD `panic="abort"` defeats every `catch_unwind`** — any UMD panic aborts dwm/explorer (UMD-H5). | **LANDED-MAIN (equivalent)** — unwind default kept, `umd/nvdriver-umd/Cargo.toml:16-19`; host regression `panic_guards_actually_catch` (`lib.rs:184`). Cited `44f21ef` is `wt/pi1`-only. | None (host test only). | None (gap). |
| Q12 | **Foreign-allocation sizing vs UMD mapping** — shell `ucrtbase!memset` AV at page boundary seconds after activation (ACT-R2). Kernel sizes foreign allocs from private-data dword 6 (#162). | **OPEN** (owner: UMD lane + KMD-lead allocation path; no blind sizing change). | Kernel `ForeignAl` sizes (`dxgk.rs:4585`) vs UMD-side map extents from faulting dump; WER records. Success: kernel extent ≥ UMD demand, no memset AV. | **R2** (activation run, first post-sign-in window). |
| Q13 | **`DxgkDdiRender` SUCCESS with zero-length DMA** — `pDmaBuffer` never advanced (ACT-R3). Fix P-GLM-19: 16 B NOP sled + advance when `DmaSize>=16`. | **LANDED-MAIN** (`DdiRender` log `dxgk.rs:4904`). Reachability itself OPEN. | `DdiRender` advanced=1 records discriminate reachability. | None (gap). |
| Q14 | **`DisplayDetectControl` poll refusal broke adapter init** — dxgkrnl POLLALL during init refused ⇒ `CM_PROB_FAILED_POST_START` ~1 min (liverun1). Fix `48742e1`: accept polls. | **LANDED-MAIN (equivalent), triggered-live.** Pure verdict now Accept for ty≤DISABLEHPD (`child_model.rs:69-76`); handler `dxgk.rs:8033-8072`, `KdDetCtl` c=accepted. Cited SHA is on no branch (not ancestor). | `KdDetCtl` (a=word,b=ty,c=accepted): liverun1 `a=0 b=2` refused; rerun expects c=1 and boot proceeds past init. | Row **R-1 exists but is STALE** — its success/failure cells describe the pre-liverun1 refusal theory and are inverted vs ACT VM-3 (`ACTIVATION_FAILURE_AUDIT.md:85`). Contradiction C2. |
| Q15 | **Wrong end-of-descriptor status in `QueryDeviceDescriptor`** — `0xC0262507` instead of `0xC01D0008` (ACT init-fatality F1). Fix G5-7 F1. | **LANDED-MAIN** (`dxgk.rs:2656-2661,2730,2742`). | QDevDesc records at offset 0x80. | None (gap). Caveat: Q14+Q15 land together, clean rerun validates the *pair*, not each (ACT L134). |
| Q16 | **`EnumVidPnCofuncModality` unbounded topology-iterator loop** (BLOCKING rank 1/3, score 1000; `vidpn.rs:523 while st>=0 && !path.is_null()`). | **OPEN on main.** `KdEnRet` first-failure evidence landed (`vidpn.rs:553,571`); no iteration cap. Static flag: depends on dxgkrnl iterator advancing — baselined, not proven live. | `KdEnRet` nonzero ⇒ first populate failure; **no iteration-count counter exists** (gap). | None (gap). |
| Q17 | **`SetRootPageTable` → `schedule_and_init_gr0_siblings` unbounded loop** (BLOCKING rank 2; `hw_exec.rs:1138`). | **OPEN** (baselined finding `tools/blocking_baseline.json`). | `SetRootPT` records (presence/cadence only; no loop-trip counter). | None (gap). |
| Q18 | **`DriverEntry` infinite `KeWaitForSingleObject(NULL)`** on dxgkrnl init fn (BLOCKING rank 5, score 900; `dxgk.rs:1525`). | **OPEN-baselined.** Symptom mismatch: would prevent adapter start entirely, not AppHang-with-live-desktop — rank by reachability is low despite score. | None klog (pre-klog boot failure). | None (gap). |
| Q19 | **`timer_dpc`→`tick_vblank` drain loop** (BLOCKING rank 4; `present_gate.rs:249`). | **OPEN-as-baselined, practically bounded + reachability changed.** `on_vblank` latches ≤1 completion (`present_gate.rs:247-250`); timer now reports only `DISPLAYONLY_VSYNC` (type 5) on the display-only path (`vsync.rs:21,47,62`), not full-WDDM CRTC_VSYNC. | Display-only timer records only; no full-WDDM discriminator. | None (gap). |
| Q20 | **Stub-SUCCESS-no-signal set** (BLOCKING ranks 6–13): `release_swizzling_range`, `patch`, `set_target_gamma/content_type/analog_copy_protection/adjusted_colorimetry`, `kmdod_noop_success`, `vidpn_accept`. | **OPEN-dormant**: swizzling acquire never succeeds (release never owed); `patch` unreachable (`NoDmaPatching` advertised); gamma/content/color unreachable-by-caps (zero cap bits, DDI R-4). Revisited only if caps ever claim them. | **None** — handlers emit no klog (gap). | None (gap). |
| Q21 | **`StartDevice` large delays**: 250 ms `KeDelayExecutionThread` + 5 s FLR `KeWait` timeout (BLOCKING rank 14). | **OPEN-baselined, bounded** — start latency, not a hang mechanism by itself. | Start duration only. | None (gap). |
| Q22 | **Honest-return stub fixes (P-GLM-17/18)**: `RecommendVidPnTopology`→`NO_RECOMMENDED` (`KdRecTop` `dxgk.rs:7576`); `CancelCommand` always-SUCCESS (`KdCancel` `:7763`, error would 0x119); `CollectDbgInfo` bounded write (`KdDbgInf` `:7489`); `QueryEngineStatus` pinned; `GetRootPageTableSize` page-rounded; `CloseAllocation` (`KdCloseAl` `:7605,7627`); `ExchangePreStartInfo` deny-safe 0; `UpdateMonitorLinkInfo` zeros + null→INVALID. | **LANDED-MAIN** (all tags verified at base). | `KdRecTop`/`KdCancel`/`KdDbgInf`/`KdCloseAl` change-only records. | None (gap) — no runtime row; host/pinned-layout evidence only. |
| Q23 | **CI2/CI3 return SUCCESS for unsupported interrupt types** — verdict `{1,2,3,5,11}`, else `STATUS_NOT_IMPLEMENTED` (ACT T-g N8). | **LANDED-MAIN (equivalent)** (`KdCiUns` `dxgk.rs:3550,3618`). Cited `a0af39f` on no branch. Zero `KdCiUns` in liverun1 gate-1 ring. | `KdCiUns` presence; `CtrlInt`/`CtrlInt2` records. | None (gap). |
| Q24 | **`PresentDisplayOnly` bad-args fake SUCCESS** (null source, BPP≠4, null arrays) → INVALID_PARAMETER (ACT T-d P6). | **LANDED-MAIN** (`KdPresBad` `vidpn.rs:781,785`) but **KMDOD-only, unreachable on full-WDDM**. | `KdPresBad`. | None (unreachable on the hang adapter). |
| Q25 | **`SetVidPnSourceAddress` flags ignored** — `FlipImmediate` (bit1, not advertised) / `SharedPrimaryTransition` fake-accepted → refusal (ACT T-d S2/S3). | **LANDED-MAIN** (`KdFlipFl` `dxgk.rs:2928`). Caps `FlipIndependent` bit4 (0x1) still **OPEN** — see Q31. | `KdFlipFl` absent = expected (dxgkrnl sends neither); presence + modeset failure ⇒ downgrade to log-only. | None dedicated (gap): ACT VM-5 has **no row** in `VM_RUN_OBSERVATIONS.md`. |
| Q26 | **MPO3 multi-plane fake-accept** (`flip_primary` metadata OK for PlaneCount≠1) → `INVALID_PARAMETER` (G6-8; caps already `max_planes=1`). | **LANDED-MAIN** (`SetSrcMpo` `dxgk.rs:3086`). | `SetSrcMpo` records. | None (gap). |
| Q27 | **`CommitVidPn` ignores `MonitorConnectivityChecks`** — always SUCCESS; MCC_ENFORCE+disconnected must return `INVALID_VIDPN_TOPOLOGY` (ACT-R7 = SETVIS OPEN). | **OPEN-latent**, equivalent today (primary child structurally always Connected). Faithful check needs path enumeration from opaque handle. **Do not** implement the retracted P-GLM-15 address-latch predicate (deadlocks clean boot, SETVIS L7) — contradiction C4. | Pre-existing `KdCommitF` (raw flags) + `KdCommitR(affected,flags,mcc,ready)` (`ready` is DATA, never a gate). | None dedicated (gap). |
| Q28 | **Submits with undecodable private data / unknown channel complete fences, drop GPU work silently** (`SubOth`, `HwNoCh`; ACT-R5). Invalid own-envelopes fail closed (correct). Disposition G6-8: unchanged (error ⇒ device-lost cascade, worse). | **OPEN by design** (submit lane). `HwNoCh`×2 already seen in a retained guest ring per HANDOFF. | `SubOth` (`dxgk.rs:6458`), `HwNoCh` (`:6527`). Mass `INVALID_PARAMETER` device errors ⇒ envelope skew instead. | None (gap). |
| Q29 | **Caps over-advertise beyond flip**: `SchedulingCaps=0x1d` PreemptionAware + 6-engine topology vs untested preempt/TDR; node-count stories disagree (DRIVERCAPS 6 / PhysicalAdapterCaps 4 / `AMPERE_WDDM_NODES` 8) (CAPS-H3/H4 = ACT-R8). Plan: mask unproven bits/nodes. | **OPEN** plan-only (`rmapi/mod.rs:1878-1884` values unchanged at base). | `DdiQDEG`, `HwNoCh`/`SubOth` for out-of-table nodes. | Partial: **R-2** (Q30 mask behavior only). Preempt-completion has no row (gap). |
| Q30 | **`QueryDependentEngineGroup` u32-truncated mask** (node≥32 ⇒ 0, upper half untouched) → u64 self-bit (DDI R-2). | **LANDED-MAIN** (`dependent_node_mask` `submit_model.rs:1744`; `DdiQDEG` `dxgk.rs:3739,3743`). | `DdiQDEG(node,engine,mask)` per query. | **R-2** (first run). |
| Q31 | **`FlipCaps` bit4 `FlipIndependent` = 0** though WDDM 1.3+ "must set" **[D]**; 0x12 untested (FlipCaps=0 start trap) (ACT S4). | **OPEN candidate.** READ-ONLY caps-only boot defined. | Adapter start outcome (no `CM_PROB_FAILED_POST_START`); no klog tag named. | **VM-1** (dedicated caps-bit-only boot; abort ⇒ revert 0x2). |
| Q32 | **`DxgkDdiDispatchIoRequest` blind `NOT_SUPPORTED`** — reads nothing, no evidence which `IOCTL_VIDEO_*` arrive (DDI R-3). | **OPEN**. Status itself is an honest defined error; next step is IoControlCode evidence logging (display lane). | **None today** (handler `dxgk.rs:2483` logs no code — gap). | None (gap). |
| Q33 | **Bugcheck-time display stubs**: `system_display_enable` (`NOT_SUPPORTED`, misreports connected primary) / `system_display_write` empty (DDI R-5, rank corrected *down* from activation). | **OPEN docs-only** (gate-5/KMD-lead). Not an activation hypothesis. | None. | None (gap; bugcheck runs only). |
| Q34 | **`UpdateActiveVidPnPresentPath` rotation/path unprogrammed**, SUCCESS+log; status blocked on unpinned `STATUS_GRAPHICS_PATH_NOT_IN_TOPOLOGY` numeric (DDI #10). | **OPEN**. | `KdUpdPath(src,tgt,0,0)` (`dxgk.rs:3464`, first two fields pinned). | None (gap). |
| Q35 | **WARP↔KMD contract gaps**: only four MSCB shapes answered, rest `NOT_SUPPORTED`; historical `ForeignEs` creation-retry churn (UMD-H6 — errors, not hangs, per source). | **OPEN** (future WARP shape ⇒ creation retry loop, not wedged fence). | `ForeignEs` / `WarpEsc` counts. | None (gap). |
| Q36 | **Baseline-scaffold UMD hazards** (UMD-H7): unconditional 18-slot DXGI 1.3 fill, `ddi_stub` S_OK without writing outputs, 4-device registry cap. | **OPEN-latent**, moot under warp-delegate/no-UMD. *Partially superseded*: QueryGetData hazard mitigated by CAPS P1-41 latch (Q37). | None klog (UMD-internal). | None (gap). |
| Q37 | **UMD async-query honesty** (CAPS P1-41): `QueryGetData` latch (`S_FALSE` pending / `S_OK` zeroed / `E_INVALIDARG` closed), `ResourceIsStagingBusy`=FALSE always. | **LANDED-MAIN** (`query_latch_never_blocks_and_fails_closed` `ddi_state.rs:888`; `device.rs:262`). | None klog (host tests `query_latch…`, `fuzz_query_paths…`). | None (gap). |
| Q38 | **Child-status flap** (SETVIS-H4): **negative result** — uid `0x100` structurally always Connected, no clearing path. | **SETTLED-a-priori / observational only.** Reopen iff DISC grows. | `QcsC(total,conn,disc,otherUid)` (`dxgk.rs:2641`); DISC must stay 0. | None dedicated (gap) — SETVIS decision table. |
| Q39 | **Perf-poll hazards** (ACT-R9): QAI types 24/25 flush klog file every 25 polls (<400), one-shot `DbgBreakPoint` at poll 12 with debugger. | **OPEN-minor** (latency smell, diagnostics). Unhandled QAI types → honest `NOT_SUPPORTED` (fallback to blit presents — acceptable). | QAI type 24/25 poll records. | None (gap). |
| Q40 | **`QueryVidPnHWCapability` word-0 deviation** (ACT G6-9): resolved as correct steady state (set bit = emulation; EVO-native ⇒ 0), now derived by tested pure verdict. | **LANDED-MAIN / RESOLVED** (`vidpn_hw_capability_word` `dxgk.rs:7650`), no behavior change. | None needed. | None (gap; not a runtime question). |
| Q41 | **`MONITORED_FENCE_SIGNALED` never raised as interrupt** (DWM rank 4; CAPS-H3 submit-to-hwqueue GPU-dependent). | **OPEN-conditional**: only bites on hw-queue present path — now refused at Present (Q7), but Create/SubmitHwQueue still SUCCESS into GPU-dependent semaphore completion. Legacy path unaffected (would TDR, inconsistent with signature — hence last). | `PresHwQ==0` exonerates present path; **no exact monitored-fence tag in source docs** (gap). | **VM-2** (reachability half only). |

`GtActPrb` (GET_ACTIVE probe) retires **none** of the rows above — by its
own spec it does not prove scanout/vblank/training
(`VM_RUN_OBSERVATIONS.md:240-242`). The **klog-retention** row gates every
row: hash-verified capture before ring wrap (`KLOG_CAP=16384`), else
first-run rows (notably Q14/Q15/Q30) become unobservable, never reconstructed.

## Contradictions between source docs (marked, not silently resolved)

- **C1 — Software-timer direction reversal (the big one).** `DWM_SESSION_MODEL.md:51`
  fix (1) and `CAPS_HANDSHAKE_AUDIT.md:134-139` proposal would *start/drive*
  flip completion from the 60 Hz software vsync timer. `PRESENT_HANG_AUDIT.md:7,11-13`
  and `SETVIS_LOOP_ANALYSIS.md:19,44` record the opposite landed direction:
  timer-driven full-WDDM `CRTC_VSYNC` (constant `0x1000`) **removed**, synthetic
  events forbidden, hardware-sourced vblank (Q1) is the only acceptable fix.
  The DWM/CAPS timer fixes as written must not be implemented.
- **C2 — `DisplayDetectControl` verdict flipped.** `DDI_STUB_TRIAGE.md:51` (R-1)
  and `VM_RUN_OBSERVATIONS.md:66-79` (row R-1) expect poll *refusal* to be
  tolerated. liverun1 **[VM-as-recorded]** proved refusal breaks init
  (`CM_PROB_FAILED_POST_START`); landed verdict is accept (Q14). The
  `VM_RUN_OBSERVATIONS.md` R-1 row's success/failure cells are stale/inverted.
- **C3 — PRESENT doc lags main code.** `PRESENT_HANG_AUDIT.md:13,19,23`
  (no CRTC_VSYNC path, ISR returns 0, completions dropped) vs base code
  `dxgk.rs:7121-7175` (ISR claim+notify+QueueDpc, DPC drain seats). Both are
  partly true at different layers: notify *plumbing* landed, ProgramFlip
  *enabling* still deny-by-default (Q1/Q9). Trust code + this queue over the
  doc's present tense.
- **C4 — Fail-closed `CommitVidPn` wording collision.** `SETVIS_LOOP_ANALYSIS.md:7-9`
  retracts gating commit SUCCESS on a pre-latched address (deadlocks clean
  boot). `ACTIVATION_FAILURE_AUDIT.md:150` (B1) recommends
  `INVALID_VIDPN_TOPOLOGY` for a *gate-denied arm*. Different predicates
  (MCC topology validity vs address latch) — implementable only as the former.
- **C5 — `PresentToHwQueue` disposition, three ways.** Validate-empty-packet
  (PRESENT L39) vs complete-via-gate (CAPS L153) vs refuse-all-off-table
  `NOT_SUPPORTED` (ACT G6-8, landed Q7). Main chose the third; VM-2 is the
  arbiter, revert condition defined there.
- **C6 — `QueryCurrentFence` premise stale.** SETVIS-H3/DWM-rank-3 describe
  constant-0 as current; ACT L39 + PRESENT L7 + base code (`dxgk.rs:7499`)
  show tracked-fence return landed (Q5).
- **C7 — UMD stall-vector scope.** `CAPS_HANDSHAKE_AUDIT.md:115-123` (H5):
  no UMD-side wait exists; only stall vector is CAPS-H1/Q10. `UMD_HANG_AUDIT.md:100-109,154-156`
  (H4/H7): scaffold success-without-submission and unwritten-output stubs make
  the *runtime* block/spin-retry. Both true at different layers (UMD code
  never waits; its success lies induce runtime waits). Q37 supersedes H7's
  QueryGetData instance specifically.
- **C8 — Visibility SUCCESS semantics.** DWM model: TRUE without latched
  address is rejected (stall). DDI reality (SETVIS L15, ACT L55): TRUE 0..3
  returns SUCCESS, mirror is log-only. The model stall is real for DWM's wait,
  but the DDI status is intentionally metadata-true bookkeeping — not a stub bug.
- **C9 — Same-boot coherence of Q6 vs Q1 signature.** UMD-H1 (first
  `GetScanLine` deadlocks its caller forever) cannot be true of the *same
  build/boot* that produced 29,920 `SetVis` iterations — the loop kept
  running. Either different builds, or that boot never called GetScanLine on
  the wedged thread/process. Q6 is landed regardless; do not cite it as the
  cause of the recorded 29,920-loop boot without build identification (Q8).
- **C10 — Triage self-overlap.** `DDI_STUB_TRIAGE.md:21` implements #6–#8
  (P-GLM-18) while `:25-27` still lists #6/#7 as remaining stubs; `:49`
  re-rank resolves (#6/#7 done). Similarly `display_detect_control` appears as
  benign SUCCESS-noop (`:37`), then refuse (`:51`), then accept (Q14).
  Read only through the re-rank + ACT VM-3.
- **C11 — `KdVsync` discriminator weakness.** `VM_RUN_OBSERVATIONS.md:102`
  names `KdVsync` highlights as CRTC_VSYNC evidence; at base the tag records
  the display-only timer (`vsync.rs:86`). Q1 scoring must use
  PhysicalAddress-bearing notify records, not `KdVsync` counts alone.

## Coverage gaps (probe run will not retire these without new rows)

No `VM_RUN_OBSERVATIONS.md` row exists for: Q3, Q4, Q5, Q10, Q11, Q13, Q16,
Q17, Q18, Q19, Q20, Q21, Q22, Q23, Q24, Q25 (ACT VM-5 unrowed), Q26, Q27,
Q28, Q29-preempt, Q32, Q33, Q34, Q35, Q36, Q37, Q38, Q39, Q40. Of these,
Q4/Q5/Q38 already have exact one-run discriminators in
`SETVIS_LOOP_ANALYSIS.md:44` — cheapest wins if rows are added. Q16/Q20/Q32
have **no counter at all** today; scoring them needs instrumentation first.

## Source-to-queue map

- `DWM_SESSION_MODEL.md` ranks 1–4 → Q1, Q2, Q5, Q41 (rank-4 conditionality preserved).
- `SETVIS_LOOP_ANALYSIS.md` H1–H5 → Q4, Q3, Q5, Q38, Q4/Q3 cadence (`SetVisI`/`SetVisE`).
- `UMD_HANG_AUDIT.md` H1–H7 → Q6, Q7, Q8, Q8, Q11, Q35, Q36.
- `CAPS_HANDSHAKE_AUDIT.md` H1–H5 + P1-41 → Q10, Q1, Q41/Q29, Q29, Q36/Q37, Q37.
- `PRESENT_HANG_AUDIT.md` F1–F7 → Q1 (F1–F3, F7), Q7 (F4), Q9 (F5–F6).
- `ACTIVATION_FAILURE_AUDIT.md` R1–R9, VM-1–5, T-d/T-g, init-fatality → Q1, Q12, Q13, Q4, Q28, Q7, Q27, Q29, Q39, Q31, Q7, Q14, Q30, Q25, Q15, Q23, Q9, Q40.
- `DDI_STUB_TRIAGE.md` implemented + R-1–R-5 → Q22, Q14, Q30, Q32, Q20, Q33.
- `BLOCKING_CALLS_AUDIT.md` ranks 1–15 → Q16, Q17, Q19, Q18, Q20, Q21.

Live behavior (`[VM]`/`[H]`) remains UNVERIFIED by this consolidation. UNVERIFIED.
