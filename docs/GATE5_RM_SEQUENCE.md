# Gate-5 RM sequence around a first modeset (excluding the EVO pushbuffer)

**[A]** Static REA from open-gpu-kernel-modules 620.85 headers and `nvidia-modeset` call sites only; **[V]** offline tests in `src/nvidia/src/gpu/display/gate5_rm_sequence_model.rs`. No VM or hardware execution. This sequence is the GSP-RM control envelope around a first modeset on displayId `0x800` (DP-A); the EVO Core/Window pushbuffer kick itself is owned by `evo_bringup`/`scanout_plan` and is deliberately not duplicated here. AUX/DPCD-only steps are owned by `dp_aux_train` (gate 4a, deny-only for training — see the source-side section below) and are not repeated here.

## Negative evidence (controls that do not exist)

- **[A]** `NV0073_CTRL_CMD_DP_SET_POWER`: does not exist in `ctrl0073dp.h`. Link power is `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL (0x731356)` (`ctrl0073dp.h:1038`).
- **[A]** `NV0073_CTRL_CMD_DP_SET_LINK_CONFIG`: does not exist. Link configuration/training is `NV0073_CTRL_CMD_DP_CTRL (0x731343)` (`ctrl0073dp.h:441`), with readback via `DP_GET_LINK_CONFIG (0x731360)`.
- **[A]** No SOR power control exists in NV0073. SOR quiesce for retraining is `NV5070_CTRL_CMD_SET_SOR_FLUSH_MODE (0x50700457)` on the NV50 display handle (`ctrl/ctrl5070/ctrl5070or.h:427`, used at `nvkms-evo.c:9365`); panel power is `SPECIFIC_SET_MONITOR_POWER`.
- **[A]** No SOR-unassign control exists; rollback leaves the assignment in place (RM-owned).

## Display-RM objects (allocate before core-channel allocation)

| Object | Class | Params | Source |
| --- | --- | --- | --- |
| Display common | `NV04_DISPLAY_COMMON (0x73)` | none (NULL params in nvkms) | `class/cl0073.h:38`; alloc at `nvkms-rm.c:1953-1961` |
| Display | `NVC670_DISPLAY (0xc670)` | `numHeads@0, numSors@4, numDsis@8`, 12 B | `class/clc670.h:32-40` |

Head/SOR counts feeding the NVC670 params come from read-only queries: `SYSTEM_GET_NUM_HEADS (0x730102)`, `SYSTEM_GET_SUPPORTED (0x730107)`, and `SPECIFIC_GET_ALL_HEAD_MASK (0x730287)` (note: SPECIFIC interface, not SYSTEM). **[A]** The hibernate-resume caveat in `nvkms-evo.c:5562` (ASSIGN_SOR before core-channel alloc can hang the display channel when VBIOS/GOP lit a boot display) is OQ-4 below; the model allocates objects first and assigns SOR after core-channel allocation exists.

## Ordered sequence

| # | Step | Control (cmd) | Params (size, key offsets) | Class / min gate | Pre → post |
| --- | --- | --- | --- | --- | --- |
| 1 | AllocDisplayCommon | class `0x73` | — | Alloc / 1 | device → NV04_DISPLAY_COMMON handle |
| 2 | AllocNvc670Display | class `0xc670` | **empty params (argc=0)** — X1: nouveau `nvkm_gsp_rm_alloc(...,0,...)` (`r535/disp.c:1428-1429`), KMD `ampere_rm_alloc_r570(..,&[])`; the 12 B `NVC670_ALLOCATION_PARAMETERS` struct exists (`class/clc670.h:36`) but is not sent. Counts from steps 3-5 are validation-only. | Alloc / 1 | counts > 0 → NVC670 handle |
| 3 | GetNumHeads | `0x730102` | 12 B: sub@0 flags@4 numHeads@8 | RO / 1 | — → numHeads > 0 |
| 4 | GetSupported | `0x730107` | 12 B: sub@0 displayMask@4 maskDDC@8 | RO / 1 | — → 0x800 in mask |
| 5 | GetAllHeadMask | `0x730287` | 8 B: sub@0 headMask@4 | RO / 1 | — → head mask known |
| 6 | DfpGetInfo | `0x731140` | 16 B: sub@0 displayId@4 flags@8 uhbr@12 | RO / 1 | — → signal bits 2:0 == 3 (DP) |
| 7 | GetLinkConfigBaseline | `0x731360` | 24 B (abi codec) | RO / 1 | — → baseline (untrained: lane 0) |
| 8 | GetActive | `0x73010c` | 20 B (620.85 abi codec); R570 nouveau is 16 B — see [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md) | RO / 1 | — → head active/stale known |
| 9 | DpAudioMuteEnable | `0x731359` | 12 B: sub@0 displayId@4 mute@8 (=1) | Mut / 5 | audio → muted (`nvkms-hdmi.c:914`) |
| 10 | DfpAudioDisable | `0x731150` | 12 B: sub@0 displayId@4 enable@8 (=0) | Mut / 5 | muted → audio disabled |
| 11 | AssignSor | `0x731152` | 80 B: displayId@4 exclude@8 flags@76; out masks@24 | Mut / 5 | no SOR → SOR assigned; must precede modeset + LT (`ctrl0073dfp.h:545`) |
| 12 | SorFlushEnter (retrain only) | `0x50700457` | 20 B: sor@4 enable@8 headMask@12 | Mut / 5 | active head → flushed (`nvkms-evo.c:9443`) |
| 13 | MainLinkPowerDown | `0x731356` | 12 B: ctrl@8 (=0) | Mut / 5 | link → down (known state) |
| 14 | OdPacketGcpAvMuteEnable | `0x730288` | 60 B: transmit@8 size@12 (=10) packet@21 | Mut / 5 | before modeset start (`ctrl0073specific.h:1680`) |
| 15 | DpCtrlTrain | `0x731343` | 28 B (abi codec): cmd@8=data lane/bw + EF, MST bit clear | Mut / 5 | RM trains source; bracketed by NOTIFY_LT (steps 14b/15b, conditional AUX D0 before) — see source-side section |
| 15b | DpConfigStream | `0x731362` | 84 B: head@4 sorIndex@8 dpLink@12 override@16 SST@68 (tuSize@72=64) | Mut / 5 | after training, before flush exit/core update (nouveau train→watermark_sst); undo = re-issue with override=0 (`RbDpConfigStreamDisable`) |
| 16 | SorFlushExit (retrain only) | `0x50700457` | enable=0 | Mut / 5 | flushed → out of flush |
| 17 | MainLinkPowerUp | `0x731356` | ctrl@8 (=1) | Mut / 5 | down → up |
| 18 | VerifyLinkConfig | `0x731360` | 24 B | RO / 1* | readback == requested lane/BW |
| 19 | MonitorPowerOn | `0x730295` | 20 B: powerState@8 (=1) headIdx@12 | Mut / 5 | panel off → on (OQ-3 placement) |
| 20 | OdPacketAviEnable | `0x730288` | size=17 (HDR+14) | Mut / 5 | after modeset, before AVMute disable |
| 21 | OdPacketGcpAvMuteDisable | `0x730288` | size=10 | Mut / 5 | after modeset end |
| 22 | DisarmLightweightSupervisor | `0x73012f` | 20 B: bArm@8 (=0) | Mut / 5 | LWSV explicitly disarmed (never armed here) |

*Step 18's control is read-only, but it only has meaning inside the gate-5 envelope after training.

Status handling **[A]**: all controls return `NV_OK` / `NV_ERR_INVALID_ARGUMENT` / `NV_ERR_INVALID_PARAM_STRUCT` (+ `NV_ERR_NOT_SUPPORTED` where documented). DP_CTRL additionally returns `NVOS_STATUS_ERROR_RETRY` with `retryTimeMs@20` (`ctrl0073dp.h:430-439`) and the `err@16` bitfield (error bits 0,1,2,4,5,6,7,29,30,31; `ctrl0073dp.h:545-575`). DPLib retries the same config while `retryTimeMs > 0`, at most 3 calls per config, sleeping `retryTimeMs` between (`dp_evoadapter.cpp:1510-1560`) — the model's `MAX_DP_CTRL_ATTEMPTS (3)` is exactly that cap. Success is judged by control status only; a non-zero `err` on success is diagnostic, except the FEC bit which clears FEC in the returned config (`dp_evoadapter.cpp:1689-1699`, modeled by `classify_train_outcome`). The serializer path in nvkms instead forces `FAKE_LINK_TRAINING` after a failure (`nvkms-evo.c:9492-9500`, OQ-7).

Enhanced framing / MST **[A]**: first modeset is SST-only — DP_CTRL `cmd` bit 4 (FORMAT_MODE) stays 0 (single-stream), bit 7 (SET_ENHANCED_FRAMING) set with data bit 18 set, mirroring `nvkms-evo.c:9458-9476` with `isMST=false`. MST enable would additionally require the DPCD MSTM_CTRL write (`nvkms-evo.c:9427-9440`), out of scope here.

SOR assignment details **[A]**: `DFP_ASSIGN_SOR (0x731152)` params (`ctrl0073dfp.h:608-619`, 80 B gcc-verified): subDeviceInstance@0, displayId@4, sorExcludeMask@8 (u8), slaveDisplayId@12, forceSublinkConfig@16, bIs2Head1Or@20 (NvBool), sorAssignList@24 (4×u32 out), sorAssignListWithTag@40 (4×8 B out), reservedSorMask@72 (u8), flags@76. Failure statuses: `NV_ERR_INVALID_ARGUMENT`, `NV_ERR_NOT_SUPPORTED` (`ctrl0073dfp.h:595-598`). The model uses `flags=_AUDIO_DEFAULT (0)` because audio is disabled; `_AUDIO_OPTIMAL (1)` fails when no audio-capable SOR exists. Post-condition: `covers_display()` over `sorAssignList`.

X8 glue **[A]**: `route_sor_and_protocol()` turns the tagged readback into `(route.sor, route.protocol)`: SOR index from the SINGLE (else PRIMARY) tagged entry carrying the displayId bit; protocol from the SOR's DP link via nouveau's rule `(link & 1) ? DP_A : DP_B` (`dispnv50/disp.c`, link in {1,2}). Per-SOR link values are caller-supplied from OR readback (additive API; `dp_link_b_from_sor_link` gives the CONFIG_STREAM `dpLink` field).

## Source-side link training (DPLib → GSP-RM), gate 5

**[A]** Host DPLib (`src/common/displayport`, compiled into `nvidia-modeset` per `src/nvidia-modeset/srcs.mk:98+`) never trains the source itself; it sequences RM controls and RM/GSP performs the training (sink DPCD writes, training-pattern emission, CR/EQ loops all inside RM). Host AUX (`DP_AUXCH_CTRL 0x731341`, `EvoAuxBus::transaction`, `dp_evoadapter.cpp:1038-1110`) only reads sink status/caps and writes sink config (SET_POWER, MST mode). This matches the KMD-lead finding: AUX-only DPCD writes cannot make the transmitter emit training patterns (nouveau likewise drives the source via the separate `nvif_outp_dp_drive` op, `dp_aux_train.rs` header). Gate 4a therefore stays deny-only for training.

Exact DPLib order (`ConnectorImpl::train` → `EvoMainLink::train`, `dp_connectorimpl.cpp:7221+`, `dp_evoadapter.cpp:1356+`), and where each step sits in this model's sequence:

| Sub-step | Control | When / notes |
| --- | --- | --- |
| Sink power D0 (conditional) | AUX write DPCD `0x600=1` (D3=2) via `DP_AUXCH_CTRL` | Only when `powerOnMonitorBeforeLt()` (`dp_connectorimpl.cpp:7257-7264`); model step `AuxSinkPowerD0`, before training |
| MST sink mode (conditional) | AUX write DPCD `0x111` MSTM_CTRL | SST profile: skipped (MST off); format flip first trains lanes=0 (`dp_connectorimpl.cpp:7282-7295`) |
| `NOTIFY_LT` start | `NV0073_CTRL_CMD_DP_NOTIFY_LT (0x73138f)`, 12 B, `bLTInProgress@8=1` | Only when lanes != 0 (`dp_evoadapter.cpp:1446-1450`); bracket around the DP_CTRL loop |
| `DP_CTRL` attempts | `0x731343`, SET_LANE_COUNT|SET_LINK_BW (+EF/FEC/FAST/NO per flags, FALLBACK bit on retries) | RM trains the source; sink target=0 for SST (`dp_evoadapter.cpp:1385-1410`) |
| `NOTIFY_LT` end | same, `=0` | Always after the loop if start succeeded, failure included (`dp_evoadapter.cpp:1679-1682`) |
| Post-LT adjustment (conditional) | AUX read/write loop (`DP_AUXCH_CTRL`) | Only if sink supports it (`dp_connectorimpl.cpp:7338-7341,6950+`); model step `AuxPostLtAdjust` |
| FEC enable (conditional) | `NV0073_CTRL_CMD_DP_CONFIGURE_FEC (0x73137a)`, 12 B | GPU-side FEC after LT + latency sleep, only when FEC trained and not 128b/132b (`dp_connectorimpl.cpp:7346-7360`); sink FEC-ready was set by RM during DP_CTRL (`ctrl0073dp.h:356-359`) |

Retry/fallback loop **[A]** (modeled by `TrainState`/`advance_train`): same-config retry while `retryTimeMs>0` (≤3 calls, sleep between) → fallback with `FALLBACK_CONFIG` bit: CR failure lowers rate first (`lowerConfig(false)`: rate, else lanes/2; `dp_linkconfig.cpp:36-73`), except at RBR where lanes come from the `CR_DONE_LANE` err field (valid-count floor, else half lanes) at the original rate for ≤3 rounds (`NV_DP_RBR_FALLBACK_MAX_TRIES`, `displayport.h:870`); EQ failure lowers lanes (`lowerConfig(true)`, 1-lane wraps to 4 at lower rate) unless zero lanes passed CR, then rate; disconnected (err bit 29) or no-fallback policy stops immediately; FLT/NLT failure retries as NORMAL (`dp_connectorimpl.cpp:7296-7298`). Relative to EVO: nvkms runs DPLib pre-setmode before the EVO update (`nvkms-modeset.c:2464` before `nvDoIMPUpdateEvo`), i.e. training precedes the pushbuffer kick, consistent with this sequence.

Rollback additions: `NOTIFY_LT` end is re-issued if start completed without end; sink power D3 (`0x600=2`) undoes AUX D0; `CONFIGURE_FEC` off undoes FEC enable. All gate-5 mutating.

## Supervisor interrupts SV1/SV2/SV3

**[A]** Searched open `nvidia-modeset` sources (`src/nvidia-modeset/src/*.c`): there are no SV1/SV2/SV3 constants and no host-side supervisor interrupt handler. The only host-visible surfaces are (a) `ARM_LIGHTWEIGHT_SUPERVISOR (0x73012f)` — arming promises the next update needs nothing beyond a stall-lock change; after SV3 it auto-disarms; explicit disarm after every modeset is recommended because null modesets never trigger the supervisor (`ctrl0073system.h:1585-1592`; caller `nvEvoArmLightweightSupervisor`, `nvkms-evo.c:529-560`) — and (b) RM-internal modeset start/end notification consumed inside kernel RM for bandwidth allocation (`kern_disp.c:1968-2010`), which a GSP-RM KMD does not service directly. Consequence for gate 5 **[A]**: a first *full* modeset must **not** arm the lightweight supervisor (planner rejects it), and the final step explicitly disarms (`bArmLWSV=false`) so no stale armed state survives. What the host must do when a full-supervisor SV fires remains OQ-1.

## Rollback (on any failure)

Reverse order over exactly the completed mutating prefix (`rollback_plan`): DP_CTRL disable-link-config (cmd bit 31) → OD packet transmission disable (`SET_OD_PACKET` with ENABLE=0; `SET_OD_PACKET_CTRL 0x730289` is HDMI-only in open nvkms, `nvkms-evo1.c:251`, and excluded) → main-link power-down → monitor power off → SOR flush exit. Audio stays disabled and the SOR assignment stays in place (no unassign exists); display objects are left to normal KMD teardown (free handle order: NVC670 before NV04_DISPLAY_COMMON). Rollback steps are themselves gate-5 mutating.

## Gate 5a / 5b split (X6 decision, G5-3c)

**[A]** Decision recorded as code: `GateTier { PreGate5, Gate5aRm, Gate5bModeset }` + `gate_tier()` over `StepKind` (exhaustive match — adding a kind forces a tier decision). **Gate5a (RM-only)** = ASSIGN_SOR, AUX sink-power/post-LT (DP_AUXCH_CTRL sink config), NOTIFY_LT bracket, DP_CTRL train, DP_CONFIG_STREAM, verify readback, and their undos — no EVO alloc/kick/UPDATE step and no modeset-envelope kind (flush/audio/OD/monitor/FEC/LWSV/serializer-power) is classified 5a (unit-tested over all kinds). **Gate5b (modeset envelope)** = everything else mutating, issued with EVO head setup owned by `evo_bringup`/`scanout_plan`. Tier codes are `0x50/0x5a/0x5b`, deliberately never aliasing `Gate` codes (1/4/5) or hw_gate kick slots — the X6 aliasing hazard is removed by construction for this model's vocabulary. (`VerifyLinkConfig` is a gate-1 read-only control used in 5a context.)

OQ-2 decision in code: the serializer MAIN_LINK_POWER_DOWN/UP bracket is now behind `SequenceOptions::serializer_main_link_power`. `plan_sequence` (DEFAULT) still emits it — pinned byte-identical by test for additive compatibility — while `SequenceOptions::GSP_RM` omits exactly those two steps, matching nouveau's GSP-RM DP_CTRL-only training. New KMD wiring should use `plan_sequence_with_options(.., &SequenceOptions::GSP_RM)`.

## Executor time budgets (Gate5a)

**[A]** Additive policy table for the KMD executor (`step_budget()` / `plan_gate5a_worst_case_ms()` / `classify_hung_call()`): per-step worst-case ms + wait class. These are **executor policy bounds, not RM guarantees**, grounded in open retry bounds (DP_CTRL `retryTimeMs` protocol ≤3/config; post-LT 200 ms timer; AUX defer retries in `EvoAuxBus`) and capped under the KMD GSP poll ceiling (4 s, `POLL_LIMIT` in `kernel-wddm`). Values: allocs 1000 ms; ASSIGN_SOR/flush/power/monitor 250 ms; DP_CTRL attempt 2000 ms (RetryAfterMs); AUX sink-power 150 ms, post-LT adjust 200 ms (AuxDeferRetry); all other sync controls 50 ms. Hand-summed Gate5a worst case for the canonical GSP_RM plan: 2450 ms (250+50+2000+50+50+50). Hung-call rule: elapsed > budget ⇒ `OverBudgetSaturated` — never blind-retry a synchronous control (it may still complete in RM); with journal intent written before issue (KMD wiring design), the safe state is Held + rollback of the completed prefix. PASSIVE_LEVEL waits only; journal appends stay change-only.

## Gate discipline

**[V]** Every mutating step has `min_gate == Gate5`; read-only/alloc steps are gate-1 eligible; **no step is gate-4a** (gate 4a is AUX-only, owned by `dp_train_sequence`). `can_issue_at_code` denies unknown codes (0,2,3,≥6). `hw_gate::evaluate_gate` is deny-by-default (no opt-in ⇒ `Deny(NoOptIn)` even at slot 5), and an allowed hw_gate slot 4 still issues no mutating step — both facts are unit-tested.

## Open questions (never guess)

- **OQ-1 (supervisor host duty):** what, if anything, must the host do on SV1/SV2/SV3 under GSP-RM (notifier ack? stall-lock release timing vs EVO kick)? Open nvkms shows no host handler; the GSP firmware side is not in the open tree. UNVERIFIED.
- **OQ-2 (main-link power ordering): largely resolved.** Under GSP-RM, nouveau training is DP_CTRL only (`r535_dp_train_target`/`r535_dp_train`, `r535/disp.c:958-1024`) with **no** MAIN_LINK_CTRL call anywhere in `r535/disp.c` — RM/GSP powers the transmitter inside DP_CTRL for non-eDP SST. Non-GSP nouveau instead does `links()` (sink config) → `dp->power(ior, nr)` → train-loop (`nvkm/engine/disp/dp.c:418-430`). DPLib likewise only calls `configurePowerState(true)` for eDP/panel-power paths (`dp_connectorimpl.cpp:4479`, `dp_deviceimpl.cpp:1347-1357`). Residual: this model's explicit POWERDOWN/POWERUP steps come from the nvkms *serializer* path, not the DPLib/GSP path — the KMD lead should decide keep-vs-drop before wiring (steps retained here under additive-only constraint). Also note nouveau GSP treats `err!=0` as failure (`ret=-EIO`, `r535/disp.c:1007-1009`), diverging from DPLib's status-only rule.
- **OQ-3 (monitor power placement):** `SET_MONITOR_POWER ON` position vs the EVO pushbuffer kick is unspecified in open code (DPMS path is separate from modeset). Model places it after link verify, before AVI.
- **OQ-4 (assign vs core-channel alloc):** fresh-boot order of ASSIGN_SOR vs core-channel allocation (`nvkms-evo.c:5562` resume-hang comment). Model: allocs → queries → assign; confirm no boot display is lit (GET_ACTIVE stale bit) before assigning.
- **OQ-5 (NVC670 counts on GA104 GSP-RM): RESOLVED (X1).** The root alloc sends empty params under GSP-RM (nouveau argc=0, `r535/disp.c:1428-1429`; this repo's KMD passes `&[]`). `numHeads/numSors` are no longer carried by the alloc step; GET_NUM_HEADS/SUPPORTED remain validation-only preconditions.
- **OQ-6 (OD packet HDR bytes):** header fixes sizes (GCP HDR+7, AVI HDR+14, audio HDR+11) but not the numeric HDR type/version bytes; the "audio infoframes before a GCP AVMute Enable" sentence (`ctrl0073specific.h:1685`) also reads ambiguously against "AVMute Enable before modeset". Audio packets are excluded (audio disabled).
- **OQ-7 (retry vs fake training): RESOLVED as host policy (G5-3e).** Fallback/retry policy lives in the *client*, not GSP firmware: DPLib (the library a Windows DD also compiles — same `src/common/displayport`) retries ≤3/config then walks the fallback ladder (`dp_evoadapter.cpp:1510-1675`); nouveau GSP client likewise retries ≤3 on `-EAGAIN` with `retryTimeMs` then fails (`r535_dp_train_target`, `r535/disp.c:958-1024`) — neither ever sets FAKE_LINK_TRAINING. The fake-force exists only in nvkms's serializer fallback (`nvkms-evo.c:9486-9500`), a Linux-serializer-local workaround. Decision: gate-5 KMD uses the DPLib ladder (modeled); FAKE_LINK_TRAINING is rejected for the real modeset path (it trains nothing). Residual UNVERIFIED: stock Windows DD's exact `force` flag source/values (DD source not open) — would be settled by a [VM]/[H] DP_CTRL capture showing cmd bits on failure.
- **OQ-9 (downspread + post-LT adjust): RESOLVED (G5-3e).** Downspread: `dp_ctrl_words_full_ds(force_disable_downspread)` sets USE_DOWNSPREAD_FORCE(bit8)+DISABLE_DOWNSPREAD(bit2) exactly when DPLib does (unsupported/disabled/regkey, `dp_evoadapter.cpp:1422-1427`); `dp_ctrl_words_full` keeps default-off for compatibility. Post-LT bounds evidenced: ≤6 adjust requests within 200 ms (`DP_POST_LT_ADJ_REQ_LIMIT`/`TIMER`, `displayport.h:881-882`; loop `dp_connectorimpl.cpp:6950+`) — now consts `POST_LT_ADJ_REQ_LIMIT`/`_TIMER_MS` and the AuxPostLtAdjust budget (200 ms).
- **OQ-10 (DP2 rate ladder): DECISION RECORDED — DP1-only, fail-closed (G5-3e).** DPLib's `lowerConfig` walks a policy rate list including 128b/132b UHBR rates (`dp_linkconfig.cpp:36-73,104-114`; header DP2 codes in `DP_GET_LINK_CONFIG`, `ctrl0073dp.h:1347-1360`). This model covers the DP1 DPCD ladder [0x1e,0x14,0x0a,0x06] (≤8.1 Gbps, our GA104 panel target HBR3); on DP2 codes `advance_train` follows the generic `lowerConfig` shape (lanes/2 when no lower DP1 rate) and ultimately fails closed — never invents a UHBR rate. Extending to UHBR requires the DPLib policy table (sink-dependent rate list), recorded as future work, not guessed.
- **OQ-11 (pre/postLinkTraining hooks): mostly resolved.** Open Linux provider defaults are no-ops (`dp_evoadapter.h:71-80`); in the open tree flush is handled by the nvkms serializer wrapper around DP_CTRL (`SetSORFlushMode`, `nvkms-evo.c:9440-9510`) and audio by `SetDpAudioEnable` separately — matching this model's separate flush/audio steps. Residual UNVERIFIED: the Windows DD overrides named in the header comment are not in open sources; whether stock Windows calls them inside the NOTIFY_LT bracket cannot be checked here.
- **OQ-12 (CONFIG_STREAM timing values): RESOLVED (G5-3d/Y6).** `dp_stream_params::compute_dp_stream_watermark` ports nouveau `nv50_sor_dp_watermark_sst` (`dispnv50/disp.c:1607-1741`) exactly (tuSize=64, DSC off): hand-verified 1080p60 HBR2x1 = (wm 20, hBlankSym 947, vBlankSym 6796), HBR3x4 = (20, 1449, 10241) — nouveau symbol-rate units (Z2). `DpConfigStreamParams::apply_stream_params` wires the result in without changing the default plan shape (`sst_default` still zeroes until applied — the KMD must apply before issuing). Undo encoding confirmed per header doc: with `bEnableOverride=0` "none of the remaining settings have any effect" (`ctrl0073dp.h:1443-1445`), which is what `RbDpConfigStreamDisable` emits. G5-6f REA extended the search to both open clients: nouveau r535/r570 issue `DP_CONFIG_STREAM` only in dp_sst/dp_vcpi enable paths and nvkms DPLib only in `configureSingleStream`/`configureMultiStream` (always `bEnableOverride=NV_TRUE`); neither tree ever issues the undo, and `DP_CMD_DISABLE_LINK_CONFIG` is defined (nouveau `disp.h:550`) but never set by any open client — so the undo encoding above is inert as a disable and its ordering vs DP_CTRL-disable is UNVERIFIED (see `docs/GATE5_ROLLBACK.md` X9). **[A]**
- **OQ-8 (DP_CTRL at gate 4a):** `dp_train_sequence` emits DP_CTRL set-link steps in its ladder; this model forbids DP_CTRL below gate 5. Reconcile the ladder owner before wiring either into the KMD.
