# RM display-control codecs + DP training planner

**[A]** Static analysis only. No VM execution, no hardware execution. This doc describes `src/common/abi/src/rm_display_ctrl.rs` (byte-exact RM wire codecs) and `src/nvidia/src/gpu/display/dp_train_sequence.rs` (the pure training-sequence planner). The KMD owns every RM call; this module only builds and parses bytes and decides the ordered control list.

## Wire codecs (`rm_display_ctrl.rs`)

**[A]** Every struct, size, and field offset below was verified by compiling the open NVIDIA headers with gcc and printing `sizeof`/`offsetof` (see `docs/RM_DISPLAY_CTRL.md` probe notes in each test). The crate's `Wire` trait enforces exact-size buffers; every short/truncated input returns `Err(WireError::Length)` — never a panic, never an out-of-bounds read. **[A]**

**[A]** `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE (0x73010c)`: 20 bytes, offsets 0/4/8/12/16 (`ctrl0073system.h:660-670`; flags bit 0 = client scope, bit 1 = GOP-stale output). **[A]**

**[A]** `NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO (0x73028b)`: 56 bytes, offsets 0/4/8/12/16/20/24/28/32/36 for the `u32` block, `vbiosAddress` u64 at 40 (8-aligned), `NvBool` flags at 48/49 (`ctrl0073specific.h:2035-2048`). **[A]**

**[A]** `NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA (0x730250)`: 72 bytes; header, `count` (0..=4 enforced), four 12-byte `{index, type, location}` entries at offset 20, `platform` at 68 (`ctrl0073specific.h:392-411`). **[A]**

**[A]** `NV0073_CTRL_CMD_DFP_GET_INFO (0x731140)`: 16 bytes, offsets 0/4/8/12 (`ctrl0073dfp.h:123-127`). **[A]**

**[A]** `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG (0x731360)`: 24 bytes, offsets 0/4/8/12/16 with `linkBW`/`dp2LinkBW` mutually exclusive and `bFECEnabled` (`NvBool`) at 20 (`ctrl0073dp.h:1319-1334`). **[A]**

**[A]** `NV0073_CTRL_CMD_DP_CTRL (0x731343)`: 28 bytes, offsets 0/4/8/12/16/20/24 (`ctrl0073dp.h:441-453`); `cmd` lane/BW/enable bits, `data` lane-count/BW-8.10Gbps/target fields, `err`/`retryTimeMs` outputs (`ctrl0073dp.h:455-575`). **[A]**

**[A]** `NV0073_CTRL_CMD_DP_AUXCH_CTRL (0x731341)`: 48 bytes; `bAddrOnly` (`NvBool`) at 8 with 3 pad bytes, `cmd` at 12 (bit 3 AUX, bit 2 MOT, bits 1:0 read/write/status), DPCD `addr` at 16 (mask `0x1FFFFF`), 16 data bytes at 20, `size` at 36 (0-indexed in, 1-indexed out), `replyType`/`retryTimeMs` outputs at 40/44 (`ctrl0073dp.h:151-193`). **[A]**

**[A]** `NV0073_CTRL_CMD_DP_GET_CAPS (0x731369)`: 64 bytes — five `NvU32`, fourteen tight `NvBool`s, 2 pad bytes, then the 28-byte DSC block at offset 36 (`ctrl0073dp.h:1719-1746`, `ctrl0073common.h:62-70`); `maxLinkRate` values 1..4 represent 1.62, 2.70, 5.40 and 8.10 Gbps. **[A]**

## Training planner (`dp_train_sequence.rs`)

**[A]** Inputs are the intersected GPU/sink caps, the EDID mode (`pclk_khz`, `bpp`), and the RM IDs. The planner starts at the minimal sufficient link (`choose_link` over intersected caps, same bandwidth math as `dp_link_model`) and falls back through strictly easier configs — rate down first, then lanes — ending in a terminal `Abort`, never an unbounded retry. Clock recovery gives up after 5 identical swing requests or max-VS; channel EQ after 5 loops; the ladder holds at most 6 attempts. Each attempt emits AUX link-config writes (`0x100`/`0x101`/`0x600`), a `DP_CTRL` set-link with the open-header cmd/data words, bounded CR/EQ phases, and an `ExpectTrained` readback (`GET_LINK_CONFIG` must equal the config), followed by a `Fallback` branch marker or terminal `Abort`. `next_fallback_from` walks edges strictly forward (provably terminating); `validate_plan` checks setup prefix, branch targets, and the terminal `Abort`. **[A]**

**[A]** The open nvkms path this mirrors programs link config through `DP_CTRL` (`SET_LANE_COUNT | SET_LINK_BW`, `nvkms-evo.c:9470+`) with a force-retry on failure, and reads DPCD through `DP_AUXCH_CTRL` with a 0-based request size (`nvkms-rm.c:1466+`). The KMD executes the plan's steps with live AUX readbacks; the plan itself never touches hardware. **[A]**

## Gate-4a AUX-only readiness audit

**[A]** The current `dp_train_sequence` is **not** safe to wire into gate 4a as a whole. Its emitted attempts contain `TrainStep::DpCtrlSetLink` and also DPCD link-configuration writes (`0x100`/`0x101`); its `ExpectTrained` step calls for an RM GET_LINK_CONFIG readback. The public `ctrl0073dp.h` contract describes DP_CTRL as source link configuration and says link training has already occurred, so that step is outside the AUX-only gate. Whether the sink-side DPCD configuration writes are allowed must be decided from the public DP sequence and the user's restriction before implementation; this audit does not silently treat them as training-pattern writes. The pure planner remains useful for broader modeset design, but it is not an execution authorization.

**[A]** The deeper blocker is source-transmitter control. Open Linux nouveau's `nouveau_dp.c` calls `nvif_outp_dp_train()` before it polls AUX link status (`nouveau_dp_train_link`, around lines 1817–1845), and adjusts the transmitter through `nvif_outp_dp_drive()` when the sink requests lane changes (around lines 1884–1903). The existing pure `dp_link_model::run_training` emits sink-side `WritePattern`/`WriteLaneSet` AUX operations but has no source-transmitter step. With the observed link reported untrained, an AUX-only sink sequence cannot establish that the GPU is emitting the corresponding training pattern or drive levels, so no honest successful end-to-end trained-link result is possible under the current exclusion of DP_CTRL/EVO/source control.

**[A]** Gate selector `5` (operator stage “4a”) is deny-only in `kernel-wddm/src/gsp_session/ampere.rs`: it records `Evo4a` and returns without calling the channel allocator or `ampere_evo_gates`. The shared `evo_gate_model::action_for_gate` policy maps only `5` to `DpTrainingDenied`; selectors `6`–`8` fail closed as `Unsupported`. Its unit test proves selector 5 does not select probe, channel-allocation, kick, or UPDATE actions. No RM AUX write, EVO method, channel allocation, UPDATE, or training is executed by selector 5.

**[A]** Gate 4a is therefore complete only as a safety boundary: selector `5` is deny-only, the source audit/test proves it cannot reach channel allocation or EVO/UPDATE, and `hw_gate` still returns `Deny(NoOptIn)` by default. Do not add an AUX executor that could only alter the sink and then misreport training success. A future end-to-end trainer requires a separately approved, open-source-supported source-transmitter control path; until that changes the scope, no gate-4a VM run is useful or authorized.

## Tests

**[A]** Hand-built `[A]` vectors: gcc-ground-truth size/layout asserts for all nine structs, encode/decode round-trips with spot-checked offsets, count-guard and bad-length rejections, a fuzz loop feeding arbitrary bytes (lengths 0..=96, LCG) to every decoder plus re-encode of anything that decodes, the 1080p60 golden ladder (`HBR2 x1` first), the 4K60 first-try (`HBR2 x4`), a no-bandwidth fail-closed plan, an all-fail fallback walk terminating at `Abort`, `DP_CTRL` word encoding against the header bit positions, and determinism. **[A]**

## AUX-only training (gate 4a, `dp_aux_train.rs`)

**[A]** Gate 4a trains the DP link through AUX/DPCD transactions only. The audit against the open sources draws the line as follows. AUX half (IN SCOPE): `nouveau_dp_train_link` (`linux-nouveau`, `nouveau_dp.c:321-403`) drives the whole retrain through AUX DPCD reads/writes (`drm_dp_dpcd_read_phy_link_status`, `drm_dp_dpcd_writeb` on `DP_LANE_COUNT_SET`/`DP_SET_POWER`) plus a bounded VS/PE adjust loop (at most 6 adjusts, 200 ms time bound, under 3 link retries); the GPU-side drive levels go through the separate `nvif_outp_dp_drive` op, never through AUX. SOR half (EXCLUDED): open `DPSerializerLinkTrain` (`open-gpu-kernel-modules`, `nvkms-evo.c:9383+`) programs the link through `NV0073_CTRL_CMD_DP_CTRL` (`SET_LINK_BW | SET_LANE_COUNT`, the same words as `dp_ctrl_set_cmd`/`dp_ctrl_set_data`) wrapped in `SetSORFlushMode(pDevEvo, sorNumber, headMask, ...)` — SOR clocks, head masks, serializer state. Gate 4a never enters that path, so `dp_aux_train_sequence` has no `DP_CTRL`, EVO, head, or SOR step. **[A]**

**[A]** Step audit (IN = emitted by the AUX-only planner, OUT = stays with firmware modeset / gate 5): IN — `ReadCaps` (`0x000`-`0x00F`), `WritePowerD0` (`0x600`), `WriteLinkBw` (`0x100`, KMD encodes via `dpcd_rate_code`), `WriteLaneCount` (`0x101`), `WritePattern` (`0x102`, TPS1/TPS2), `WriteLaneSetAll` (`0x103`-`0x106`, KMD fans out per lane), `ReadStatus` (`0x202`-`0x205`), `ReadAdjust` (`0x206`-`0x207`), `ExpectTrained`, `Fallback`, `Abort`. OUT — `DpCtrlSetLink` (`0x731343`, SOR-touching per the `nvkms-evo.c` call site above), any EVO pushbuffer/method, any head/SOR assignment. DPCD numbers reuse `dp_link_model` (`dp.h` cites there); each read carries one `TRAINING_AUX_RD_INTERVAL` timeout (`AUX_RD_INTERVAL_US`, nouveau `dp.c:238`). **[A]**

**[V]** Construction proof: `AuxTrainStep` has no variant that can name a non-AUX operation, and `audit_aux_only` matches every variant exhaustively with no variant wildcard (only gap slots fall through) — adding a non-AUX step is a compile-time audit event. The planner reuses `choose_link` bandwidth math, emits at most 5 strictly-decreasing attempts (equal-availability pairs deduped, payload-sorted so no fallback steps up), 4 VS rounds in CR and 4 PE rounds in EQ per attempt (precedent: nouveau's 6-adjust bound), and fail-closed `[ReadCaps, Abort]` for impossible modes. Property tests prove: AUX-only over a rate/lanes/mode matrix, bounded rounds, full VS 0..3 / PE 0..3 ramp coverage, strictly-forward fallback walk to `Abort`, capped timeouts on every read, byte-identical determinism, and rejection of malformed plans. The stable KMD API is `dp_aux_train_sequence(&AuxTrainInputs) -> Result<AuxTrainPlan, TrainError>` (no RM handles in the inputs by design), `next_aux_fallback_from`, `validate_aux_plan`, `encode_aux_plan`. **[V]**

**[D]** KMD execution contract (deduction from the nouveau loop shape): execute steps in order over `DP_AUXCH_CTRL`; stop each phase early on real status (CR done / max-VS, EQ done) rather than running the scripted ramp to the end; treat a read past its timeout as failed and seek the plan's `Fallback` edge with `next_aux_fallback_from`; never program SOR clocks, heads, or serializers from this plan — SOR state stays with the firmware modeset until gate 5. **[D]**

## Sink-side component for gate 5 (`dp_sink_eval.rs` + phase builders)

**[A]** Gate 4a is deny-only (the KMD lead concluded AUX-only DPCD writes cannot make the source emit training patterns), so real link training belongs to gate 5 via source-side RM `DP_CTRL`. This ticket extends the AUX planner with the sink-side half as a reusable component G5-3 interleaves source RM steps between. Sink-side order follows the open library exactly: `fetchLinkStatusLegacy` (`dp_configcaps.cpp:1889+`) reads 3 bytes at `0x202` (lane nibbles bit 0 = CR done, bit 1 = EQ done, bit 2 = symbol locked; `0x204` bit 0 = interlane-align done; fields `dpcd.h:648-680`), then `readTraining` (`dp_configcaps.cpp:1931+`) reads 2 adjust bytes at `0x206` (per-lane VS bits 1:0/5:4, PE bits 3:2/7:6; `dpcd.h:694-697`, identical in nouveau `dp.h` `LS06_*`). `dp_sink_eval` encodes exactly this: `decode_lane_status`, `decode_adjust_request`, `eval_cr_done` (all active lanes bit 0), `eval_eq_done` (all active lanes bits 0+1+2 plus align), `next_drive_levels` (program what the sink asks, clamped to the 2-bit rail; `unchanged` tells the caller to count the round against its same-level retry bound — nouveau precedent `adjusts++ <= 6`). The adjust bytes carry no MAX flags in either open header (max bits live in the source-written lane-set byte `0x103`); rail detection is request-at-rail, documented in the module. **[A]**

**[V]** Reuse contract for G5-3: `dp_aux_train` now exposes its emission as public phase builders (`push_sink_setup`, `push_link_config`, `push_pattern`, `push_cr_round`, `push_eq_round`, `push_verify`, `push_branch`) with behavior identical to the monolithic builder (all existing plan tests pin the structure — step counts, ladder configs, validation — so any emission change fails them). G5-3 calls the builders in the same order and interleaves source RM `DP_CTRL`/SOR steps between phases; the sink-side eval functions consume live AUX readbacks between those steps. Property tests prove: lib-order bit meaning on hand vectors, active-lane masking (lanes 1/2/4, fail-closed on 0/3/5+), EQ gated on align, no-progress detection, rail stick, seeded byte fuzz with an independent bit check, and determinism; an integration fuzz in `fuzz_models.rs` closes the eval/adjust/drive loop over 256 seeded rounds. **[V]**

**[D]** Out of scope by design (stays with gate 5 / G5-3): SOR programming, `DP_CTRL` issuance, pattern generation, post-LT adjust (`postLTAdjustment`, `DP_POST_LT_ADJ_REQ` bounds), LTTPR repeater training, 128b/132b channel coding, and the `EvoMainLink::train` retry/fallback loop (`crHighRateFallbackCount`, `DP_NOTIFY_LT`). The sink component never names any of these; interleave order is G5-3's sequence to define. **[D]**

## GET_ACTIVE audit note (guest 0x1f)

**[A]** Both the REA path and the `ampere_log_output` diagnostic use `head_readback::encode_system_get_active` with a 20-byte buffer, matching the open header's offsets 0/4/8/12/16. The previous 16-byte diagnostic request was corrected. **[D]** The short buffer plausibly explains the earlier `NV_ERR_INVALID_ARGUMENT (0x1f)`; the causal link is analysis, not observed RM internals. **[A]**

## UNVERIFIED Items

- Exact on-wire `DP_CTRL` retry/`err`-word semantics and GSP-RM forwarding paths: the planner treats `err != 0` as failure and `retryTimeMs` as advisory only. UNVERIFIED against live RM behavior.
- DPCD addresses beyond the cited `dp_link_model` set, LTTPR repeater training, DSC/FEC link math factors, and MST link allocation: out of scope or policy defaults. UNVERIFIED.
- CR/EQ failure-branch ordering (rate-first vs lanes-first) follows the open nvkms force-retry shape, not a stock transcript; re-verify against a trace before changing it. UNVERIFIED.
- Live `[VM]`/`[H]` execution of any generated control block: none performed; offline `[A]`/`[V]` only. UNVERIFIED.
