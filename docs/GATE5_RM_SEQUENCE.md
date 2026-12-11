# Gate-5 RM sequence around a first modeset (excluding the EVO pushbuffer)

**[A]** Static REA from open-gpu-kernel-modules 620.85 headers and `nvidia-modeset` call sites only; **[V]** offline tests in `src/nvidia/src/gpu/display/gate5_rm_sequence_model.rs`. No VM or hardware execution. This sequence is the GSP-RM control envelope around a first modeset on displayId `0x800` (DP-A); the EVO Core/Window pushbuffer kick itself is owned by `evo_bringup`/`scanout_plan` and is deliberately not duplicated here. AUX-channel training at gate 4a is owned by `dp_train_sequence` and is not repeated here.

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
| 2 | AllocNvc670Display | class `0xc670` | 12 B: heads@0 sors@4 dsis@8 | Alloc / 1 | counts > 0 → NVC670 handle |
| 3 | GetNumHeads | `0x730102` | 12 B: sub@0 flags@4 numHeads@8 | RO / 1 | — → numHeads > 0 |
| 4 | GetSupported | `0x730107` | 12 B: sub@0 displayMask@4 maskDDC@8 | RO / 1 | — → 0x800 in mask |
| 5 | GetAllHeadMask | `0x730287` | 8 B: sub@0 headMask@4 | RO / 1 | — → head mask known |
| 6 | DfpGetInfo | `0x731140` | 16 B: sub@0 displayId@4 flags@8 uhbr@12 | RO / 1 | — → signal bits 2:0 == 3 (DP) |
| 7 | GetLinkConfigBaseline | `0x731360` | 24 B (abi codec) | RO / 1 | — → baseline (untrained: lane 0) |
| 8 | GetActive | `0x73010c` | 20 B (abi codec) | RO / 1 | — → head active/stale known |
| 9 | DpAudioMuteEnable | `0x731359` | 12 B: sub@0 displayId@4 mute@8 (=1) | Mut / 5 | audio → muted (`nvkms-hdmi.c:914`) |
| 10 | DfpAudioDisable | `0x731150` | 12 B: sub@0 displayId@4 enable@8 (=0) | Mut / 5 | muted → audio disabled |
| 11 | AssignSor | `0x731152` | 80 B: displayId@4 exclude@8 flags@76; out masks@24 | Mut / 5 | no SOR → SOR assigned; must precede modeset + LT (`ctrl0073dfp.h:545`) |
| 12 | SorFlushEnter (retrain only) | `0x50700457` | 20 B: sor@4 enable@8 headMask@12 | Mut / 5 | active head → flushed (`nvkms-evo.c:9443`) |
| 13 | MainLinkPowerDown | `0x731356` | 12 B: ctrl@8 (=0) | Mut / 5 | link → down (known state) |
| 14 | OdPacketGcpAvMuteEnable | `0x730288` | 60 B: transmit@8 size@12 (=10) packet@21 | Mut / 5 | before modeset start (`ctrl0073specific.h:1680`) |
| 15 | DpCtrlTrain | `0x731343` | 28 B (abi codec): cmd@8=data lane/bw + EF, MST bit clear | Mut / 5 | → trained; `err@16` must be clean; retry bounded |
| 16 | SorFlushExit (retrain only) | `0x50700457` | enable=0 | Mut / 5 | flushed → out of flush |
| 17 | MainLinkPowerUp | `0x731356` | ctrl@8 (=1) | Mut / 5 | down → up |
| 18 | VerifyLinkConfig | `0x731360` | 24 B | RO / 1* | readback == requested lane/BW |
| 19 | MonitorPowerOn | `0x730295` | 20 B: powerState@8 (=1) headIdx@12 | Mut / 5 | panel off → on (OQ-3 placement) |
| 20 | OdPacketAviEnable | `0x730288` | size=17 (HDR+14) | Mut / 5 | after modeset, before AVMute disable |
| 21 | OdPacketGcpAvMuteDisable | `0x730288` | size=10 | Mut / 5 | after modeset end |
| 22 | DisarmLightweightSupervisor | `0x73012f` | 20 B: bArm@8 (=0) | Mut / 5 | LWSV explicitly disarmed (never armed here) |

*Step 18's control is read-only, but it only has meaning inside the gate-5 envelope after training.

Status handling **[A]**: all controls return `NV_OK` / `NV_ERR_INVALID_ARGUMENT` / `NV_ERR_INVALID_PARAM_STRUCT` (+ `NV_ERR_NOT_SUPPORTED` where documented). DP_CTRL additionally returns `NVOS_STATUS_ERROR_RETRY` with `retryTimeMs@20` (`ctrl0073dp.h:430-439`) and the `err@16` bitfield (error bits 0,1,2,4,5,6,7,29,30,31; `ctrl0073dp.h:545-575`). The model retries at most `MAX_DP_CTRL_ATTEMPTS (3)` times, never on invalid-parameter (bit 30), and never falls back to fake training — unlike open nvkms, which forces `FAKE_LINK_TRAINING` after a failure (`nvkms-evo.c:9492-9500`, OQ-7).

Enhanced framing / MST **[A]**: first modeset is SST-only — DP_CTRL `cmd` bit 4 (FORMAT_MODE) stays 0 (single-stream), bit 7 (SET_ENHANCED_FRAMING) set with data bit 18 set, mirroring `nvkms-evo.c:9458-9476` with `isMST=false`. MST enable would additionally require the DPCD MSTM_CTRL write (`nvkms-evo.c:9427-9440`), out of scope here.

SOR assignment details **[A]**: `DFP_ASSIGN_SOR (0x731152)` params (`ctrl0073dfp.h:608-619`, 80 B gcc-verified): subDeviceInstance@0, displayId@4, sorExcludeMask@8 (u8), slaveDisplayId@12, forceSublinkConfig@16, bIs2Head1Or@20 (NvBool), sorAssignList@24 (4×u32 out), sorAssignListWithTag@40 (4×8 B out), reservedSorMask@72 (u8), flags@76. Failure statuses: `NV_ERR_INVALID_ARGUMENT`, `NV_ERR_NOT_SUPPORTED` (`ctrl0073dfp.h:595-598`). The model uses `flags=_AUDIO_DEFAULT (0)` because audio is disabled; `_AUDIO_OPTIMAL (1)` fails when no audio-capable SOR exists. Post-condition: `covers_display()` over `sorAssignList`.

## Supervisor interrupts SV1/SV2/SV3

**[A]** Searched open `nvidia-modeset` sources (`src/nvidia-modeset/src/*.c`): there are no SV1/SV2/SV3 constants and no host-side supervisor interrupt handler. The only host-visible surfaces are (a) `ARM_LIGHTWEIGHT_SUPERVISOR (0x73012f)` — arming promises the next update needs nothing beyond a stall-lock change; after SV3 it auto-disarms; explicit disarm after every modeset is recommended because null modesets never trigger the supervisor (`ctrl0073system.h:1585-1592`; caller `nvEvoArmLightweightSupervisor`, `nvkms-evo.c:529-560`) — and (b) RM-internal modeset start/end notification consumed inside kernel RM for bandwidth allocation (`kern_disp.c:1968-2010`), which a GSP-RM KMD does not service directly. Consequence for gate 5 **[A]**: a first *full* modeset must **not** arm the lightweight supervisor (planner rejects it), and the final step explicitly disarms (`bArmLWSV=false`) so no stale armed state survives. What the host must do when a full-supervisor SV fires remains OQ-1.

## Rollback (on any failure)

Reverse order over exactly the completed mutating prefix (`rollback_plan`): DP_CTRL disable-link-config (cmd bit 31) → OD packet transmission disable (`SET_OD_PACKET` with ENABLE=0; `SET_OD_PACKET_CTRL 0x730289` is HDMI-only in open nvkms, `nvkms-evo1.c:251`, and excluded) → main-link power-down → monitor power off → SOR flush exit. Audio stays disabled and the SOR assignment stays in place (no unassign exists); display objects are left to normal KMD teardown (free handle order: NVC670 before NV04_DISPLAY_COMMON). Rollback steps are themselves gate-5 mutating.

## Gate discipline

**[V]** Every mutating step has `min_gate == Gate5`; read-only/alloc steps are gate-1 eligible; **no step is gate-4a** (gate 4a is AUX-only, owned by `dp_train_sequence`). `can_issue_at_code` denies unknown codes (0,2,3,≥6). `hw_gate::evaluate_gate` is deny-by-default (no opt-in ⇒ `Deny(NoOptIn)` even at slot 5), and an allowed hw_gate slot 4 still issues no mutating step — both facts are unit-tested.

## Open questions (never guess)

- **OQ-1 (supervisor host duty):** what, if anything, must the host do on SV1/SV2/SV3 under GSP-RM (notifier ack? stall-lock release timing vs EVO kick)? Open nvkms shows no host handler; the GSP firmware side is not in the open tree. UNVERIFIED.
- **OQ-2 (main-link power ordering):** is POWERDOWN→train→POWERUP the required order, or does DP_CTRL power the link itself (DP-lib path `nvDPDeviceSetPowerState`, `nvkms-rm.c:2699`)? Model order is inferred; verify against a trace.
- **OQ-3 (monitor power placement):** `SET_MONITOR_POWER ON` position vs the EVO pushbuffer kick is unspecified in open code (DPMS path is separate from modeset). Model places it after link verify, before AVI.
- **OQ-4 (assign vs core-channel alloc):** fresh-boot order of ASSIGN_SOR vs core-channel allocation (`nvkms-evo.c:5562` resume-hang comment). Model: allocs → queries → assign; confirm no boot display is lit (GET_ACTIVE stale bit) before assigning.
- **OQ-5 (NVC670 counts on GA104 GSP-RM):** exact `numHeads/numSors/numDsis` source values (GET_NUM_HEADS client-flag semantics vs chip caps) and whether GSP-RM expects them at all.
- **OQ-6 (OD packet HDR bytes):** header fixes sizes (GCP HDR+7, AVI HDR+14, audio HDR+11) but not the numeric HDR type/version bytes; the "audio infoframes before a GCP AVMute Enable" sentence (`ctrl0073specific.h:1685`) also reads ambiguously against "AVMute Enable before modeset". Audio packets are excluded (audio disabled).
- **OQ-7 (retry vs fake training):** open nvkms retries once then forces fake link training (`nvkms-evo.c:9486-9500`). The model instead bounds retries (3) then rolls back; the stock-Windows behavior is unknown. UNVERIFIED.
- **OQ-8 (DP_CTRL at gate 4a):** `dp_train_sequence` emits DP_CTRL set-link steps in its ladder; this model forbids DP_CTRL below gate 5. Reconcile the ladder owner before wiring either into the KMD.
