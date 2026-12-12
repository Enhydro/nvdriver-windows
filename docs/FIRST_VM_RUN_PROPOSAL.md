# First user-approved VM run — consolidated read-only proposal

**Status: PROPOSED — NOT APPROVED. Nothing in this document authorizes
any VM, deploy, enable, or restart action. The user decides; the agent
acts only after explicit user approval of this exact scope.**

**Preconditions (all must hold before the run; if any fails, there is no run):**

1. The flip fix is verified and the deployed test image contains it —
   the adapter stays **deploy-gated on the flip fix** (standing user
   rule). No agent deploys, enables, disables, installs, or restarts
   anything; the operator/user performs all host/guest state changes.
2. The deployed image contains the KMD-side `GET_ACTIVE` probe call
   site (the G-ACC-4 codec variant is only the pure core half; the KMD
   call site must land separately — item (a) cannot run without it) and
   the KMD-side readback call sites for item (b) (KMD-lead wiring).
3. [Host-safety preflight](HOST_SAFETY_PREFLIGHT.md) passes on the host
   (read-only checks; abrupt-boot/passthrough state reviewed).
4. A [HANDOFF.md](../HANDOFF.md) run entry exists with the exact image
   SHA, selector file states, and this proposal's revision.
5. WinDbg/KDNET attached with automatic dump collection; the
   [read-only `wait_and_collect` poller](VM_RUN_PROTOCOL.md) is staged.
   Every test below is bounded by an explicit timeout.

**Landed-state ledger (2026-12-11, `[A]` static check vs main `1a26629`
and the unlanded adoption stack):**

- **Hardware vblank chain: LANDED on main** (G6-11/G6-11b/G6-11c =
  `87820ec`/`d7d2f4c`/`1a26629`, equivalent to the audited `a86dfd8`
  stack): ISR claim+notify, DPC drain, proven gate, flip-chain feed.
- **KMD adoption seats: NOT landed.** The adoption stack
  (`wt/kmd-g6-adopt`, rebased on `1a26629`) is pending the landing
  helper's full gate; precondition 2 is **not met** for the deployed
  image until it lands and a flip-fix image is built from it.
- **Item (a) GET_ACTIVE probe call site: PARTIAL.** A single-variant
  (20-byte R620) `SYSTEM_GET_ACTIVE` call site exists (head readback +
  connector probe, `AmpOutAct` records, heads 0–3); the dual-variant
  16 B/20 B `GtActPrb` probe as specified is **not wired**.
  Precondition 2 is not met for item (a) as written.
- **Item (b) readbacks: PARTIAL.** `DFP_GET_INFO`,
  `SPECIFIC_OR_GET_INFO`, `DP_GET_CAPS`, `SYSTEM_GET_SUPPORTED`,
  `SYSTEM_GET_NUM_HEADS`, and EDID call sites exist in the diagnostic
  probe; the native-AUX DPCD read path is **not wired** (Pi-K1
  ticket). The flush-on-probe-complete retention fix exists only in
  the unlanded adoption stack.
- **Flip-fix-verified image: NOT MET.** The installed image
  (`1f7a96e5`) contains no flip fix; no flip-fix image has been built
  or deployed. Standing user rule remains: only deploy with the flip
  fix. Precondition 1 is not met.
- **Preflight: NOT MET for a future run.** Last PASS was the 18:1x
  exception run; the host has rebooted since. Precondition 3 must
  pass fresh at run time.
- **KD: PARTIAL.** A `g`-only KD session from the exception run
  remains attached on the DbgBreakPoint-free installed image (no
  poll-12 halt observed); the run protocol's boot-break attach at
  the next guest boot is still required for a clean run record.

Evidence discipline: outcomes observed in the VM earn `[VM]` only —
never `[H]`. A failed/aborted item earns no tag beyond the abort record.

## (a) GET_ACTIVE 16-vs-20 probe (G1-B1 discriminator)

Spec: G5-7 `GET_ACTIVE_0X1F_ANALYSIS.md` (hypotheses H1–H6) and
`GET_ACTIVE_PROBE_STAGE.md` (exact stage). Summary for approval:

- **Exact operations:** `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE (0x73010c)`
  to the display-common object, heads 0–3, R570 16-byte variant first
  then R620 20-byte variant per head — 8 calls total, no retries.
  Fields: `subDeviceInstance=0`, `head`, `flags=0`.
- **Why read-only:** `GATE1_RM_CONTROL_AUDIT.md:15` classifies
  `0x73010c` as a read-only query; both variants differ only in request
  `paramsSize`. No `ASSIGN_SOR`, `DP_CTRL`, `DP_CONFIG_STREAM`, AUX
  write, EVO, scanout, or vblank arm.
- **Expected result per hypothesis:** 16 B `NV_OK` + 20 B `0x1f` → H1
  supported (R570 rejects 20-byte params; make the 16-byte codec
  explicit, then record the 5a "no boot display active" precondition);
  both `NV_OK` → size exonerated, move to H2/H4/H5; both `0x1f` →
  record and stop (RPC relay / object / support question).
- **Klog to capture:** 8× `GtActPrb` + raw `nvwin_klog.txt`. Per
  `GET_ACTIVE_PROBE_STAGE.md` §6 the codec packs four words: `a` =
  format(0=R570,1=R620)<<56 | head<<48 | reply_len<<32 | rm_status;
  `b` = displayId; `c` = staleSorIndex (R570/short = 0); `d` =
  decoded | expected_size<<8.
- **Abort conditions:** bugcheck/TDR/hang, any non-`0x73010c` control,
  any gate/kick file written, any status outside the documented set
  (`0`, `0x1f`, `0x3a`, `NV_ERR_NOT_SUPPORTED`), first call over
  budget, whole probe over 5 s, reply length outside 0..64.
- **Timeout bounds:** 50 ms per call, 5 s whole probe (RPC wrapper bound
  3 s). A timeout/error is a stop, not a retry.
- **Rollback/recovery:** none needed (no state changed); on guest
  distress, operator disables the adapter (Device Manager) or falls back
  to BasicDisplay, then collects dumps.
- **Earns `[VM]` for:** the G1-B1 outcome (H1 supported/weakened) and
  the raw reply bytes. **Does NOT prove:** scanout, vblank, training,
  or authorization for 5a (5a blockers per `GATE_ACCEPTANCE_AUDIT` stand).

## (b) Gate-5a input readbacks (DPCD / DFP info / EDID)

Pure-core seam: [GATE5_INPUT_READBACKS.md](GATE5_INPUT_READBACKS.md)
(`gate5_inputs` + `gate5_aux_read`, offline harness
`gate5a_probe_harness.rs` green). The VM run collects the exact eight
readbacks the builder consumes:

- **Exact operations (all reads, in order):** `DFP_GET_INFO (0x731140)`;
  `SPECIFIC_OR_GET_INFO (0x73028b)`;
  `DP_GET_CAPS (0x731369)` with the probed SOR index; native-AUX
  `DP_AUXCH_CTRL (0x731341)` `REQ_READ` requests for DPCD `0x000–0x00F`
  (+`0x090` FEC, `0x600` power) via `plan_dpcd_read`/`drive_aux_reads`
  chunking (≤16 B/req, bounded DEFER budget); `SYSTEM_GET_SUPPORTED
  (0x730107)`; `SYSTEM_GET_NUM_HEADS (0x730102)`; `SPECIFIC_GET_EDID_V2
  (0x730245)` base block.
- **Why read-only:** `0x731140`/`0x73028b`/`0x731369`/`0x730107`/
  `0x730102`/`0x730245` are read-only queries (gate-1 audit: none in
  `MUTATING_IDS`); `0x731341` is mutating-classified only for *write*
  requests — the driver emits `REQ_READ`+`TYPE_AUX` exclusively (no write
  builder exists; the harness pins the `cmd` word per call).
- **Expected result:** replies match the offline fixtures (source
  `maxLinkRate` 4 = HBR3 per the arbitrated OQ-G5IN-1 mapping; DFP QUAD
  lanes; sink HBR3x4 + post-LT bit; EDID 148.50 MHz 1080p60 DTD), or the
  builder's typed error names the divergence — either outcome is data.
- **Klog to capture:** `EvoDpc`, `EvoDfp` (have), `EvoAux`/`EvoEd`
  (proposed; only if the KMD lead wired them within budget, else raw
  `nvwin_klog.txt` suffices).
- **Abort conditions:** any write-form AUX request, any timeout, DEFER
  exhaustion, any status outside the documented set; stop, record, do
  not retry blindly.
- **Timeout bounds:** 50 ms per RM call; AUX item 5 s total (RPC wrapper
  bound 3 s governs each transaction).
- **Rollback/recovery:** none needed (reads only); same adapter-disable
  / BasicDisplay recovery on distress.
- **Earns `[VM]` for:** the live readback bytes and any
  fixture-vs-silicon divergence. **Does NOT prove:** training, modeset,
  or that the link carries the mode (offline ladder only).

## (c) FlipIndependent caps bit 4 + PresentToHwQueue observation

Kernel-DDI lane; context: [ACTIVATION_FAILURE_AUDIT.md](ACTIVATION_FAILURE_AUDIT.md)
R1/R6 and [DISPLAY_SCANOUT_CONTRACT.md](DISPLAY_SCANOUT_CONTRACT.md) §3
(`FlipCaps.FlipIndependent`, bit 4, mask `0x10` — WDDM 1.3+ requires it
set; the repo currently reports `FlipCaps = 0x2`).

- **Exact operations:** none new — passive observation during adapter
  activation of the `DXGK_DRIVERCAPS` caps the KMD reports and which
  present path dxgkrnl/DWM takes: `DxgkDdiPresent` vs
  `DxgkDdiPresentToHwQueue` entry (existing `PresHwQ` klog presence is
  the discriminator for R6 reachability).
- **Why read-only:** zero new calls; the DDIs fire (or don't) under
  dxgkrnl's own activation sequence. The handler bodies are unchanged
  (R6 SUCCESS-noop + logging stays as-is).
- **Expected result:** records whether DWM takes the hw-queue path on
  this configuration, and the exact caps word dxgkrnl saw — the datum
  the R1/R6 hang analysis needs.
- **Klog to capture:** existing caps/`PresHwQ`/present-path records; no
  new tags.
- **Abort conditions:** none (passive); if activation itself wedges,
  the run's global abort (bugcheck/TDR/hang) governs.
- **Timeout bounds:** bounded by activation observation window (10 min
  hang rule from the run protocol).
- **Rollback/recovery:** adapter-disable / BasicDisplay on distress.
- **Earns `[VM]` for:** the taken present path + caps word. **Does NOT
  prove:** flip completion, fence signaling, or any fix (R1/R6 stand).

## (d) Hardware vblank counter observation (no completion wired)

Constraint (updated): the hardware vblank chain has since landed
offline on main (G6-11/11b/11c); OQ-2 vector routing remains
UNVERIFIED for silicon. This item still observes only — it wires
nothing, and its counters do not by themselves prove the landed
chain on this guest.

- **Exact operations:** `SYSTEM_GET_VBLANK_COUNTER (0x730105)`
  read-only polls on the active head — N=16 samples, 100 ms apart
  (1.6 s total) — recording counter + status each time. No
  `ControlInterrupt` changes, no notify arming, no flip programming.
- **Why read-only:** `GATE1_RM_CONTROL_AUDIT.md:19` classifies
  `0x730105` as a read-only query.
- **Expected result:** advancing counter → raster runs (consistent with
  a live head); frozen counter → consistent with R1 (no progress
  source). Either is data for the G5-4 design.
- **Klog to capture:** the 16 counter samples + statuses.
- **Abort conditions:** any hang or unexpected status; stop and record.
- **Timeout bounds:** 100 ms per poll, 5 s whole item.
- **Rollback/recovery:** none needed (reads only).
- **Earns `[VM]` for:** counter behavior on silicon. **Does NOT prove:**
  a vblank notify path, flip completion, or OQ-2 (all stay open).

## Explicitly NOT in this run

No EVO writes of any kind; no `DP_CTRL` / `DP_MAIN_LINK_CTRL` /
`DP_SET_MANUAL_DISPLAYPORT` / `DP_SET_MSA_PROPERTIES`; no link
training; no `ASSIGN_SOR`; no `COMMIT`/modeset/scanout programming; no
flip programming or completion wiring; no interrupt arming; no
gate/kick/stage file writes; no deploy, enable, disable, install, or
restart by the agent; no bare-metal execution. The
[5a/5b NO-GO table](GATE_ACCEPTANCE_AUDIT.md) is unchanged by this run.

## The exact ask (paste-ready for the user)

> Approve one read-only VM run on the flip-fix-verified test image
> (SHA in HANDOFF): gate-1 selector, no kick, no G5 stage, operator
> enables the adapter. The run executes items (a)–(d) above within
> their timeout bounds, collects `GtActPrb`/`EvoDpc`/`EvoDfp` (+
> `EvoAux`/`EvoEd` if wired) and the raw klog, and stops on any abort
> condition. Expected evidence: `[VM]` G1-B1 discriminator, live
> readback bytes, present-path + caps word, vblank counter behavior.
> It authorizes nothing beyond observation.
