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

## GET_ACTIVE audit note (guest 0x1f)

**[A]** Both the REA path and the `ampere_log_output` diagnostic use `head_readback::encode_system_get_active` with a 20-byte buffer, matching the open header's offsets 0/4/8/12/16. The previous 16-byte diagnostic request was corrected. **[D]** The short buffer plausibly explains the earlier `NV_ERR_INVALID_ARGUMENT (0x1f)`; the causal link is analysis, not observed RM internals. **[A]**

## UNVERIFIED Items

- Exact on-wire `DP_CTRL` retry/`err`-word semantics and GSP-RM forwarding paths: the planner treats `err != 0` as failure and `retryTimeMs` as advisory only. UNVERIFIED against live RM behavior.
- DPCD addresses beyond the cited `dp_link_model` set, LTTPR repeater training, DSC/FEC link math factors, and MST link allocation: out of scope or policy defaults. UNVERIFIED.
- CR/EQ failure-branch ordering (rate-first vs lanes-first) follows the open nvkms force-retry shape, not a stock transcript; re-verify against a trace before changing it. UNVERIFIED.
- Live `[VM]`/`[H]` execution of any generated control block: none performed; offline `[A]`/`[V]` only. UNVERIFIED.
