# SetVidPnSourceVisibility Retry-Loop Analysis [A]

**[A]** Source-only analysis (`kernel-wddm/src/dxgk.rs`, `kernel-wddm/src/dxgk/kmdod/{vidpn,present_gate,vsync}.rs`, core `display/{present_model,child_model}.rs`) against public Microsoft Learn contracts (`[D]`). No VM or hardware claim is made here. Guest evidence supplied by the orchestrator: `SetVisN` total 0x74e0 (29,920 calls, every one `visible=FALSE`), 133 `FlipVis` rows all `req=0`, explorer.exe Application Hang (1002), no TDR/bugcheck. **[A]** This revision (P-GLM-16) retracts the P-GLM-15 fail-closed `CommitVidPn` proposal and replaces it with observability only; no DDI status is changed. **[A]**

## Why P-GLM-15's fail-closed commit was wrong [D]

**[D]** `DxgkDdiSetVidPnSourceAddress` remarks: the function "*is called only with primaries that fit with the currently committed video present network (VidPN) topology*" — i.e. dxgkrnl calls `DxgkDdiCommitVidPn` first and only afterwards issues `SetVidPnSourceAddress` / `SetVidPnSourceVisibility` for the committed sources. A commit predicate requiring a pre-latched scanout address therefore deadlocks a clean boot: the first commit fails, no address can ever be set, no later commit can succeed. **[D]**

**[D]** `DxgkDdiCommitVidPn` is a topology-validity statement, not a flip-address check. `DXGKARG_COMMITVIDPN` (Microsoft Learn): `AffectedVidPnSourceId` selects one source or `D3DDDI_ID_ALL` ("the entire new VidPN must be made active or the entire current VidPN must remain active" as a single transaction); `MonitorConnectivityChecks` = `D3DKMDT_MCC_ENFORCE` requires leaving the active VidPn in place and returning `STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY` only when a video output in the new topology has no monitor connected, while `D3DKMDT_MCC_IGNORE` allows activating without the check. The function page: returns `STATUS_SUCCESS` on success, otherwise "an appropriate NTSTATUS code such as STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY". `DXGKARG_COMMITVIDPN_FLAGS`: bit 0 = `PathPowerTransition`, bit 1 = `PathPoweredOff` (both FALSE during regular activity). **[D]** Our handler records the raw flags (`KdCommitF`) and always returns SUCCESS today; faithfully enforcing MCC would need path/target enumeration from the opaque functional-VidPn handle, which this codebase does not expose — recorded as OPEN below, status unchanged. **[A]**

**[D]** `DXGKARG_SETVIDPNSOURCEVISIBILITY` has exactly two members — `VidPnSourceId` and `Visible` (BOOLEAN); there is no Flags/BlankSource member to read. `Visible=FALSE` means "stop scanning the source's primary surface", with the requirement that "*a VSync signal should be generated even if a call … sets Visible to FALSE*". **[D]**

## What our handlers do today [A]

**[A]** `dxgk_ddi_set_vid_pn_source_visibility` returns the `DisplayEngine::set_visibility` status: SUCCESS for source ids 0..3 (TRUE or FALSE), `INVALID_PARAMETER` for any id ≥ 4 — which includes `D3DDDI_ID_ALL` (0xFFFFFFFF). The presenter-model mirror (`present_gate::note_visibility`, `FlipVis` log) is log-only and never decides the status; pre-P-GLM-16 nothing latched `programmed_address`, so the mirror rejected every TRUE with `NullAddress` while the DDI still returned SUCCESS. **[A]**

**[A]** `dxgk_ddi_query_child_status` answers Connected for the primary child uid (`child_uid(0)` = 0x100) unconditionally and Disconnected for other uids; `heads[0].connected` is set true at `DisplayEngine::init_zeroed` and no code path in the tree clears it. The answers therefore cannot flap for the primary uid in the current code. **[A]**

**[A]** The 60 Hz software vsync timer (which calls `DxgkCbNotifyInterrupt`) is started only from `dxgk_ddi_control_interrupt2` with interrupt type `DXGK_INTERRUPT_CRTC_VSYNC` (3). The v1 `dxgk_ddi_control_interrupt` handler mirrors the enable into `present_gate`/`wddm_state` but never starts the timer. The `SetVidPnSourceAddress` flip path likewise never reports a CRTC_VSYNC completion (the only `DxgkCbNotifyInterrupt` uses are DMA completion and the vsync timer callback), although the Learn contract for MMIO flips requires reporting the effective scan address via `DxgkCbNotifyInterrupt` + `DxgkCbNotifyDpc`. **[A]** **[D]**

## Ranked hypotheses for ~29,920 × SetVisibility(FALSE) [A]

**[A]** H1 — **Blanking an out-of-range source id fails, so dxgkrnl retries the blank forever.** If dxgkrnl blanks with `VidPnSourceId = D3DDDI_ID_ALL` (documented for `CommitVidPn` [D]; for this DDI the struct/function pages do not mention `D3DDDI_ID_ALL` — UNVERIFIED which ids arrive), our handler returns `INVALID_PARAMETER` and dxgkrnl never gets confirmation the source is blank. Test in one run: `SetVisC` FAll bucket (source = 0xFFFFFFFF, FALSE) growing while F0/F1 stay flat. **[A]**

**[A]** H2 — **VSync starvation stalls every present, so dxgkrnl blanks and retries.** If dxgkrnl enables CRTC_VSYNC through the v1 `ControlInterrupt` (guest `CtrlInt` records show the type; `CtrlInt2` records show the v2 path), our timer never starts, no vsync is ever generated (contrary to the [D] requirement above, including while invisible), flip/present completion never retires, and the next cycle begins by blanking the source again. Test: `CtrlInt` type-3 enables present with no `CtrlInt2` type-3; `SetVisI` gap buckets concentrated at a timeout/vsync cadence instead of a tight spin. **[A]**

**[A]** H3 — **Present/fence stall in the KMD-lead lane** (`QueryCurrentFence` always returns 0; noted in TASKMGR_GPU_TELEMETRY.md). DWM cannot retire presents against a never-advancing fence and dxgkrnl cycles blank/commit. Test: present-call counts in the same run vs `SetVisE` CommitTotal/total ratio. **[A]**

**[A]** H4 — **Child-status flap.** Weakened a priori: our answers are structurally stable for uid 0x100 (see above) and stable-Disconnected for other uids. Settled by `QcsC`: DISC must stay 0 while CONN grows for a stable child; OTHERUID shows whether dxgkrnl polls non-primary children at all. **[A]**

**[A]** H5 — **Cadence discriminator (applies to H1–H3).** `SetVisI` inter-call gap buckets (all calls): `<1ms` = tight retry spin, `1–16ms` = vsync-paced (60 Hz = 16.7 ms), `17–100ms` = short-timeout retry, `>100ms` = long-timeout/TDR-paced retry. `SetVisE` CommitTotal vs total shows whether each blank is paired with a commit. **[A]**

## Instrumentation added (P-GLM-16, statuses unchanged)

**[A]** All counters are cumulative atomics snapshotted periodically; nothing below alters any return value. `ControlInterrupt`/`CtrlInt2`, `KdCommitF`, `SetVisN` (every 32nd call) and `ChildStat` pre-exist and are unchanged. **[A]**

- `KdAddrGt(src, segment, model_err, 0)` — change-only, from `SetVidPnSourceAddress` on successful flip bookkeeping; proves whether/when dxgkrnl ever sets a source address after a commit (key excludes the raw address). **[A]**
- `KdCommitR(affected, flags, mcc, ready)` — change-only, from `CommitVidPn`; `ready` is DATA (latched nonzero address for the affected source, `D3DDDI_ID_ALL`→source 0), never a gate. First commit of a clean boot legitimately shows `ready=0`. **[A]**
- `KdUpdPath(src, tgt, 0, 0)` — change-only pinned first two fields of `D3DKMDT_VIDPN_PRESENT_PATH` (+0/+4 [D]) from `UpdateActiveVidPnPresentPath`. **[A]**
- `SetVisC(F_src0, F_src1, F_src2-3, F_ID_ALL)`, `SetVisD(F_other, T_src0, T_src1, T_src2-3)`, `SetVisE(T_ID_ALL, T_other, CommitTotal, total)` — every 1024 visibility calls, cumulative. **[A]**
- `SetVisI(gap<1ms, 1–16ms, 17–100ms, >100ms)` — cumulative inter-call gap buckets (KeQueryUnbiasedInterruptTime), with the same snapshot. **[A]**
- `QcsC(total, conn, disc, otherUid)` — every 1024 `QueryChildStatus` calls; conn/disc count CONNECTION-type answers only. **[A]**

**[A]** Decision table for the next guest run: FAll growing ⇒ H1 (fix: accept `D3DDDI_ID_ALL` in the visibility handler, KMD-lead decision); CtrlInt-without-CtrlInt2 vsync enables + no TRUE visibility ⇒ H2 (fix: start timer from v1 path and/or notify CRTC_VSYNC on flip); presents issued but fence frozen ⇒ H3 (KMD-lead QueryCurrentFence); DISC growing ⇒ H4 (child handling); TRUE counts appear only after `KdAddrGt` ⇒ the commit→address→visible order is healthy and the loop is downstream of visibility. **[A]**

## OPEN

- `STATUS_GRAPHICS_PATH_NOT_IN_TOPOLOGY` numeric value: documented name only in the sources fetched; the MS-ERREF page fetch truncated before the C01E03xx range. OPEN.
- `D3DKMDT_MCC_IGNORE` / `D3DKMDT_MCC_ENFORCE` numeric ordinals and path enumeration for a faithful MCC_ENFORCE check: the field is carried as raw `u32`; exact enum values OPEN.
- Whether dxgkrnl ever sends `D3DDDI_ID_ALL` to `DxgkDdiSetVidPnSourceVisibility`: the Learn struct/function pages do not say. UNVERIFIED until the `SetVisC` FAll bucket is observed on a guest.
- dxgkrnl's exact retry policy (which failure re-issues SetVisibility(FALSE), at what cadence): private scheduler behavior, inferred from guest counters only. OPEN.
- Live behavior on Windows (`[VM]`/`[H]`) remains UNVERIFIED. UNVERIFIED.
