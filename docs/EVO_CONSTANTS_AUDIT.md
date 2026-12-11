# EVO Constants Audit

Static cross-check by `tools/audit_evo_constants.py` against the open reference headers. Evidence tag: `[A]` static mechanical audit. Regenerate with: `python3 tools/audit_evo_constants.py --write-doc docs/EVO_CONSTANTS_AUDIT.md`.

Result: **PASS** — checked=153 matches=149 mismatches=0 unresolved=4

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
| `NVC67E_SET_PRESENT_CONTROL_MIN_PRESENT_INTERVAL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:93` | [3, 0] | `class/clc67e.h:280` |
| `NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:94` | [6, 4] | `class/clc67e.h:281` |
| `NVC67E_SET_PRESENT_CONTROL_TIMESTAMP_MODE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:95` | [8, 8] | `class/clc67e.h:284` |
| `NVC67E_SET_PARAMS_CLAMP_BEFORE_BLEND` | `src/nvidia/src/gpu/display/evo_method_stream.rs:96` | [18, 18] | `class/clc67e.h:166` |
| `NVC67E_SET_PARAMS_SWAP_UV` | `src/nvidia/src/gpu/display/evo_method_stream.rs:97` | [19, 19] | `class/clc67e.h:169` |
| `NVC67E_SET_PARAMS_FMT_ROUNDING_MODE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:98` | [22, 22] | `class/clc67e.h:172` |
| `NVC67E_SET_SIZE_WIDTH` | `src/nvidia/src/gpu/display/evo_method_stream.rs:99` | [15, 0] | `class/clc67e.h:127` |
| `NVC67E_SET_SIZE_HEIGHT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:100` | [31, 16] | `class/clc67e.h:128` |
| `NVC67E_SET_SIZE_IN_WIDTH` | `src/nvidia/src/gpu/display/evo_method_stream.rs:101` | [15, 0] | `class/clc67e.h:187` |
| `NVC67E_SET_SIZE_IN_HEIGHT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:102` | [31, 16] | `class/clc67e.h:188` |
| `NVC67E_SET_SIZE_OUT_WIDTH` | `src/nvidia/src/gpu/display/evo_method_stream.rs:103` | [15, 0] | `class/clc67e.h:190` |
| `NVC67E_SET_SIZE_OUT_HEIGHT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:104` | [31, 16] | `class/clc67e.h:191` |
| `NVC67E_SET_STORAGE_BLOCK_HEIGHT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:105` | [3, 0] | `class/clc67e.h:130` |
| `NVC67E_SET_PARAMS_FORMAT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:106` | [7, 0] | `class/clc67e.h:138` |
| `NVC67E_SET_PLANAR_STORAGE_PITCH` | `src/nvidia/src/gpu/display/evo_method_stream.rs:107` | [12, 0] | `class/clc67e.h:176` |
| `NVC67E_SET_COMPOSITION_CONTROL_BYPASS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:108` | [16, 16] | `class/clc67e.h:208` |
| `NVC67E_SET_SEMAPHORE_CONTROL_OFFSET` | `src/nvidia/src/gpu/display/evo_method_stream.rs:109` | [7, 0] | `class/clc67e.h:99` |
| `NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ` | `src/nvidia/src/gpu/display/evo_method_stream.rs:110` | [11, 11] | `class/clc67e.h:100` |
| `NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:111` | [14, 14] | `class/clc67e.h:110` |
| `NVC67E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:112` | [0, 0] | `class/clc67e.h:325` |
| `NVC67D_SET_WINDOW_INTERLOCK_FLAGS_INTERLOCK_WITH_WINDOW0` | `src/nvidia/src/gpu/display/evo_method_stream.rs:113` | [0, 0] | `class/clc67d.h:190` |
| `NVC67D_UPDATE_RELEASE_ELV` | `src/nvidia/src/gpu/display/evo_method_stream.rs:114` | [0, 0] | `class/clc67d.h:89` |
| `NVC67E_UPDATE_RELEASE_ELV` | `src/nvidia/src/gpu/display/evo_method_stream.rs:115` | [0, 0] | `class/clc67e.h:54` |
| `NVC67A_UPDATE_RELEASE_ELV` | `src/nvidia/src/gpu/display/evo_method_stream.rs:116` | [0, 0] | `class/clc67a.h:47` |
| `NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_X` | `src/nvidia/src/gpu/display/evo_method_stream.rs:117` | [15, 0] | `class/clc67a.h:109` |
| `NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_Y` | `src/nvidia/src/gpu/display/evo_method_stream.rs:118` | [31, 16] | `class/clc67a.h:110` |
| `NVC67D_UPDATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:25` | 512 | `class/clc67d.h:80` |
| `NVC67D_SOR_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:26` | 768 | `class/clc67d.h:299` |
| `NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_A` | `src/nvidia/src/gpu/display/evo_method_stream.rs:27` | 8 | `class/clc67d.h:315` |
| `NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_B` | `src/nvidia/src/gpu/display/evo_method_stream.rs:28` | 9 | `class/clc67d.h:316` |
| `NVC67D_WINDOW_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:29` | 4096 | `class/clc67d.h:351` |
| `NVC67D_WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:30` | 4100 | `class/clc67d.h:364` |
| `NVC67D_WINDOW_SET_MAX_INPUT_SCALE_FACTOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:31` | 4108 | `class/clc67d.h:468` |
| `NVC67D_WINDOW_SET_WINDOW_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:32` | 4112 | `class/clc67d.h:471` |
| `NVC67D_HEAD_SET_PROCAMP` | `src/nvidia/src/gpu/display/evo_method_stream.rs:33` | 8192 | `class/clc67d.h:489` |
| `NVC67D_HEAD_SET_CONTROL_OUTPUT_RESOURCE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:34` | 8196 | `class/clc67d.h:504` |
| `NVC67D_HEAD_SET_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:35` | 8200 | `class/clc67d.h:565` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY` | `src/nvidia/src/gpu/display/evo_method_stream.rs:36` | 8204 | `class/clc67d.h:691` |
| `NVC67D_HEAD_SET_CONTROL_OUTPUT_SCALER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:37` | 8212 | `class/clc67d.h:698` |
| `NVC67D_HEAD_SET_DITHER_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:38` | 8216 | `class/clc67d.h:705` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION` | `src/nvidia/src/gpu/display/evo_method_stream.rs:39` | 8220 | `class/clc67d.h:725` |
| `NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX` | `src/nvidia/src/gpu/display/evo_method_stream.rs:40` | 8232 | `class/clc67d.h:737` |
| `NVC67D_HEAD_SET_MAX_OUTPUT_SCALE_FACTOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:41` | 8236 | `class/clc67d.h:742` |
| `NVC67D_HEAD_SET_HEAD_USAGE_BOUNDS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:42` | 8240 | `class/clc67d.h:745` |
| `NVC67D_HEAD_SET_VIEWPORT_POINT_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:43` | 8264 | `class/clc67d.h:817` |
| `NVC67D_HEAD_SET_VIEWPORT_SIZE_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:44` | 8268 | `class/clc67d.h:820` |
| `NVC67D_HEAD_SET_VIEWPORT_SIZE_OUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:45` | 8280 | `class/clc67d.h:823` |
| `NVC67D_HEAD_SET_VIEWPORT_POINT_OUT_ADJUST` | `src/nvidia/src/gpu/display/evo_method_stream.rs:46` | 8284 | `class/clc67d.h:826` |
| `NVC67D_HEAD_SET_RASTER_SIZE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:47` | 8292 | `class/clc67d.h:829` |
| `NVC67D_HEAD_SET_RASTER_SYNC_END` | `src/nvidia/src/gpu/display/evo_method_stream.rs:48` | 8296 | `class/clc67d.h:832` |
| `NVC67D_HEAD_SET_RASTER_BLANK_END` | `src/nvidia/src/gpu/display/evo_method_stream.rs:49` | 8300 | `class/clc67d.h:835` |
| `NVC67D_HEAD_SET_RASTER_BLANK_START` | `src/nvidia/src/gpu/display/evo_method_stream.rs:50` | 8304 | `class/clc67d.h:838` |
| `NVC67D_HEAD_SET_OVERSCAN_COLOR` | `src/nvidia/src/gpu/display/evo_method_stream.rs:51` | 8312 | `class/clc67d.h:841` |
| `NVC67D_HEAD_SET_MIN_FRAME_IDLE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:52` | 8728 | `class/clc67d.h:1001` |
| `NVC67D_HEAD_SET_OCSC0CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:53` | 8768 | `class/clc67d.h:1022` |
| `NVC67D_HEAD_SET_CONTEXT_DMA_OLUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:54` | 8840 | `class/clc67d.h:1064` |
| `NVC67D_HEAD_SET_OCSC1CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:55` | 8860 | `class/clc67d.h:1068` |
| `NVC67D_HEAD_SET_RASTER_HBLANK_DELAY` | `src/nvidia/src/gpu/display/evo_method_stream.rs:56` | 9060 | `class/clc67d.h:1324` |
| `NVC67D_HEAD_SET_DISPLAY_ID` | `src/nvidia/src/gpu/display/evo_method_stream.rs:59` | 8224 | `class/clc67d.h:735` |
| `NVC67E_UPDATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:61` | 512 | `class/clc67e.h:53` |
| `NVC67E_SET_CONTEXT_DMA_SEMAPHORE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:62` | 536 | `class/clc67e.h:117` |
| `NVC67E_SET_SEMAPHORE_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:63` | 524 | `class/clc67e.h:98` |
| `NVC67E_SET_SEMAPHORE_RELEASE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:64` | 532 | `class/clc67e.h:115` |
| `NVC67E_SET_SIZE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:65` | 548 | `class/clc67e.h:126` |
| `NVC67E_SET_STORAGE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:66` | 552 | `class/clc67e.h:129` |
| `NVC67E_SET_PARAMS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:67` | 556 | `class/clc67e.h:137` |
| `NVC67E_SET_PLANAR_STORAGE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:68` | 560 | `class/clc67e.h:175` |
| `NVC67E_SET_POINT_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:69` | 656 | `class/clc67e.h:183` |
| `NVC67E_SET_SIZE_IN` | `src/nvidia/src/gpu/display/evo_method_stream.rs:70` | 664 | `class/clc67e.h:186` |
| `NVC67E_SET_SIZE_OUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:71` | 676 | `class/clc67e.h:189` |
| `NVC67E_SET_CONTROL_INPUT_SCALER` | `src/nvidia/src/gpu/display/evo_method_stream.rs:72` | 680 | `class/clc67e.h:192` |
| `NVC67E_SET_COMPOSITION_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:73` | 748 | `class/clc67e.h:202` |
| `NVC67E_SET_PRESENT_CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:74` | 776 | `class/clc67e.h:279` |
| `NVC67E_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:75` | 880 | `class/clc67e.h:324` |
| `NVC67E_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:76` | 884 | `class/clc67e.h:356` |
| `NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_NON_TEARING` | `src/nvidia/src/gpu/display/evo_method_stream.rs:77` | 0 | `class/clc67e.h:282` |
| `NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_IMMEDIATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:78` | 1 | `class/clc67e.h:283` |
| `NVC67E_SET_PARAMS_FORMAT_X8R8G8B8` | `src/nvidia/src/gpu/display/evo_method_stream.rs:79` | 230 | `class/clc67e.h:145` |
| `NVC67E_SET_COMPOSITION_CONTROL_BYPASS_ENABLE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:80` | 1 | `class/clc67e.h:210` |
| `NVC67E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_ONE_GOB` | `src/nvidia/src/gpu/display/evo_method_stream.rs:81` | 0 | `class/clc67e.h:131` |
| `NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ_TRUE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:82` | 1 | `class/clc67e.h:102` |
| `NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE_WRITE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:83` | 0 | `class/clc67e.h:111` |
| `NVC67E_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:84` | 1 | `class/clc67e.h:56` |
| `NVC67D_SET_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:85` | 536 | `class/clc67d.h:153` |
| `NVC67D_SET_WINDOW_INTERLOCK_FLAGS` | `src/nvidia/src/gpu/display/evo_method_stream.rs:86` | 540 | `class/clc67d.h:185` |
| `NVC67D_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:87` | 1 | `class/clc67d.h:91` |
| `NVC67A_UPDATE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:88` | 512 | `class/clc67a.h:46` |
| `NVC67A_UPDATE_RELEASE_ELV_TRUE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:89` | 1 | `class/clc67a.h:49` |
| `NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:90` | 520 | `class/clc67a.h:108` |
| `NVC67E_SET_CONTEXT_DMA_ACQ_SEMAPHORE` | `src/nvidia/src/gpu/display/evo_method_stream.rs:119` | 824 | `class/clc67e.h:304` |
| `NVC67E_SET_SCAN_DIRECTION` | `src/nvidia/src/gpu/display/evo_method_stream.rs:120` | 828 | `class/clc67e.h:306` |
| `NVC67E_SET_FMT_COEFFICIENT_C00` | `src/nvidia/src/gpu/display/evo_method_stream.rs:121` | 1024 | `class/clc67e.h:476` |
| `NVC67E_SET_CONTEXT_DMA_ILUT` | `src/nvidia/src/gpu/display/evo_method_stream.rs:122` | 1092 | `class/clc67e.h:512` |
| `NVC67E_SET_CSC11CONTROL` | `src/nvidia/src/gpu/display/evo_method_stream.rs:123` | 1436 | `class/clc67e.h:661` |
| `NVC67E_SET_PARAMS_FORMAT_X8R8G8B8` | `src/nvidia/src/gpu/display/present_model.rs:511` | 230 | `class/clc67e.h:145` |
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
| `NVC670_DISPLAY` | `src/nvidia/src/gpu/display/evo_channel_model.rs:78` | 50800 | `class/clc670.h:32` |
| `NVC67D_CORE_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:80` | 50813 | `class/clc67d.h:32` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:82` | 50814 | `class/clc67e.h:32` |
| `NVC67B_WINDOW_IMM_CHANNEL_DMA` | `src/nvidia/src/gpu/display/evo_channel_model.rs:84` | 50811 | `class/clc67b.h:32` |
| `NVC67A_CURSOR_IMM_CHANNEL_PIO` | `src/nvidia/src/gpu/display/evo_channel_model.rs:86` | 50810 | `class/clc67a.h:31` |
| `NV04_DISPLAY_COMMON` | `src/nvidia/src/gpu/display/evo_channel_model.rs:89` | 115 | `class/cl0073.h:32` |
| `NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:92` | 545262168 | `ctrl/ctrl2080/ctrl2080internal.h:1399` |
| `NVC67D_PUT` | `src/nvidia/src/gpu/display/evo_channel_model.rs:102` | 0 | `class/clc67d.h:76` |
| `NVC67D_GET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:104` | 4 | `class/clc67d.h:78` |
| `NVC67E_PUT` | `src/nvidia/src/gpu/display/evo_channel_model.rs:106` | 0 | `class/clc67e.h:49` |
| `NVC67E_GET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:108` | 4 | `class/clc67e.h:51` |
| `NVC67D_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:110` | 520 | `class/clc67d.h:126` |
| `NVC67D_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_channel_model.rs:112` | 524 | `class/clc67d.h:128` |
| `NVC67E_SET_CONTEXT_DMA_NOTIFIER` | `src/nvidia/src/gpu/display/evo_channel_model.rs:114` | 540 | `class/clc67e.h:119` |
| `NVC67E_SET_NOTIFIER_CONTROL` | `src/nvidia/src/gpu/display/evo_channel_model.rs:116` | 544 | `class/clc67e.h:121` |
| `NVC67E_SET_CONTEXT_DMA_ISO` | `src/nvidia/src/gpu/display/evo_channel_model.rs:119` | 576 | `class/clc67e.h:179` |
| `NVC67E_SET_OFFSET` | `src/nvidia/src/gpu/display/evo_channel_model.rs:122` | 608 | `class/clc67e.h:181` |
| `NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM` | `src/nvidia/src/gpu/display/evo_ctxdma_model.rs:77` | 545262153 | `ctrl/ctrl2080/ctrl2080internal.h:904` |
| `NV01_CONTEXT_DMA` | `src/nvidia/src/gpu/display/evo_ctxdma_model.rs:424` | 2 | `class/cl0002.h:42` |
| `NV0002_CTRL_CMD_BIND_CONTEXTDMA` | `src/nvidia/src/gpu/display/evo_ctxdma_model.rs:427` | 131330 | `ctrl/ctrl0002.h:147` |
| `NV0002_CTRL_CMD_UNBIND_CONTEXTDMA` | `src/nvidia/src/gpu/display/evo_ctxdma_model.rs:430` | 131331 | `ctrl/ctrl0002.h:169` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1692` | 3329228800 | `class/clc670.h:34` |
| `NVC67D_CORE_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1759` | 50813 | `class/clc67d.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1760` | 3329228800 | `class/clc670.h:34` |
| `NVC67E_WINDOW_CHANNEL_DMA` | `kernel-wddm/src/gsp_session/ampere.rs:1832` | 50814 | `class/clc67e.h:32` |
| `NVC670_ALLOCATION_PARAMETERS_MESSAGE_ID` | `kernel-wddm/src/gsp_session/ampere.rs:1833` | 3329228800 | `class/clc670.h:34` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:1991` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2151` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2228` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |
| `NV0073_CTRL_CMD_NULL` | `kernel-wddm/src/gsp_session/ampere.rs:2646` | 7536640 | `ctrl/ctrl0073/ctrl0073base.h:59` |

## Unresolved

| Macro | Scan site | Note |
|---|---|---|
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_ADDRESS_LO` | `src/nvidia/src/gpu/display/evo_window.rs:77` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET` | `src/nvidia/src/gpu/display/evo_window.rs:80` | header form is field-range (no scalar value) |
| `NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET_PHYSICAL_PCI_COHERENT` | `src/nvidia/src/gpu/display/scanout_plan.rs:205` | no unambiguous paired const decl after source comment |
| `NV_USABLE_FB_SIZE_IN_MB` | `kernel-wddm/src/gsp_session.rs:58` | macro not found in searched headers |
