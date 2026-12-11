# Gate 1 RM control audit

Gate 1 runs display discovery and state readback. Its probe helpers must not issue RM controls that assign outputs,
program links, write display instance-memory registers, or submit display-engine work. Run
`python3 tools/audit_gate1_rm_controls.py` to check the audited helper bodies and gate thresholds.

## Controls reachable from gate 1

| Control ID | Open header name | Gate-1 verdict |
| --- | --- | --- |
| `0x20800a01` | `NV2080_CTRL_CMD_INTERNAL_DISPLAY_GET_STATIC_INFO` (`ctrl2080internal.h`) | Read-only query |
| `0x20800a5c` | `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE` (`ctrl2080internal.h:1480`) | Read-only query; zeroed 2128 B request, firmware fills the vector table (G5-4d probe; refusal `0x56`/`0x1b` is a clean non-fatal outcome, never retried) |
| `0x00800292` | `NV0080_CTRL_CMD_GPU_GET_CLASSLIST_V2` (`ctrl0080gpu.h`) | Read-only query |
| `0x50700709` | `NV5070_CTRL_CMD_SYSTEM_GET_CAPS_V2` (`ctrl5070.h`) | Read-only query |
| `0x73010c` | `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE` (`ctrl0073system.h`) | Read-only query; the 20-byte R620 request is the current codec, and the 16-byte R570 variant is the G1-B1 probe ([GET_ACTIVE_PROBE_STAGE.md](GET_ACTIVE_PROBE_STAGE.md)) |
| `0x73028b` | `NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO` (`ctrl0073specific.h`) | Read-only query |
| `0x731360` | `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG` (`ctrl0073dp.h`) | Read-only query |
| `0x730104` | `NV0073_CTRL_CMD_SYSTEM_GET_SCANLINE` (`ctrl0073system.h`) | Read-only query |
| `0x730105` | `NV0073_CTRL_CMD_SYSTEM_GET_VBLANK_COUNTER` (`ctrl0073system.h`) | Read-only query |
| `0x730287` | `NV0073_CTRL_CMD_SPECIFIC_GET_ALL_HEAD_MASK` (`ctrl0073specific.h`) | Read-only query |
| `0x730107` | `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED` (`ctrl0073system.h`) | Read-only query |
| `0x730102` | `NV0073_CTRL_CMD_SYSTEM_GET_NUM_HEADS` (`ctrl0073system.h`) | Read-only query |
| `0x730108` | `NV0073_CTRL_CMD_SYSTEM_GET_CONNECT_STATE` (`ctrl0073system.h`) | Cached query with DDC and load detection disabled (`flags=0x31`) |
| `0x730240` | `NV0073_CTRL_CMD_SPECIFIC_GET_TYPE` (`ctrl0073specific.h`) | Read-only query |
| `0x731140` | `NV0073_CTRL_CMD_DFP_GET_INFO` (`ctrl0073dfp.h`) | Read-only query |
| `0x730245` | `NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2` (`ctrl0073specific.h`) | EDID read transaction; does not assign or program a display |
| `0x730250` | `NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA` (`ctrl0073specific.h`) | Read-only query |

## Mutating controls kept out of gate 1

| Control ID | Open header name | Verdict / placement |
| --- | --- | --- |
| `0x20800a49` | `NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM` (`ctrl2080internal.h`) | Mutating register setup; gate 2+ only |
| `0x20800a58` | `NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` (`ctrl2080internal.h`) | Mutating channel setup; gate 2+ only |
| `0x731152` | `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` (`ctrl0073dfp.h`) | Mutates SOR ownership; removed from diagnostics |
| `0x731365` | `NV0073_CTRL_CMD_DP_SET_MANUAL_DISPLAYPORT` (`ctrl0073dp.h`) | Mutating; removed from diagnostics |
| `0x731343` | `NV0073_CTRL_CMD_DP_CTRL` (`ctrl0073dp.h`) | Training/configuration control; not used by gate 1 |
| `0x731341` | `NV0073_CTRL_CMD_DP_AUXCH_CTRL` (`ctrl0073dp.h`) | Request-dependent; AUX writes are mutating, absent from gate 1 |
| `0x731356` | `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL` (`ctrl0073dp.h`) | Mutating link control; absent from gate 1 |
| `0x731144` | `NV0073_CTRL_CMD_DFP_SET_ELD_AUDIO_CAPS` (`ctrl0073dfp.h`) | Mutating; absent from gate 1 |
| `0x73136a` | `NV0073_CTRL_CMD_DP_SET_MSA_PROPERTIES` (`ctrl0073dp.h`) | Mutating; absent from gate 1 |

The gate still creates RM client/device/subdevice/display objects and the display root because the read queries require
those handles. These object allocations consume RM resources; the audit classifies the *controls* above and does not
claim that object construction is side-effect-free. Any gate-1 run must remain an offline-reviewed diagnostic step.
