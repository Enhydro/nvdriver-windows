# Display head/SOR/DP readback REA (GA104, read-only)

**[A]** Static analysis only. No VM execution, no hardware execution. All
offsets and command IDs below are read from the open headers in
`~/nvdriver-ref/open-gpu-kernel-modules` and cross-checked against
`~/nvdriver-ref/nvdriver` and `~/nvdriver-ref/linux-nouveau` where noted.
Reference trees are read-only. No proprietary binary, firmware blob, SDK
header, or decompiled listing is reproduced here; each row cites the open
header file and line that defines it.

Scope: the read-only RM controls and registers a WDDM KMD can use to
observe the live display state of a GA104 (Ampere) GPU **without**
submitting any method to the display engine: which heads are active, which
SOR/OR drives each display, protocol (DP/HDMI), DP link rate + lane count +
trained state, head raster timing (HTotal/VTotal/active/blank/pixel clock),
firmware surface address/pitch/format per window, connector/DDC/EDID
presence. The Rust implementation lives in
`src/nvidia/src/gpu/display/head_readback.rs` (byte-exact LE codecs, no
`unsafe`, no heap, no panics).

## Call order (read-only discovery)

**[A]** The safe order is: supported mask, per-head active display,
per-display type, OR info, connector data, DFP caps, DP link config,
connect state, EDID, scanline/vblank/raster/pixel-clock. Every step is a
pure query; none programs the head, SOR, or link. The order below matches
the open-modeset discovery path (`nvkms-rm.c`, `nvkms-evo3.c`) at a coarse
level and is safe to run before any Core/Window `UPDATE`.

1. `SYSTEM_GET_SUPPORTED` for the static display mask. **[A]**
2. `SYSTEM_GET_ACTIVE` per head (0..3) for the live `displayId`. **[A]**
3. `SPECIFIC_GET_TYPE` per set bit for CRT/DFP/TV class. **[A]**
4. `SPECIFIC_OR_GET_INFO` per display for SOR index, type, protocol. **[A]**
5. `SPECIFIC_GET_CONNECTOR_DATA` per display for connector index/type. **[A]**
6. `DFP_GET_INFO` per DFP display for signal/protocol caps. **[A]**
7. `DP_GET_LINK_CONFIG` per DP display for lane count + link BW. **[A]**
8. `SYSTEM_GET_CONNECT_STATE` with `METHOD_CACHED` for presence. **[A]**
9. `SPECIFIC_GET_EDID_V2` with `COPY_CACHE_YES` for EDID (no DDC). **[A]**
10. `SYSTEM_GET_SCANLINE` / `GET_VBLANK_COUNTER` per head for live raster
    position and vblank count. **[A]**
11. `SYSTEM_GET_RASTER_FRAME_LINE_PIXEL` (1 display) and
    `GSYNC_GET_EXACT_PIXEL_CLOCK` for line/pixel and exact pclk. **[A]**

Error codes for every control: `NV_OK (0x0)`, `NV_ERR_INVALID_PARAM_STRUCT
(0x3a)`, `NV_ERR_INVALID_ARGUMENT (0x1f)`; connect-state may also return
`NVOS_STATUS_ERROR_RETRY` with a `retryTimeMs` hint. Sources:
`inc/nvstatuscodes.h:27,60,87`. **[A]**

GSP-RM path on Ampere R570: all controls below are `NV04_DISPLAY_COMMON`
RM controls issued via the standard RM-control path, which on a GSP-RM
system is forwarded by GSP-RM firmware (`GSP_RM_CONTROL` RPC in
`src/nvidia/src/gpu/gsp_rpc.rs`). No direct BAR0 MMIO is needed for any
row; head raster totals and window surface state are **not** exposed as
BAR0 registers on Ampere — they live in EVO channel state and are observed
via the scanline/raster controls, not via MMIO peeks. **[A]**

## Read-only control catalog

Header root below is
`open-gpu-kernel-modules/src/common/sdk/nvidia/inc/`. **[A]**

### 1. Which heads are active — SYSTEM_GET_ACTIVE (0x73010c)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE (0x73010c)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:660` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:662` (message id `0x0c`),
  `ctrl/ctrl0073/ctrl0073system.h:664` (struct). **[A]**
- Struct `NV0073_CTRL_SYSTEM_GET_ACTIVE_PARAMS`, 20 bytes LE:
  `subDeviceInstance u32 @0` (in, 0), `head u32 @4` (in, 0..3),
  `flags u32 @8` (in, bit 0 `CLIENT`, bit 1 `GOP_STALE` output),
  `displayId u32 @12` (out, 0 = none),
  `staleSorIndex u32 @16` (out, valid only when `GOP_STALE=YES`). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read. GSP-RM: RM ctrl forwarded, no display kick. **[A]**

### 2. Static display set — SYSTEM_GET_SUPPORTED (0x730107)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED (0x730107)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:311` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:315` (struct). **[A]**
- Struct, 12 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayMask u32 @4` (out), `displayMaskDDC u32 @8` (out). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read of static connectivity tables. **[A]**

### 3. Presence without side effects — SYSTEM_GET_CONNECT_STATE (0x730108)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_CONNECT_STATE (0x730108)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:393` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:397` (struct). **[A]**
- Struct, 16 bytes LE: `subDeviceInstance u32 @0` (in),
  `flags u32 @4` (in; use `METHOD_CACHED 0x1` + `DDC_DISABLE`/`LOAD_DISABLE`
  for a side-effect-free poll), `displayMask u32 @8` (in/out, set bits are
  present on return), `retryTimeMs u32 @12` (out, valid on RETRY). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`, `NVOS_STATUS_ERROR_RETRY`. **[A]**
- Safe: yes when called with `CACHED`/`DDC_DISABLE`; default flags may do
  DDC/load detection (still no modeset, but not side-effect-free). **[A]**

### 4. Display class — SPECIFIC_GET_TYPE (0x730240)

- Control: `NV0073_CTRL_CMD_SPECIFIC_GET_TYPE (0x730240)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073specific.h:66` (cmd),
  `ctrl/ctrl0073/ctrl0073specific.h:70` (struct). **[A]**
- Struct, 12 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayId u32 @4` (in, exactly one bit), `displayType u32 @8` (out:
  `0` unknown, `1` CRT, `2` DFP, `3` TV). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT` (more than one bit set). **[A]**
- Safe: yes, pure read. **[A]**

### 5. Which SOR/OR drives it — SPECIFIC_OR_GET_INFO (0x73028b)

- Control: `NV0073_CTRL_CMD_SPECIFIC_OR_GET_INFO (0x73028b)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073specific.h:2035` (cmd),
  `ctrl/ctrl0073/ctrl0073specific.h:2039` (struct),
  `ctrl/ctrl0073/ctrl0073specific.h:2058` (`TYPE_SOR 0x2`),
  `ctrl/ctrl0073/ctrl0073specific.h:2071` (`PROTO_SINGLE_TMDS_A 0x1`),
  `ctrl/ctrl0073/ctrl0073specific.h:2074` (`PROTO_DP_A 0x8`). **[A]**
- Struct, 56 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayId u32 @4` (in, one bit), `index u32 @8` (out, SOR index),
  `type u32 @12` (out, `0` none / `1` DAC / `2` SOR / `3` PIOR / `5` DSI),
  `protocol u32 @16` (out, `0x0` LVDS-custom, `0x1` single-TMDS-A, `0x2`
  single-TMDS-B, `0x5` dual-TMDS, `0x8` DP-A, `0x9` DP-B, `0x10` SOR-DSI,
  `0xffffffff` unknown), `ditherType u32 @20`, `ditherAlgo u32 @24`,
  `location u32 @28`, `rootPortId u32 @32`, `dcbIndex u32 @36`,
  `vbiosAddress u64 @40` (8-aligned), `bIsLitByVbios u8 @48` (out),
  `bIsDispDynamic u8 @49` (out), padding `@50..56` zero on encode, ignored
  on decode. **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read. This is the authoritative head-to-SOR map. **[A]**

### 6. Connector/DDC presence — SPECIFIC_GET_CONNECTOR_DATA (0x730250)

- Control: `NV0073_CTRL_CMD_SPECIFIC_GET_CONNECTOR_DATA (0x730250)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073specific.h:392` (cmd),
  `ctrl/ctrl0073/ctrl0073specific.h:395` (`MAX_CONNECTORS 4`),
  `ctrl/ctrl0073/ctrl0073specific.h:399` (struct). **[A]**
- Struct, 72 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayId u32 @4` (in, one bit), `flags u32 @8` (out, bit 0 PRESENT),
  `DDCPartners u32 @12` (out, mask), `count u32 @16` (out, 0..4),
  `data[4] @20..68` (out, each 12 bytes: `index u32`, `type u32`,
  `location u32`), `platform u32 @68` (out). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read of firmware connector tables + DDC partner mask. **[A]**

### 7. Protocol caps — DFP_GET_INFO (0x731140)

- Control: `NV0073_CTRL_CMD_DFP_GET_INFO (0x731140)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073dfp.h:123` (cmd),
  `ctrl/ctrl0073/ctrl0073dfp.h:127` (struct). **[A]**
- Struct, 16 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayId u32 @4` (in, one DFP bit), `flags u32 @8` (out bitfield:
  bits `2:0` SIGNAL with `3` = DisplayPort, bit `8` HDMI_CAPABLE, bits
  `19:17` DP_LINK_BW, bits `21:20` LINK), `UHBRSupportedByDfp u32 @12`
  (out UHBR mask). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT` (non-DFP bit). **[A]**
- Safe: yes, pure read. Distinguishes DP vs TMDS/LVDS/DSI. **[A]**

### 8. DP link rate + lanes + trained state — DP_GET_LINK_CONFIG (0x731360)

- Control: `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG (0x731360)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073dp.h:1319` (cmd),
  `ctrl/ctrl0073/ctrl0073dp.h:1323` (struct),
  `ctrl/ctrl0073/ctrl0073dp.h:1336` (`LANE_COUNT_4`),
  `ctrl/ctrl0073/ctrl0073dp.h:1341` (`LINK_BW_8_10GBPS 0x1e`). **[A]**
- Struct, 24 bytes LE: `subDeviceInstance u32 @0` (in),
  `displayId u32 @4` (in, one DP bit), `laneCount u32 @8` (out, low 4 bits:
  0/1/2/4), `linkBW u32 @12` (out DP1.x code: `0x06` RBR, `0x0a` HBR,
  `0x14` HBR2, `0x1e` HBR3; UHBR rates use the next field),
  `dp2LinkBW u32 @16` (out UHBR code in 10 MHz units, 0 when DP1.x),
  `bFECEnabled u8 @20` (out), padding `@21..24`. `linkBW` and `dp2LinkBW`
  are mutually exclusive (one is zero). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read of the trained transmitter state. `DP_CTRL
  (0x731343)` (`ctrl0073dp.h:441,445`) is the *set* path and is **not**
  used here. **[A]**

### 9. Connector table (static) — SYSTEM_GET_CONNECTOR_TABLE (0x73011d)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_CONNECTOR_TABLE (0x73011d)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:1139` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:1146` (struct),
  `ctrl/ctrl0073/ctrl0073system.h:1054` (`CONNECTOR_INFO`: `type`,
  `displayMask`, `location`, `hotplug`). **[A]**
- Layout LE: `subDeviceInstance u32 @0` (in), `version u32 @4` (out,
  `0x30`), `platform u32 @8` (out), `connectorTableEntries u32 @12` (out,
  0..16), `connectorTable[16] @16..272` (out, each 16 bytes). 268 bytes
  total for the fixed prefix + table. **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read. **[A]**

### 10. EDID presence — SPECIFIC_GET_EDID_V2 (0x730245, cached)

- Control: `NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2 (0x730245)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073specific.h:145` (cmd),
  `ctrl/ctrl0073/ctrl0073specific.h:147` (`MAX_EDID_BYTES 2048`),
  `ctrl/ctrl0073/ctrl0073specific.h:151` (struct). **[A]**
- Layout LE: `subDeviceInstance u32 @0` (in), `displayId u32 @4` (in, one
  connected bit), `bufferSize u32 @8` (out, bytes copied),
  `flags u32 @12` (in, bit 0 `COPY_CACHE`: `0` = DDC read, `1` = cached
  copy; use `1` for a side-effect-free poll), `edidBuffer @16..2064`
  (out). The implementation encodes the 16-byte prefix and treats the
  EDID bytes as a trailing slice so no 2 KiB stack frame is needed. **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT` (bad size or more than one bit). **[A]**
- Safe: yes when `COPY_CACHE_YES` (no DDC/I2C). Raw DDC reads are still
  not modesets but do touch the bus. **[A]**

### 11. Live raster position — SYSTEM_GET_SCANLINE (0x730104)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_SCANLINE (0x730104)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:188` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:195` (struct). **[A]**
- Struct, 20 bytes LE: `subDeviceInstance u32 @0` (in), `head u32 @4`
  (in), `currentScanline u32 @8` (out, `0xffffffff` = no valid mode),
  `bStereoEyeSupported u8 @12` (out) + pad `@13..16`, `stereoEye u32 @16`
  (out). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read. Gives the current line, not the full timing. **[A]**

### 12. VBlank count — SYSTEM_GET_VBLANK_COUNTER (0x730105)

- Control: `NV0073_CTRL_CMD_SYSTEM_GET_VBLANK_COUNTER (0x730105)`. **[A]**
- Source: `ctrl/ctrl0073/ctrl0073system.h:231` (cmd),
  `ctrl/ctrl0073/ctrl0073system.h:235` (struct). **[A]**
- Struct, 16 bytes LE: `subDeviceInstance u32 @0` (in), `head u32 @4`
  (in), `lowLatencyHint u8 @8` (in) + pad `@9..12`,
  `verticalBlankCounter u32 @12` (out, undefined when mode invalid). **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_PARAM_STRUCT`,
  `NV_ERR_INVALID_ARGUMENT`. **[A]**
- Safe: yes, pure read. **[A]**

### 13. Exact line/pixel + pixel clock — RASTER_FRAME_LINE_PIXEL (0x7301a5) and GSYNC_GET_EXACT_PIXEL_CLOCK (0x7301a6)

- Controls: `NV0073_CTRL_CMD_SYSTEM_GET_RASTER_FRAME_LINE_PIXEL (0x7301a5)`
  and `NV0073_CTRL_CMD_SYSTEM_GSYNC_GET_EXACT_PIXEL_CLOCK (0x7301a6)`. **[A]**
- Sources: `ctrl/ctrl0073/ctrl0073system.h:2664,2668` (raster struct) and
  `ctrl/ctrl0073/ctrl0073system.h:2620,2624` (pixel-clock struct). **[A]**
- Raster layout LE: `displayCount u32 @0` (in, use 1),
  per-display entry 40 bytes (`displayId u32 @0`, pad 4, `timestampBeginning
  u64 @8`, `timestampEnd u64 @16`, `frame u32 @24`, `line u32 @28`,
  `pixel u32 @32`, `stereoPhase u8 @36`, pad 3), `timestampFrequency u64`
  trailer. Pixel-clock layout LE: `displayId u32 @0` (in), pad 4,
  `pixelClockNumerator u64 @8` (out), `pixelClockDenominator u64 @16`
  (out), 24 bytes total. **[A]**
- HTotal/VTotal/active/blank decode rule: RM does **not** return the
  programmed raster totals through any read-only `NV0073` control found in
  this REA — totals come from the mode the KMD programmed (or GOP left)
  plus the EDID/mode record, corroborated by `line`/`pixel`/`frame` and the
  exact pixel clock above. Any doc or log claiming RM-reported HTotal must
  be treated as unverified until a control is found. **[A]**
- Errors: `NV_OK`, `NV_ERR_INVALID_ARGUMENT`, `NV_ERR_NOT_SUPPORTED`
  (raster); `NV_OK`, `NV_ERR_INVALID_PARAMETER`, `NV_ERR_NOT_SUPPORTED`,
  `NV_ERR_NOT_READY`, `NV_ERR_INVALID_STATE` (pixel clock). **[A]**
- Safe: yes, both are diagnostic pure reads. **[A]**

### 14. Firmware surface address/pitch/format per window

- No read-only `NV0073` control returning the live Window surface address,
  pitch, or format was found in the checked-out headers. The Window surface
  is EVO channel state programmed by Core/Window methods
  (`GA10X_DISPLAY_SCANOUT_REA.md` path: Core `HEAD_SET_*` + Window
  `SET_STORAGE`/`SET_PARAMS`/`SET_PLANAR_STORAGE(0)` + `UPDATE`). The KMD
  therefore logs what *it* programmed (or what GOP left, once observed via
  the active-display + OR + link + scanline evidence above) rather than
  reading the Window back through RM. This gap is explicit, not a guess. **[A]**

## Recommended `EvoHeadEvidence` klog set (12 fields)

Stable `key=value` line via `EvoHeadEvidence::to_klog`, decimal unless
noted, `0` = unknown. Decode rules point at the rows above. **[A]**

- `head` — head index passed to `SYSTEM_GET_ACTIVE`/`GET_SCANLINE`. **[A]**
- `display` — `displayId` bit from `SYSTEM_GET_ACTIVE` (hex, `0` = none). **[A]**
- `active` — `1` when `display != 0`, else `0`. **[A]**
- `sor` — `index` from `OR_GET_INFO` (`0xffffffff` = unknown). **[A]**
- `or_type` — `type` from `OR_GET_INFO` (`2` = SOR). **[A]**
- `proto` — `protocol` from `OR_GET_INFO` (`0x8` = DP-A, `0x1` =
  single-TMDS-A; `0xffffffff` = unknown). **[A]**
- `lanes` — `laneCount` low nibble from `DP_GET_LINK_CONFIG` (0 when
  non-DP). **[A]**
- `bw` — `linkBW` code from `DP_GET_LINK_CONFIG` when nonzero, else
  `dp2LinkBW` truncated to 32 bits (0 = unknown/non-DP). **[A]**
- `fec` — `bFECEnabled` from `DP_GET_LINK_CONFIG` (`1`/`0`). **[A]**
- `scan` — `currentScanline` from `SYSTEM_GET_SCANLINE`
  (`0xffffffff` = no mode). **[A]**
- `vblank` — `verticalBlankCounter` from `GET_VBLANK_COUNTER`. **[A]**
- `pclk_khz` — `numerator/denominator` from
  `GSYNC_GET_EXACT_PIXEL_CLOCK` divided to kHz (`0` = unknown, saturate on
  `denominator == 0`). **[A]**

Log this line before and after every display-engine gate; a flip gate
additionally logs the KMD-programmed surface address/pitch/format it
submitted (not an RM readback). The KMD lead owns the BAR0/EVO latch
wording; this doc only defines the 12 RM-observed fields. **[A]**

## Gate-5 input provenance (pure-core seam)

Readbacks 1–13 above feed `build_sequence_inputs`
(`src/nvidia/src/gpu/display/gate5_inputs.rs`): `DP_GET_CAPS` source
caps, `DFP_GET_INFO` board lane flags, DPCD sink caps (fetched with the
bounded `gate5_aux_read` `DP_AUXCH_CTRL` reader), EDID preferred timing
via `decode_native_mode`, and the min(source, sink) ladder start.
Provenance table, exact encodings, READ-ONLY verdicts, klog proposal
(`EvoDfp`/`EvoAux`/`EvoEd`/`EvoG5i`), and UNVERIFIED list:
[docs/GATE5_INPUT_READBACKS.md](GATE5_INPUT_READBACKS.md).

## Items not verified

- Full HTotal/VTotal/active/blank/pixel-clock programming values are not
  returned by any read-only control found here; they must come from the
  KMD mode record until an RM source is found. **[A]**
- Live Window surface address/pitch/format have no RM readback found here;
  log the programmed values instead. **[A]**
- `DP_CTRL` trained-state bits beyond `DP_GET_LINK_CONFIG` were not needed
  for the 12-field set and are not decoded here. **[A]**
- BAR0 head/SOR MMIO offsets are intentionally not used on Ampere GSP-RM;
  any future direct-MMIO shortcut needs its own REA and IRQL note. **[A]**
