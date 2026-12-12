# Gate-5 input readbacks: raw bytes → proven `SequenceInputs`

Pure-model seam that turns raw RM-control readback bytes into proven,
typed G5-3 `SequenceInputs` / `DP_CONFIG_STREAM` params — fail-closed,
no invented hardware facts. Implements the ticket plus the Stage-A
addendum gaps (1) sink DPCD read path, (2) source lane limit,
(3) EDID native-mode selection.

## 1. Module map

| Module | Role |
|---|---|
| `src/nvidia/src/gpu/display/gate5_inputs.rs` | Decoders + validators + `build_sequence_inputs` + `Gate5Readbacks`/`Gate5Policy` |
| `src/nvidia/src/gpu/display/gate5_aux_read.rs` | Bounded read-only DPCD reader over `DP_AUXCH_CTRL` (request builder, plan chunker, reply evaluator, transport driver) |
| `src/nvidia/tests/fuzz_gate5_inputs.rs` | Seeded fuzz (registered in `tools/run_fuzz_suite.sh`) |

The single outputs are `build_sequence_inputs(readbacks) ->
Result<Gate5Inputs, InputError>` (which also returns the matching
`DpStreamTiming` bundle for `compute_dp_stream_watermark`) and
`drive_aux_reads(plan, ...)` for fetching the DPCD bytes it consumes.
No kernel (`kernel-wddm`) edits in this ticket; see §8 for the KMD hook.

## 2. Provenance per input (all citations open, clean-room)

| # | Input | Source readback | Open citation | Decoder | Verdict |
|---|---|---|---|---|---|
| 1 | Source rate caps, FEC, `bAvoidHBR3`, high watermarks | `DP_GET_CAPS (0x731369)` reply, 64 B | `ctrl0073dp.h:1663-1800` (struct `:1724-1745`, rate bitfield `:1759-1763`, UHBR `:1764+`) | `decode_source_caps` | READ-ONLY |
| 2 | Board lane limit | `DFP_GET_INFO` flags `LANE (5:3)` | `ctrl0073dfp.h:63-65,142-147` | `source_lane_limit` | READ-ONLY |
| 3 | Sink rate/lanes/EF/TPS/post-LT/FEC | DPCD `0x000-0x00F` (+ FEC `0x090`) via AUX read | `dpcd.h` receiver caps; `nouveau_dp.c:90-93` (min negotiation); `nouveau_dp.c:324-342` (post-LT rule) | `decode_sink_caps` | READ-ONLY (AUX reads) |
| 4 | Mode clock → full 1080p60 validation | EDID base block DTD bytes 54..72 | VESA E-EDID; `evo_core::FirstDpMode::from_edid` (recorded 148.50 MHz DTD) | `edid_pixel_clock_khz` → `decode_native_mode` | READ-ONLY (bytes only) |
| 5 | Link ladder start | min(source, sink) via `choose_link` | `dp_link_model` / `dp_train_sequence` (planner-consistent) | `select_link` | derived, cited rule |
| 6 | Trained-state cross-check | `DP_GET_LINK_CONFIG` reply (optional) | `ctrl0073dp.h` link-config params | step 5 of builder | READ-ONLY |
| 7 | System facts | GET_SUPPORTED / GET_NUM_HEADS / DFP signal / OR type+protocol / GET_ACTIVE | `ctrl0073system.h`, `ctrl0073dfp.h`, `ctrl0073specific.h` | `head_readback` decoders | READ-ONLY |
| 8 | Sink power | DPCD `0x600` value | `dpcd.h:993-998` (D0=1) | `DPCD_SET_POWER_VAL_D0` check | READ-ONLY (AUX read) |

`DP_GET_CAPS` has **no lane-count field** (`ctrl0073dp.h:1722-1745`:
no lane member) — the source side comes from input #2. This mirrors
nouveau's negotiation (`nouveau_dp.c:90-93`):
`link_nr = min(sink MAX_LANE_COUNT & MASK, DCB dpconf.link_nr)`,
where the DCB board limit (`dcb.c:162-174`) plays the DFP-flag role.
`select_link` intersects the derived board limit with the sink
`MAX_LANE_COUNT`, and the result feeds the planner `LinkCaps`, so the
trained ladder and the KMD train the same caps.

## 3. Exact encodings (gcc-verified [A], host-tested [V])

`gcc -fsyntax-only` static asserts against
`open-gpu-kernel-modules/.../ctrl0073dp.h` confirm the Rust decoders:

- `NV0073_CTRL_CMD_DP_GET_CAPS_PARAMS`: 64 B; `subDeviceInstance`@0,
  `sorIndex`@4, `maxLinkRate`@8, `dpVersionsSupported`@12,
  `UHBRSupportedByGpu`@16, NvBool run@20 (`bIsMultistreamSupported` …,
  `bFECSupported`@25, `bAvoidHBR3`@30), `DSC`@36 (28 B).
- `NV0073_CTRL_DP_AUXCH_CTRL_PARAMS`: 48 B; `bAddrOnly`@8, `cmd`@12,
  `addr`@16, `data[16]`@20, `size`@36, `replyType`@40.
- Rate bitfield (`:1759-1763`): NONE=0, 1_62=1, 2_70=2, 5_40=3, 8_10=4.
  Arbitrated (was OQ-G5IN-1): the struct doc comment (`:1687-1689`) says
  "1 signifies 5.40(HBR2), 2 signifies 2.70(HBR), 3 signifies 1.62(RBR)",
  but the stock driver's own consumer settles it — DPLib
  `dp_evoadapter.cpp:319-326` maps `_1_62/_2_70/_5_40/_8_10` to
  1.62/2.70/5.40/8.10 Gbps. The comment is stale; the defines win.
  Consequence: the abi consts `NV0073_CTRL_DP_GET_CAPS_MAX_RATE_HBR2/HBR/RBR
  = 1/2/3` (`rm_display_ctrl.rs:651-653`) encode the stale comment, not the
  defines — they are unused outside the abi's own test, but the ABI owner
  should relabel them (out of scope for this additive ticket; `gate5_inputs`
  uses its own `SRC_RATE_*` per the defines). Stock differs on fallback:
  DPLib asserts + assumes RBR on unrecognized values; this module fails
  closed (`SourceMaxLinkRateBad`). A live `EvoDpc` readback still confirms
  the GA104 reports 4 (data check, §6).
- AUXCH request (`:167-179`): `cmd = TYPE_AUX (3:3=1) | REQ_TYPE_READ
  (1:0=1)`, `addr` masked to `20:0`, `size` 0-indexed in / 1-indexed
  out; replies `ACK=0, NACK=1, DEFER=2, TIMEOUT=3, I2CNACK=4,
  I2CDEFER=8` (`:181-189`), `INVALID_ARGUMENT=0xffffffff` software
  sentinel (`:192-193`).
- DFP lane field (`ctrl0073dfp.h:142-147`): `LANE (5:3)` —
  NONE=0, SINGLE=1, DUAL=2, QUAD=3, OCT=4.
- `drive_aux_reads` failure order: addr-echo → reply-type dispatch
  (`InvalidArgument`/NACK/TIMEOUT/I2C-kind/unknown, DEFER retried
  within the policy budget) → ACK `size` check. Only `REQ_READ` +
  `TYPE_AUX` is ever emitted, so a driven plan cannot mutate sink state.

## 4. READ-ONLY verdicts (gate-1 audit)

`tools/audit_gate1_rm_controls.py` denylists mutating control IDs in
gate-1 probe functions; `0x731341 (DP_AUXCH_CTRL)` is listed because
*write* requests mutate the sink. This ticket adds no kernel calls, so
the audit passes unchanged: `DP_GET_CAPS (0x731369)` is absent from
`MUTATING_IDS` (READ-ONLY by the audit's logic), and the pure-core AUX
reader only builds `REQ_READ` requests — the write path stays behind
gate 2+ by construction (there is no write builder).

## 5. Klog counter proposal (for the KMD lead)

Have (emitted by the current KMD probe): `EvoDpc[displayId, status,
maxLinkRate<<32|dpVersions, uhbr<<32|fec]` (`ampere_evo_dp_caps_readback`)
and `EvoDfp[tag, status, flags, uhbr_supported]`
(`ampere_evo_connector_probe`: `EvoDfp` f2 already carries the full
`DFP_GET_INFO` flags word, so board lanes are derivable without a new
tag). Proposed additions — same 6-field shape, only where no tag covers
the readback (adoption is the KMD lead's call within T-b's klog budget;
this ticket adds zero kernel record sites, so no baseline grows here):

| Tag | f0 | f1 | f2 | f3 | State |
|---|---|---|---|---|---|
| `EvoDpc` | displayId | status | rate<<32\|versions | uhbr<<32\|fec | have |
| `EvoDfp` | tag | status | flags (signal+lanes) | uhbr | have |
| `EvoAux` | displayId | addr<<32\|len | replyType<<32\|size | defers used | proposed |
| `EvoEd` | displayId | status | pixelClockkHz | 1080p60 match (1/0) | proposed |
| `EvoG5i` | displayId | `InputError` discriminant | failing step | selected rate<<32\|lanes on success | proposed |

`EvoAux` one record per request gives the VM trace that confirms the
retry tuning (§6, item 3). No `ts_ns` fields are proposed: these tags
carry only readback bytes and counters, per the timestamp ruling (core
time is monotonic ns `ts_ns` where time is recorded at all).

## 6. UNVERIFIED list (do not treat as fact)

1. OQ-G5IN-1 RESOLVED from open sources (defines + DPLib consumer agree;
   §3): remaining VM check is data-only — confirm the GA104 `EvoDpc`
   reports `maxLinkRate` 4 on the HBR3 panel.
2. `OCT` DFP lane value on a DP DFP — fail-closed (`SourceLanesUnsupported`).
3. DEFER retry budget (7/req) — driver policy, not measured RM tuning.
4. I2C-over-AUX EDID packing (`encode_i2c_edid_read`) — matches only
   the in-repo sim convention; native-AUX DPCD is the proven path.
5. `sink_power: None` absence semantics (skip D0 check) — KMD policy.
6. End-to-end VM/HW execution — all evidence here is `[A]`/`[D]`/`[V]`.

## 7. Tests

- Unit (`gate5_inputs.rs`, 17; `gate5_aux_read.rs`, 6): happy-path
  build → planner backstop accepts; each provenance failure maps to its
  typed error; AUX drive vs `SimDpSink` (clean caps block, post-LT bit,
  flaky-defer convergence, `DeferExhausted`/nack/timeout fail-closed).
- Fuzz (`src/nvidia/tests/fuzz_gate5_inputs.rs`, 6): 3000 garbage
  readback builds never panic + typed errors only; truncation sweeps;
  board-lane monotonicity + payload re-proof; exhaustive lane nibble;
  AUX plan coverage + random-reply eval; flaky/timeout sink drives.
  Registered in `tools/run_fuzz_suite.sh`; see `docs/FUZZ_SUITE.md`.
- Probe harness (`src/nvidia/tests/gate5a_probe_harness.rs`, 6): gate-5a
  read-only probe end-to-end on the `SimGpuPlatform` oracle
  (`SimGpuDevice` + `FakeGspRm`): exact RM call list asserted, every
  call cross-checked read-only against the gate-1 audit's `MUTATING_IDS`
  (parsed live via `include_str!`; AUXCH reads proven by the logged
  `cmd` word, `REQ_READ`+`TYPE_AUX`), failure paths (DEFER storm, AUX
  timeout, short EDID, board<sink lanes, EDID without native mode)
  leave zero mutating calls, oracle VRAM checksum + handle count
  unchanged.

## 8. KMD wiring (design-only; no kernel edits in this ticket)

Seat list — where the pure-core calls attach to the existing G5-3 probe
(all seats read-only; mutation stays behind gate 2+):

| Step | KMD seat (verified name) | Pure-core call | Klog |
|---|---|---|---|
| a | `ampere_evo_connector_probe` after `EvoDfp`: same RM client/session, native-AUX reads for DPCD `0x000-0x00F` (+`0x090` FEC, `0x600` power) | `plan_dpcd_read` + `drive_aux_reads` with the real RM transport (RM/AUX failures → `TransportError::{Defer, Failed}`) | `EvoAux` per request (proposed) |
| b | Same probe, EDID path (`ampere_log_edid` side): 128-byte base block | feed `edid_base` (no core call; bytes only) | `EvoEd` (proposed) |
| c | G5-3 planning point, gate-5a stage (after all eight readback slices are collected into `Gate5Readbacks`; `Gate5Policy` from the existing probe: displayId/head/sors, bpc 8, `FullRmInternal`, `Normal`, zero packets) | `build_sequence_inputs` → `Ok(Gate5Inputs { sequence, stream })`: `sequence` to `plan_sequence_with_options`, `stream` (`timing`, `symbol_rate_hz_per_lane`, `lanes`, `link_bw_code`, `params`) to the `DP_CONFIG_STREAM` sender | `EvoG5i` on `Err` (proposed); abort the modeset, never substitute a default link, rate, or timing |
| d | `ampere_evo_dp_caps_readback` (already emits `EvoDpc`; SOR index comes only from the `SPECIFIC_OR_GET_INFO` result, never inferred) | `decode_source_caps` on the reply bytes | have |

Read-only character: step (a) emits only `REQ_READ`+`TYPE_AUX` (no write
builder exists in `gate5_aux_read`); steps (b–d) consume reply bytes.
Gate: collection (a–b) is RM-read-only like the gate-1 probe; the
builder (c) runs at the gate-5a planning point. Budget: this ticket adds
zero kernel record sites — klog/panic/stack/IRQL baselines do not grow
here; `EvoAux`/`EvoEd`/`EvoG5i` adoption is the KMD lead's call within
T-b's budget headroom. KMD lead (016dbb2f) adopts after the SHA clears.
