# VM-run observation list (consolidated) [A]

**[A]** Hand-written consolidation of every runtime observation promised
by prior audits/lane docs, so one guest run can be scored against all
of them from a single klog capture. No item below is verified by this
doc; each becomes evidence only when a run actually records it.
Source docs are cited per row (lane-only sources by commit, since they
may not be on main yet). Evidence rule for recording results: runtime
outcomes from a disposable guest VM are **[VM] only — never [H]**
(`[H]` is reserved for bare-metal execution, which none of these runs
is). Static/model expectations remain **[A]**, public-contract
derivations **[D]**.

How to use: before a run, copy the rows assigned to that run (last
column) into the HANDOFF entry; after capture, fill each row's success
or failure cell from the klog counters named. Capture method for every
row: the hash-verified on-guest klog copy per `docs/VM_RUN_PROTOCOL.md`
(`tools/vmrun/collect_hang_evidence.py`, then
`tools/analyze_vm_run.py --expect <change-id>` +
`tools/klog_summary.py`), or KD reads where a row says so.

Run classes used below:

- **First read-only run** — gate-1-classified read-only probes only
  (no modeset, no flip arm, no vblank source). Safe to collect at
  every boot.
- **Activation run** — first boot/sign-in with the adapter enabled
  (desktop visible); still no flip completion claimed.
- **Flip run** — a later run with the gate-5/6 hardware-vblank chain
  armed and flips/proven events flowing.
- **Reset drill** — a flip run in which a TDR/reset +
  RestartFromTimeout cycle is deliberately exercised.

## Observations

### VM-1 — `FlipIndependent` caps bit4 (0x1 → 0x12)

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` (VM-run observational
  items, errata revision @`e316a38`).
- **Counter/field:** adapter start outcome (no `CM_PROB_FAILED_POST_START`);
  DWM composition behavior on independent-flip requests through the
  metadata path. No klog tag is named by the source.
- **Success:** adapter starts OK with only caps bit4 changed and DWM
  tolerates independent-flip requests.
- **Failure:** start failure, bugcheck, or TDR within the first boot →
  revert caps to `0x2` (known-good per VM #153) and do not retry
  without new evidence.
- **Evidence:** `[VM]` for the boot outcome only.
- **Run:** dedicated read-only candidate boot (caps-bit-only build),
  not the gate-1 probe run.

### VM-2 — `PresentToHwQueue` `STATUS_NOT_SUPPORTED` effect

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` (errata VM-2).
- **Counter/field:** `PresHwQ` klog record count (path reached?);
  fallback evidence from `DxgkDdiPresent` records.
- **Success:** dxgkrnl/DWM falls back to `DxgkDdiPresent` (frames
  compose) or surfaces present failures visibly (app errors, no hang).
- **Failure:** bugcheck `0x119`, device-lost storm, or DWM crash loop
  correlated with `PresHwQ` records → revert to the previous
  SUCCESS-drop pending contract clarification. `PresHwQ == 0` means
  the hw-queue present path was never reached (observation vacuous).
- **Evidence:** `[VM]`.
- **Run:** next approved run carrying G6-8 (flip run class).

### R-1 — `DisplayDetectControl` poll refusal

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` (errata VM-3 / R-1).
  (Distinct from finding R1 below.)
- **Counter/field:** `KdDetCtl` klog records (polls actually arriving?).
- **Success:** dxgkrnl tolerates the documented
  `STATUS_INVALID_PARAMETER` for poll requests under AlwaysConnected
  (HpdAwareness never enables polling); activation and DWM
  composition unaffected.
- **Failure:** adapter start failure or monitor-loss/DWM loop
  correlated with `KdDetCtl` → revert the entry guard to the previous
  unconditional SUCCESS and re-open the contract question.
- **Evidence:** `[VM]`.
- **Run:** first run (errata: "OBSERVE ON FIRST RUN").

### R-2 — `QueryDependentEngineGroup` u64 mask

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` (errata VM-4 / R-2).
  (Distinct from finding R2 below.)
- **Counter/field:** `DdiQDEG` klog records: (node, engine, mask) per
  query.
- **Success:** TDR/reset behavior unchanged for node ordinals 0..7
  (self-bit mask previously truncated to the same low bits).
- **Failure:** reset storms, under-broad resets (dependent engine left
  wedged), or over-broad resets correlated with `DdiQDEG` → revert to
  the previous u32 write pending dependency evidence.
- **Evidence:** `[VM]`.
- **Run:** first run (errata: "OBSERVE ON FIRST RUN").

### R1 — hardware vblank / flip completion exists (activation finding R1)

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` finding R1 (main
  revision): `FlipOnVSyncMmIo` bit1 advertised obliges
  `CRTC_VSYNC` notify + `NotifyDpc` at the following vsync `[D]`;
  pre-gate-5 the handler never notifies and the raster is frozen.
- **Counter/field:** `SetVisN` records (TRUE vs FALSE counts);
  CRTC_VSYNC notify records (`KdVsync` highlights in the evidence
  bundle); GetScanLine divergence (`ScanDiv` transition records,
  scanline repeats); flip completion records (`ScrC`/`PresFl` class
  tags via `analyze_vm_run.py`).
- **Success:** at least one proven-address CRTC_VSYNC notify, flips
  completing, `SetVisN` visible=TRUE appearing; scanline advances
  across queries.
- **Failure (the known pre-gate-5 signature):** `SetVisN` flood with
  zero TRUE, frozen scanline, no vblank notifies — record as the
  failure cell, not as a new mystery.
- **Evidence:** `[VM]`.
- **Run:** flip run only. On the first read-only run the failure cell
  is the expected state, not a regression.

### R2 — foreign-allocation sizing vs UMD mapping (activation finding R2)

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` finding R2 (remembered
  `[VM]` dumps: `ucrtbase!memset` AV at a page-aligned address in
  shell processes).
- **Counter/field:** kernel `ForeignAl` klog sizes (private-data
  dword 6 sizing, build #162 change) compared against the UMD-side
  map extents from the faulting process dump; WER Application Error
  records for `explorer.exe` / `StartMenuExperienceHost.exe`.
- **Success:** kernel-sized extents >= UMD-consumed extents frame by
  frame; no memset AV at a page boundary in the first minutes after
  sign-in.
- **Failure:** repeat `0xc0000005` in `ucrtbase!memset` at a
  page-aligned address with the kernel extent smaller than the
  rasterizer demand in the same window.
- **Evidence:** `[VM]` (dumps are guest evidence, never `[H]`).
- **Run:** activation run (first post-sign-in window).

### K3 — QueueDpc-before-TRUE (mutation-review survivor)

- **Source:** `docs/FUZZ_SUITE.md` "Mutation-round survivors without a
  host oracle" @`64f5701` (lane commit; section K3).
- **Counter/field:** `DpcRuns` klog tag (runs per claimed interrupt;
  also ring dropped / retired / divergence per
  `docs/VBLANK_KERNEL_WIRING_SPEC.md` §10.4); retired-flip counters
  (`FlipTokR` class) advancing after claims.
- **Success:** `DpcRuns` increments exactly once per claimed
  interrupt, retired flips advance after claims, ring-dropped == 0.
- **Failure:** claims with no `DpcRuns` increment (retraces stranded
  in the handoff ring — the mutant shape), or divergence > 0
  (quantify, do not guess).
- **Evidence:** `[VM]`.
- **Run:** flip run (ISR/DPC active). Meaningless on read-only runs.

### K4 — A6 proof-chain re-arm after TDR

- **Source:** `docs/FUZZ_SUITE.md` (K4, @`64f5701`).
- **Counter/field:** `HwVblank` accepted increments (klog `HwVblank`
  accepted/last-ts/shed/gate-denied fields, spec §10.4) before vs
  after ResetFromTimeout + RestartFromTimeout; flips retiring via
  the proven path after restart.
- **Success:** accepted count resumes incrementing after restart and
  flips retire again.
- **Failure:** accepted flatlines after restart (proof chain left
  disarmed behind a reopened flip chain).
- **Evidence:** `[VM]`.
- **Run:** reset drill (flip run with a TDR/reset cycle). Never
  attempt on the first read-only run.

### OQ-C4 — arm-time inherited scanout address

- **Source:** `docs/VBLANK_KERNEL_WIRING_SPEC.md` §10.5 OQ-C4
  (@`a86dfd8`) and `docs/ACTIVATION_FAILURE_AUDIT.md` errata row N4:
  admission refuses `expected_address == 0` (`AddressUnset` sheds);
  the arm-time inherited/firmware scanout address is NOT latched (no
  verified register offset), so nothing notifies before the first
  `SetVidPnSourceAddress`, by design (fail-closed, C-4).
- **Counter/field:** every CRTC_VSYNC notify record's
  PhysicalAddress field in the klog capture; ordering vs the first
  `SetVidPnSourceAddress` record.
- **Success:** zero notifies carry PhysicalAddress == 0, and no notify
  precedes the first address program.
- **Failure:** any 0-address notify (contract breach, row N4/C-4), or
  a DWM hang whose onset klog order shows the wait starting before
  any address program (the case OQ-C4 would need the inherited
  address for).
- **Evidence:** `[VM]`.
- **Run:** first flip run (arming happens there; read-only runs
  cannot observe it).

### N3 — same-round late-DMA gap

- **Source:** `docs/ACTIVATION_FAILURE_AUDIT.md` errata row N3
  (status Partial): DMA completions are notified before CRTC_VSYNC
  in the same round for deferred entries, but a DMA completion
  arriving after the ISR already notified CRTC in the same round is
  not reordered; dxgkrnl tolerance is unverifiable offline.
- **Counter/field:** per-round klog ordering of DMA-completion
  notifies vs CRTC_VSYNC notifies (same ISR round markers/tags in
  the capture).
- **Success:** zero rounds with CRTC notified before a same-round DMA
  completion — or occurrences recorded with no resulting hang
  (tolerance evidence, counted, not assumed).
- **Failure:** hang/instability correlated with late-DMA rounds in
  the same capture window.
- **Evidence:** `[VM]`.
- **Run:** flip run with submitted DMA work in flight (not read-only).

### flip_refused accessor

- **Source:** `docs/VBLANK_KERNEL_WIRING_SPEC.md` §10.4 (@`a86dfd8`);
  accessor `vblank_chain::flip_refused(state)`
  (`kernel-wddm/src/vblank_chain.rs`, atomic counter incremented in
  `drain_one` on every flip-chain refusal / head mismatch).
- **Counter/field:** `flip_refused` value vs the refusal/mismatch
  records in the same klog capture. Caveat from the spec: the counter
  is in-state and **not yet emitted to klog** ("the evidence path
  reads it through the accessor") — read it via KD over the adapter
  state, or via the forthcoming klog revision, and say which.
- **Success:** counter advances exactly on the logged refusals —
  no silent swallows (refusals in log with flat counter), no phantom
  refusals (counter advances with no corresponding log record).
- **Failure:** either mismatch direction; record both counts.
- **Evidence:** `[VM]` (KD read in guest is still guest evidence).
- **Run:** any flip run exercising `drain_one` refusals (mismatched
  proven events or mode-change flushes make this likely).

### GtActPrb — GET_ACTIVE probe counters (first read-only run)

- **Source:** `docs/FIRST_VM_RUN_PROPOSAL.md` §(a) @`644f9d9` (lane
  doc): 8 calls of `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE (0x73010c)`,
  heads 0–3, R570 16-byte variant first then R620 20-byte variant,
  no retries; bounds 50 ms/call, 5 s whole probe.
- **Counter/field:** 8× `GtActPrb` klog records (format/head/
  reply-len/status, displayId, staleSorIndex, decoded flag) + raw
  `nvwin_klog.txt`.
- **Success interpretations:** 16 B `NV_OK` + 20 B `0x1f` → R570
  variant supported (H1); both `NV_OK` → size exonerated (move to
  H2/H4/H5 per proposal); any status outside
  {`0`, `0x1f`, `0x3a`, `NV_ERR_NOT_SUPPORTED`} or a timeout is a
  stop per the proposal's abort conditions, not a retry.
- **Failure:** both variants error (`0x1f`) → record and stop (RPC
  relay / object / support question); bugcheck/TDR/hang or any
  non-`0x73010c` control issued → proposal aborted.
- **Evidence:** `[VM]` for the G1-B1 outcome and raw reply bytes;
  explicitly does NOT prove scanout, vblank, training, or any 5a
  authorization.
- **Run:** first read-only run only (gate-1-classified probe,
  `docs/GATE1_RM_CONTROL_AUDIT.md`).

### Klog retention (applies to every row above)

- **Source:** `docs/VM_RUN_PROTOCOL.md` (collect + retention
  procedure) and `kernel-wddm/src/klog.rs` (fixed ring:
  `KLOG_CAP = 16384` entries, oldest overwritten on wrap;
  high-frequency display-apply/noisy tags capped at 10 records so
  rare records survive).
- **Counter/field:** `klog_summary.py` / `analyze_vm_run.py` output
  on the copied capture (tag counts, first/last records, identical-run
  maxima); SHA-256 of the copied `nvwin_klog.txt` vs the guest-side
  hash.
- **Success:** hash-verified copy taken before the ring wraps;
  first-boot records (GtActPrb, R-1/R-2 tags) still present in the
  capture; analysis run against that copy (`--expect <change-id>`).
- **Failure:** hash mismatch (torn copy — recapture, do not analyze),
  or ring already wrapped (earliest records lost; first-run rows
  become unobservable and must be recorded as such, never
  reconstructed).
- **Evidence:** `[VM]` for anything read from the capture.
- **Run:** every run; capture promptly after the run window, before
  the next boot overwrites post-reboot ring state.

## Recording checklist per run

1. Copy the rows for the run class into the HANDOFF entry before
   the run; fill success/failure cells after capture.
2. Tag every runtime claim `[VM]`; never `[H]` from a guest run.
3. Record the klog capture path + SHA-256 and the change-id given
   to `analyze_vm_run.py` alongside the cells.
4. A row whose counter never appears is recorded as "not reached"
   (e.g. `PresHwQ == 0`), which is itself the observation — do not
   convert absence into a pass.

Live behavior (`[VM]`/`[H]`) is UNVERIFIED by this consolidation;
it only indexes where each promised observation lives. UNVERIFIED.
