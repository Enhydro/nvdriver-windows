# `SYSTEM_GET_ACTIVE` `0x1f` offline analysis (G1-B1, G-ACC-3)

**Status: `[A]` static analysis of open headers and nouveau, plus `[V]` repo codec facts. No VM, GPU or host action was run. The `0x1f` cause is not proven; this document ranks the hypotheses and names the read-only discriminator.** Clean-room sources only: `open-gpu-kernel-modules` 620.85 (`OG:`) and `linux-nouveau` (`NV:`), plus this repo.

## 1. What the control does

| Fact | Open source |
|---|---|
| `NV0073_CTRL_SYSTEM_GET_ACTIVE` returns the active displayId for one head; `displayId == 0` means no display is active. `subDeviceInstance` selects the subdevice (0 = default), `head` is the head index, and flags can limit the search to a client. The 620.85 header also exposes a GOP-stale output flag and a `staleSorIndex` output. Documented statuses: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`, `NV_ERR_INVALID_ARGUMENT`. | `OG: src/common/sdk/nvidia/inc/ctrl/ctrl0073/ctrl0073system.h:608-658` |
| `nvkms` loops `head = 0 .. numHeads`, sets `head`, sets `flags = CLIENT_DISABLE` (0), calls the control with `sizeof(activeDpysParams)`, and uses `displayId`. | `OG: src/nvidia-modeset/src/nvkms-rm.c:1329-1352` |
| nouveau r570 sets `subDeviceInstance = 0`, `head = head`, leaves flags 0, pushes `sizeof(*ctrl)`, and reads `displayId`. | `NV: nvkm/subdev/gsp/rm/r570/disp.c:229-252` |
| Our KMD loops four heads, sets subdevice 0/head/flags 0, encodes the 20-byte struct, decodes `displayId` and `staleSorIndex`, and logs `EvoAct`. | `kernel-wddm/src/gsp_session/ampere.rs:1998-2040`; `src/nvidia/src/gpu/display/head_readback.rs:145-175` |

## 2. Version matrix (the key mismatch)

| Source | Command | Params size | Fields | Notes |
|---|---|---|---|---|
| nouveau r535 | `0x730126` | 16 B | `subDeviceInstance, head, flags, displayId` | older command ID (`NV: r535/nvrm/disp.h:271-277`) |
| nouveau r570 | `0x73010c` | 16 B | same four fields | **matches our command ID** (`NV: r570/nvrm/disp.h:213-219`) |
| open-gpu 620.85 | `0x73010c` | 20 B | four fields + `staleSorIndex` | **matches our encoder** (`OG: ctrl0073system.h:660-670`) |
| our KMD codec | `0x73010c` | 20 B | four fields + `staleSorIndex` | R620 struct over an R570 RM (`head_readback.rs:17,55`) |

The command ID and the RPC header are not the first suspects `[A]`:

- The R570 GSP-RM transport uses the `rpc_gsp_rm_control_v03_00` relay with `params[]` at offset `0x18` (`NV: r535/nvrm/ctrl.h:11-20`, `NV: r535/ctrl.c:66-88`). Our `ampere_rm_ctrl_r570` writes the same 0x18-byte header and params at `0x18` (`kernel-wddm/src/gsp_session/ampere.rs:1571-1598`).
- The 620.85 open relay has a longer header and puts `params[]` at `0x28` (`OG: src/nvidia/generated/g_rpc-structures.h:1541-1553`). That is the R620 layout, not the R570 transport we use.
- The command `0x73010c` is exactly the R570 ID; the R535 ID `0x730126` is a different generation.

**So the leading anomaly is the params struct size**: our codec uses the 620.85 20-byte struct against an R570 GSP-RM whose own open client sends 16 bytes. `[A]`

## 3. Hypotheses, ranked

| # | Hypothesis | For | Against / open | Discriminator |
|---|---|---|---|---|
| H1 (leading) | The R570 RM rejects `paramsSize = 20` for a 16-byte control and returns `NV_ERR_INVALID_ARGUMENT` (`0x1f`) on every head. | R570 header is 16 B; our code is 20 B; the failure is on all heads; command and RPC header match R570. | The R570 control dispatcher may ignore trailing bytes; `0x1f` could name a different argument; no open source shows the internal size check. | Send the 16-byte R570 struct over the same wrapper and read status/displayId. |
| H2 | The RPC wrapper still puts a field at the wrong offset for the R570 relay (the 0x18 vs 0x28 question). | The 620.85 relay is 16 bytes longer; our code comment already flags that difference. | Our wrapper matches the R535/R570 0x18 relay exactly; the other display controls on the same wrapper returned coherent data (`EvoSup 0x7f00`, `EvoHot 0x800`). | A 16-byte request that still returns `0x1f` while another 5a control succeeds. |
| H3 | Head/subdevice/flags semantics are wrong (e.g. head is a mask, or flags must be nonzero). | Some RM controls use masks; the header defines a CLIENT flag. | nouveau r570 uses the same `head` index, `subDeviceInstance = 0`, flags 0; we match that. | Vary only one field at a time in a read-only probe. |
| H4 | `GET_ACTIVE` is not served to this display-common object/client on R570 GSP-RM. | `0x1f` can be a generic argument/route rejection. | The control exists in the R570 header and nouveau calls it on `disp->rm.objcom`; our other 0x73 controls work. | Same request on the exact nouveau object path (or compare the object handle). |
| H5 | The display-common object handle is wrong. | A wrong handle can produce an argument error. | `EvoSup`/`EvoHot`/`EvoDfp` use the same display path and returned coherent values. | Prove the handle value against the gate-1 allocation records. |
| H6 | A different size/alignment rule (e.g. reply shorter than 20, or `paramsSize` not matching the RPC length). | `0x1f` is documented; the RPC layer may check length. | 20 is 4-byte aligned; our wrapper sends `0x18 + 20`; the reply copy is bounded. | Record `paramsSize`, RPC length, and reply length together in the probe. |

## 4. Why the earlier "16-byte read" was unreproducible — and what it means now

The G5-7 audit removed the `GATE_STATUS.md:37` claim that "the boot-probe path sends a 16-byte buffer at `ampere.rs:2464`" `[A]`:

- `ampere.rs:2464` is a scratch-copy loop, not a `GET_ACTIVE` call.
- The current encoder is 20 bytes (`head_readback.rs:55,145-164`) into a 64-byte buffer (`ampere.rs:1998-2007`).
- `RM_DISPLAY_CTRL.md:9,73` describes the 20-byte 620.85 struct.

That correction was right about the **citation** and the **current code** `[A]`. The new R570 evidence re-opens the **size**: 16 bytes is what the R570 client sends, and our KMD uses the R570 GSP-RM. The old claim's conclusion ("16-byte path explains it") therefore deserves a read-only re-test, not a dismissal. The honest status is **G1-B1 open**, with H1 as the leading testable hypothesis `[A]`.

## 5. Read-only discriminator (proposed; needs approval)

A single bounded read-only probe, no mutating controls `[A]`:

1. Encode the 16-byte R570 struct (`subDeviceInstance=0`, `head=0..3`, `flags=0`) and send it through `ampere_rm_ctrl_r570` to the display-common object with `0x73010c`.
2. Record `rm_status`, the 16 raw reply bytes, and the RPC reply length for each head.
3. Repeat with the current 20-byte codec and record the same fields.
4. Do not write DPCD, do not allocate EVO channels, do not kick, and do not change the gate/stage files.

Expected outcomes `[A]`:

| 16-byte result | 20-byte result | Reading |
|---|---|---|
| `NV_OK` + displayId | `0x1f` | H1 confirmed; the R570 codec must be 16 bytes (or versioned). |
| `0x1f` | `0x1f` | H1 weakened; move to H2/H4/H5 (RPC relay, object/client, or support). |
| other status | `0x1f` | A different argument is named; record it and stop. |

This is a plan, not a run. The exact stage description for the first user-approved VM run (order, bounds, klog fields, abort conditions, decision tree) is [GET_ACTIVE_PROBE_STAGE.md](GET_ACTIVE_PROBE_STAGE.md). The 5a dispatcher must not execute until the probe returns a documented result and the "no boot display active" precondition is recorded.

## 6. Open questions

- Does the R570 RM check `paramsSize` strictly for `GET_ACTIVE`, and does it return `NV_ERR_INVALID_ARGUMENT` or `NV_ERR_INVALID_PARAM_STRUCT` for a size mismatch? `[A]` (not shown in open sources)
- Is the R570 firmware's client struct exactly 16 bytes (the Linux client header says so; the firmware could differ)? `[A]`
- Is `staleSorIndex` absent in R570, and is reading bytes 16-20 from a 16-byte reply safe on every reply path? `[A]`
- Which argument does `0x1f` name in this path: `paramsSize`, `head`, flags, subdevice, or the object/client? `[A]`
- Does the display-common object handle used by the KMD equal the one nouveau uses (`disp->rm.objcom`)? `[A]`
- Does `GET_ACTIVE` require the head to be routed/active, or does it return `NV_OK` + 0 for an inactive head (the documented empty-head result)? `[A]`
- Why did `EvoAct` return `0x1f` on all four heads while `EvoSup`/`EvoHot` succeeded on the same path? `[A]`
- Is the reply length from the RPC `plen` exactly 16/20 bytes, and does the wrapper's `take` bounded copy hide a short reply? `[A]`
- Does the 620.85 `staleSorIndex` field exist in any R570 build, or is it R620+ only? `[A]`
- Would a versioned codec (R570 16 / R620 20) be safer than a single 16-byte codec for this KMD? `[A]`

## 7. Impact and next steps

- **G1-B1 remains open** `[A]`. The 5a precondition "no boot display active" cannot be recorded until `GET_ACTIVE` returns a documented result. The 5a dispatcher design uses this read (see [GATE5A_DISPATCHER_DESIGN.md](GATE5A_DISPATCHER_DESIGN.md)).
- **Docs to annotate:** [GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md) row 8 says `20 B (abi codec)`; that is the 620.85 size and conflicts with the R570 16-byte header. [RM_DISPLAY_CTRL.md](RM_DISPLAY_CTRL.md) §GET_ACTIVE says 20 bytes from the same 620.85 header. Both should carry a one-line pointer to this analysis the next time they are edited.
- **Codec prep (G-ACC-4, in the tree, not wired):** `GetActiveWireFormat::{R570, R620}`, `encode_system_get_active_variant`, `decode_system_get_active_probe`, and `GetActiveProbeResult::klog_words` are added in `head_readback.rs`; layout/round-trip tests cover 16/20 and short replies. The 20-byte default and all existing callers are unchanged. The KMD call site is still the only code needed before the probe.
- **Tests still owed with the fix:** a source test that the KMD's `GET_ACTIVE` call site uses the chosen version. The current `head_readback.rs:1027` test pins `SYSTEM_GET_ACTIVE_SIZE == 20`; it must be versioned or changed with the fix.
- **No driver logic is changed by this document.** G-ACC-3 changed only the test guard; G-ACC-4 adds the pure codec variant and its tests, with no KMD call site and no default change.

## 5. Item-4 landing (G5-3, offline)

Additive codec in `nv-win-abi`: `SystemGetActive16` (16 B, R570 form: sub@0 head@4 flags@8 displayId@12), `decode_get_active_reply` dispatching V16/V20 by length, and the classification const `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE_IS_READ_ONLY = true` (read-only query, gate-1 eligible — nothing about either generation mutates state). The discriminator probe now has both wire forms available; sending the 16-byte form remains a read-only VM step for the orchestrator-approved run (H1 test), not executed here. Classification does not change with generation: both forms are the same command `0x73010c`.
