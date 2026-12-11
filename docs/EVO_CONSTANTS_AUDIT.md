# EVO Constants Audit

Static cross-check by `tools/audit_evo_constants.py` against the open reference headers. Evidence tag: `[A]` static mechanical audit. Regenerate with: `python3 tools/audit_evo_constants.py --write-doc docs/EVO_CONSTANTS_AUDIT.md`.

Result: **PASS** — checked=114 matches=110 mismatches=0 unresolved=4

## Mismatches

None — no real mismatches found.

## Matches

| Macro | Scan site | Value | Header site |
|---|---|---|---|
| `NVC67D_UPDATE` | `src/nvidia/src/gpu/display/evo_core.rs:100` | 512 | `class/clc67d.h:80` |
| `NVCA7D_UPDATE` | `src/nvidia/src/gpu/display/evo_core.rs:101` | 512 | `class/clca7d.h:80` |
| `NVC67D_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_core.rs:102` | 1 | `class/clc67d.h:91` |
| `NVCA7D_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_core.rs:103` | 1 | `class/clca7d.h:91` |
| `NVC67D_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_core.rs:115` | 536 | `class/clc67d.h:153` |
| `NVC67D_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_core.rs:116` | 540 | `class/clc67d.h:185` |
| `NVCA7D_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_core.rs:117` | 536 | `class/clca7d.h:153` |
| `NVCA7D_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_core.rs:118` | 540 | `class/clca7d.h:185` |
| `NV0073_CTRL_DP_DATA_SET_LINK_BW_1_62GBPS` | `src/nvidia/src/gpu/display/evo_core.rs:627` | 6 | `ctrl/ctrl0073/ctrl0073dp.h:517` |
| `NV0073_CTRL_DP_DATA_SET_LINK_BW_5_40GBPS` | `src/nvidia/src/gpu/display/evo_core.rs:628` | 20 | `ctrl/ctrl0073/ctrl0073dp.h:523` |
| `NV0073_CTRL_DP_DATA_SET_LINK_BW_8_10GBPS` | `src/nvidia/src/gpu/display/evo_core.rs:629` | 30 | `ctrl/ctrl0073/ctrl0073dp.h:524` |
| `NVC67D_UPDATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:16` | 512 | `class/clc67d.h:80` |
| `NVC67D_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:17` | 520 | `class/clc67d.h:126` |
| `NVC67D_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:18` | 524 | `class/clc67d.h:128` |
| `NVC67D_SOR_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:19` | 768 | `class/clc67d.h:299` |
| `NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_A` | `src/nvidia/src/gpu/display/evo_method_stream.rs:20` | 8 | `class/clc67d.h:315` |
| `NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_B` | `src/nvidia/src/gpu/display/evo_method_stream.rs:21` | 9 | `class/clc67d.h:316` |
| `NVC67D_WINDOW_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:22` | 4096 | `class/clc67d.h:351` |
| `NVC67D_WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:23` | 4100 | `class/clc67d.h:364` |
| `NVC67D_WINDOW_SET_MAX_INPUT_SCALE_FACTOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:24` | 4108 | `class/clc67d.h:468` |
| `NVC67D_WINDOW_SET_WINDOW_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:25` | 4112 | `class/clc67d.h:471` |
| `NVC67D_HEAD_SET_PROCAMP` | `src/nvidia/src/gpu/display/evo_method_stream.rs:26` | 8192 | `class/clc67d.h:489` |
| `NVC67D_HEAD_SET_CONTROL_OUTPUT_RESOURCE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:27` | 8196 | `class/clc67d.h:504` |
| `NVC67D_HEAD_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:28` | 8200 | `class/clc67d.h:565` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY` | `src/nvidia/src/gpu/display/evo_method_stream.rs:29` | 8204 | `class/clc67d.h:691` |
| `NVC67D_HEAD_SET_CONTROL_OUTPUT_SCALER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:30` | 8212 | `class/clc67d.h:698` |
| `NVC67D_HEAD_SET_DITHER_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:31` | 8216 | `class/clc67d.h:705` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION` | `src/nvidia/src/gpu/display/evo_method_stream.rs:32` | 8220 | `class/clc67d.h:725` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX` | `src/nvidia/src/gpu/display/evo_method_stream.rs:33` | 8232 | `class/clc67d.h:737` |
| `NVC67D_HEAD_SET_MAX_OUTPUT_SCALE_FACTOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:34` | 8236 | `class/clc67d.h:742` |
| `NVC67D_HEAD_SET_HEAD_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:35` | 8240 | `class/clc67d.h:745` |
| `NVC67D_HEAD_SET_VIEWPORT_POINT_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:36` | 8264 | `class/clc67d.h:817` |
| `NVC67D_HEAD_SET_VIEWPORT_SIZE_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:37` | 8268 | `class/clc67d.h:820` |
| `NVC67D_HEAD_SET_VIEWPORT_SIZE_OUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:38` | 8280 | `class/clc67d.h:823` |
| `NVC67D_HEAD_SET_VIEWPORT_POINT_OUT_ADJUST` | `src/nvidia/src/gpu/display/evo_method_stream.rs:39` | 8284 | `class/clc67d.h:826` |
| `NVC67D_HEAD_SET_RASTER_SIZE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:40` | 8292 | `class/clc67d.h:829` |
| `NVC67D_HEAD_SET_RASTER_SYNC_END` | `src/nvidia/src/gpu/display/evo_method_stream.rs:41` | 8296 | `class/clc67d.h:832` |
| `NVC67D_HEAD_SET_RASTER_BLANK_END` | `src/nvidia/src/gpu/display/evo_method_stream.rs:42` | 8300 | `class/clc67d.h:835` |
| `NVC67D_HEAD_SET_RASTER_BLANK_START` | `src/nvidia/src/gpu/display/evo_method_stream.rs:43` | 8304 | `class/clc67d.h:838` |
| `NVC67D_HEAD_SET_OVERSCAN_COLOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:44` | 8312 | `class/clc67d.h:841` |
| `NVC67D_HEAD_SET_MIN_FRAME_IDLE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:45` | 8728 | `class/clc67d.h:1001` |
| `NVC67D_HEAD_SET_OCSC0CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:46` | 8768 | `class/clc67d.h:1022` |
| `NVC67D_HEAD_SET_CONTEXT_DMA_OLUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:47` | 8840 | `class/clc67d.h:1064` |
| `NVC67D_HEAD_SET_OCSC1CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:48` | 8860 | `class/clc67d.h:1068` |
| `NVC67D_HEAD_SET_RASTER_HBLANK_DELAY` | `src/nvidia/src/gpu/display/evo_method_stream.rs:49` | 9060 | `class/clc67d.h:1324` |
| `NVC67D_HEAD_SET_DISPLAY_ID` | `src/nvidia/src/gpu/display/evo_method_stream.rs:52` | 8224 | `class/clc67d.h:735` |
| `NVC67E_UPDATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:54` | 512 | `class/clc67e.h:53` |
| `NVC67E_SET_CONTEXT_DMA_SEMAPHORE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:55` | 536 | `class/clc67e.h:117` |
| `NVC67E_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:56` | 540 | `class/clc67e.h:119` |
| `NVC67E_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:57` | 544 | `class/clc67e.h:121` |
| `NVC67E_SET_SIZE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:58` | 548 | `class/clc67e.h:126` |
| `NVC67E_SET_STORAGE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:59` | 552 | `class/clc67e.h:129` |
| `NVC67E_SET_PARAMS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:60` | 556 | `class/clc67e.h:137` |
| `NVC67E_SET_PARAMS_FORMAT_X8R8G8B8` | `src/nvidia/src/gpu/display/evo_method_stream.rs:61` | 230 | `class/clc67e.h:145` |
| `NVC67E_SET_PLANAR_STORAGE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:62` | 560 | `class/clc67e.h:175` |
| `NVC67E_SET_CONTEXT_DMA_ISO` | `src/nvidia/src/gpu/display/evo_method_stream.rs:63` | 576 | `class/clc67e.h:179` |
| `NVC67E_SET_OFFSET` | `src/nvidia/src/gpu/display/evo_method_stream.rs:64` | 608 | `class/clc67e.h:181` |
| `NVC67E_SET_POINT_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:65` | 656 | `class/clc67e.h:183` |
| `NVC67E_SET_SIZE_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:66` | 664 | `class/clc67e.h:186` |
| `NVC67E_SET_SIZE_OUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:67` | 676 | `class/clc67e.h:189` |
| `NVC67E_SET_CONTROL_INPUT_SCALER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:68` | 680 | `class/clc67e.h:192` |
| `NVC67E_SET_COMPOSITION_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:69` | 748 | `class/clc67e.h:202` |
| `NVC67E_SET_PRESENT_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:70` | 776 | `class/clc67e.h:279` |
| `NVC67E_SET_CONTEXT_DMA_ACQ_SEMAPHORE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:71` | 824 | `class/clc67e.h:304` |
| `NVC67E_SET_SCAN_DIRECTION` | `src/nvidia/src/gpu/display/evo_method_stream.rs:72` | 828 | `class/clc67e.h:306` |
| `NVC67E_SET_FMT_COEFFICIENT_C00` | `src/nvidia/src/gpu/display/evo_method_stream.rs:73` | 1024 | `class/clc67e.h:476` |
| `NVC67E_SET_CONTEXT_DMA_ILUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:74` | 1092 | `class/clc67e.h:512` |
| `NVC67E_SET_CSC11CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:75` | 1436 | `class/clc67e.h:661` |
| `NVC67E_UPDATE` | `src/nvidia/src/gpu/display/evo_window.rs:51` | 512 | `class/clc67e.h:53` |
| `NVCA7E_UPDATE` | `src/nvidia/src/gpu/display/evo_window.rs:52` | 512 | `class/clca7e.h:53` |
| `NVC67E_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_window.rs:53` | 1 | `class/clc67e.h:56` |
| `NVCA7E_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_window.rs:54` | 1 | `class/clca7e.h:56` |
| `NVC67E_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_window.rs:86` | 880 | `class/clc67e.h:324` |
| `NVC67E_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_window.rs:87` | 884 | `class/clc67e.h:356` |
| `NVCA7E_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_window.rs:88` | 880 | `class/clca7e.h:344` |
| `NVCA7E_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_window.rs:89` | 884 | `class/clca7e.h:376` |
| `NVCA7E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE_ENABLE` | `src/nvidia/src/gpu/display/evo_window.rs:90` | 1 | `class/clca7e.h:347` |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_KIND_BLOCKLINEAR` | `src/nvidia/src/gpu/display/evo_window.rs:123` | 1 | `class/clca7e.h:874` |
| `NVCA7E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_THIRTYTWO_GOBS` | `src/nvidia/src/gpu/display/evo_window.rs:125` | 5 | `class/clca7e.h:133` |
| `NVCA7E_SET_SURFACE_ADDRESS_HI_ISO` | `src/nvidia/src/gpu/display/evo_window.rs:65` | 1624 | `class/clca7e.h:863` |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO` | `src/nvidia/src/gpu/display/evo_window.rs:66` | 1648 | `class/clca7e.h:865` |
| `NVC670_DISPLAY` | `src/nvidia/src/gpu/display/evo_channel_model.rs:81` | 50800 | `class/clc670.h:32` |
| `NVC67D_CORE_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:83` | 50813 | `class/clc67d.h:32` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:85` | 50814 | `class/clc67e.h:32` |
| `NVC67B_WINDOW_IMM_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:87` | 50811 | `class/clc67b.h:32` |
| `NVC67A_CURSOR_IMM_CHANNEL_PIO` | `src/nvidia/src/gpu/display/evo_channel_model.rs:89` | 50810 | `class/clc67a.h:31` |
| `NV04_DISPLAY_COMMON` | `src/nvidia/src/gpu/display/evo_channel_model.rs:92` | 115 | `class/cl0073.h:32` |
| `NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:95` | 545262168 | `ctrl/ctrl2080/ctrl2080internal.h:1399` |
| `NVC67D_PUT` | `src/nvidia/src/gpu/display/evo_channel_model.rs:105` | 0 | `class/clc67d.h:76` |
| `NVC67D_GET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:107` | 4 | `class/clc67d.h:78` |
| `NVC67E_PUT` | `src/nvidia/src/gpu/display/evo_channel_model.rs:109` | 0 | `class/clc67e.h:49` |
| `NVC67E_GET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:111` | 4 | `class/clc67e.h:51` |
| `NVC67D_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:113` | 520 | `class/clc67d.h:126` |
| `NVC67D_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_channel_model.rs:115` | 524 | `class/clc67d.h:128` |
| `NVC67E_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:117` | 540 | `class/clc67e.h:119` |
| `NVC67E_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_channel_model.rs:119` | 544 | `class/clc67e.h:121` |
| `NVC67E_SET_CONTEXT_DMA_ISO` | `src/nvidia/src/gpu/display/evo_channel_model.rs:122` | 576 | `class/clc67e.h:179` |
| `NVC67E_SET_OFFSET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:125` | 608 | `class/clc67e.h:181` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1573` | 3329228800 | `class/clc670.h:34` |
| `NVC67D_CORE_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1640` | 50813 | `class/clc67d.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1641` | 3329228800 | `class/clc670.h:34` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1713` | 50814 | `class/clc67e.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1714` | 3329228800 | `class/clc670.h:34` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:1872` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2032` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2109` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NVC67D_CORE_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:2274` | 50813 | `class/clc67d.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:2308` | 3329228800 | `class/clc670.h:34` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:2370` | 50814 | `class/clc67e.h:32` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2643` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |

## Unresolved

| Macro | Scan site | Note |
|---|---|---|
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_ADDRESS_LO` | `src/nvidia/src/gpu/display/evo_window.rs:77` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET` | `src/nvidia/src/gpu/display/evo_window.rs:80` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET_PHYSICAL_PCI_COHERENT` | `src/nvidia/src/gpu/display/scanout_plan.rs:205` | no unambiguous paired const decl after source comment |
| `NV_USABLE_FB_SIZE_IN_MB` | `kernel-wddm/src/gsp_session.rs:58` | macro not found in searched headers |
