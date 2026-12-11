# Gate-5 Readiness Review (G5-7, adversarial)

**Evidence class: `[A]` static analysis plus `[V]` offline tests only.** No VM, no GPU, and no host action was run for this review. Nothing here is VM- or silicon-verified. Reference sources: `open-gpu-kernel-modules` 620.85 (`~/nvdriver-ref/open-gpu-kernel-modules`, cited as `OG:`), nouveau (`~/nvdriver-ref/linux-nouveau/drivers/gpu/drm/nouveau`, cited as `NV:`), and this repo. No closed binary, decompiled output or stock-capture file was read.

Target: true gate 5 = a from-scratch 1920x1080@60 DP SST modeset on GA104 (displayId `0x800`, DP-A, HBR3-capable sink, untrained link, no active head), scanning out a driver surface with hardware-sourced vblank. Full WDDM, nothing faked.

Reviewed trees: **review 1** `8a2b5c7` (sibling tickets had no commits; findings D1–N3 below). **Review 2 (merged-code re-review, this update)** `86baf4a` = `main` with G5-2/3/4/5/6/8 merged. G5-1 (`evo_channel_model`, commit `22c6b0c` on `wt/g5-1-evo-alloc`) is **not on main**. It was read from that commit and is reviewed only as a branch, not as landed code.

Regression tests, two files, same convention (guards pass; defect tests carry `#[ignore = "G5-7 …"]`, **fail on the current tree**, and each fix commit removes its own `#[ignore]`):

- [`src/nvidia/tests/gate5_review.rs`](../src/nvidia/tests/gate5_review.rs): review 1, 6 guards + defects D1–D9. All 9 still fail on `86baf4a`. Run `cargo test -p nv-win-core --test gate5_review -- --ignored`.
- [`src/nvidia/tests/gate5_cross_model.rs`](../src/nvidia/tests/gate5_cross_model.rs): review 2, 5 guards + defects X1–X7 (cross-model). Run `cargo test -p nv-win-core --test gate5_cross_model -- --ignored`.

## Gate numbering (read first)

The KMD and the model use two different gate schemes. Every go/no-go below uses the model names.

| KMD `nvwin_evo_gate.txt` (`ampere.rs:28-37`) | Model (`first_modeset_model.rs`) |
|---|---|
| 0 off · 1 class list/root/caps (read-only) · 2 + push-buffer registration + Core/Window channel alloc · 3 + NOP kick · 4 + NOP+UPDATE kick · **9 legacy alloc + UPDATE probes** | **4a** = DP AUX/RM link training only, no EVO · **5** = EVO modeset + present + hardware vblank |

The KMD has no 4a selector and no gate-5 path. `docs/GATE_ISOLATION_AUDIT.md` arms itself when such a selector lands.

## Findings ranked by likelihood of hanging the GPU or the display

Severity: **CRIT** = reachable today in the shipped KMD. **HIGH** = would hang, wedge or blank on the first real gate-5 attempt. **MED** = wrong or no picture, or hazard. **LOW/NIT** = hygiene.

| # | Sev | Finding | This repo | Reference |
|---|---|---|---|---|
| D2 | CRIT | `nvwin_evo_gate.txt` = `9` runs `ampere_core_channel_legacy`. That path kicks a Core `UPDATE` (`ampere_core_push_probe`) and a Window `UPDATE` (`ampere_window_channel`) on the live display engine **without** the gate≥3 interlock (`evo_kick_begin`: opt-in file, persisted `'B'` lock, once per load). It also skips the `heads_before` check. One digit in a text file bypasses the host-safety interlock. `GATE_ISOLATION_AUDIT` only inspects `ampere_evo_gates`, so it cannot see this path. | `kernel-wddm/src/gsp_session/ampere.rs:2698-2699`, `:2351-2352`, `:2464-2486` (`write32(USER, 8)` at `:2482`), `:2425-2437` (`:2429`); interlock at `:55-93`, `:2223` | Host-safety rule in the `evo_kick_begin` doc comment, `ampere.rs:55-62` |
| D1 | HIGH | `pbTargetAperture` is written as `2`, with a comment saying "PHYS_PCI_COHERENT". The enum is `{IOVA=0, PHYS_NVM=1, PHYS_PCI=2, PHYS_PCI_COHERENT=3}`, so `2` means **non-snooped** PCI. The push buffer is `MmCached` (`alloc` → `alloc_coherent` → `MM_CACHED`) and `cacheSnoop=1`. Display DMA can then fetch method dwords still sitting in CPU cache. Stale or partial methods cause channel exceptions or a GET that never reaches PUT, on every kick at gate 3, 4, 9 and 5. | `ampere.rs:1623`, `:2289`, `:2387`; `kernel-wddm/src/dma.rs:32-35` | `OG: src/nvidia/generated/g_kern_disp_nvoc.h:1291-1298`; `OG: src/nvidia/src/kernel/gpu/disp/arch/v03/kern_disp_0300.c:416-419`; `NV: nvkm/subdev/gsp/rm/r570/disp.c:51-54` |
| D9/D3 | HIGH | The model's gate decision comes **after** the mutating steps. `run_modeset` executes DPCD `0x600` D0, DPCD `0x100/0x101` writes, `DP_CTRL`, the CR/EQ loops, root alloc, push-buffer registration and Core/Window channel alloc, and only then evaluates `hw_gate`. Default config (no opt-in) produces the mutating list `[AuxPowerD0, AuxWriteLinkConfig, DpCtrlSetLink, ClockRecovery, ChannelEq, EvoAllocRootCaps, EvoRegisterPushBuffers, EvoAllocChannels]`. `run_gate_ladder` computes `gate4a_default_deny` and records it, but then calls `run_inner(…, true)`, which trains anyway. Channel alloc alone blanked the monitor on hardware (run #84, `ampere.rs:30-31`), and the KMD's gate 2 also allocates with no opt-in. The doc claims "every hw_gate transition is deny-by-default", but no transition protects the mutating steps. | `src/nvidia/src/gpu/display/first_modeset_model.rs:1957`, `:2002`; pipeline order `docs/FIRST_MODESET_MODEL.md` §Pipeline (4 before 5); KMD `ampere.rs:2211-2218` | — (internal safety contract) |
| D5 | HIGH | Window usage bounds: `WINDOW_SET_WINDOW_USAGE_BOUNDS = 0x0012_0000` sets `MAX_PIXELS_FETCHED_PER_LINE` (14:0) = **0** for a 1920-wide active layer, clears `ILUT_ALLOWED` (16:16), and sets bit 17. Bit 17 is undefined in C67D; it is the **C37D** `INPUT_LUT=USAGE_1025` encoding. `WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS = u32::MAX` sets reserved bits 31:17. Expect a usage-bounds/IMP violation: Core exception, the update is not applied, and the Core channel is left in an error state. The value came from the sibling encoder's "EvoInitWindowMappingC3 default", which is the C3 *init/disabled* value and not an active-layer bound. | `first_modeset_model.rs:1709-1710`; sibling `nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:297-298` | `OG: …/class/clc67d.h:365-413`, `:471-487`; `OG: src/nvidia-modeset/src/nvkms-evo3.c:295-297` (C3), `nvkms-evo3.h:46-55` (C5+ default `ILUT_ALLOWED`), `nvkms-evo3.c:1449-1462`, `:2606-2637` (active layer: `maxPixelsFetchedPerLine`); `NV: dispnv50/corec57d.c:42-56` |
| D4 | HIGH | The Core modeset never emits `HEAD_SET_HEAD_USAGE_BOUNDS` (`0x2030 + head*0x400`). It does emit `OUTPUT_SCALER` TAPS_2 (`0x11`), so the head's usage bounds are whatever reset left behind. That is the same failure class as D5. | `src/nvidia/src/gpu/display/evo_core.rs:158-320` (no `0x030` head method) | `OG: …/clc67d.h:745-763`; `NV: dispnv50/headc57d.c:238-243` |
| N1 | HIGH | **No ctxdma/RAMHT infrastructure exists** for the C67E scanout and notifier path. `SET_CONTEXT_DMA_ISO` needs a handle bound in the display RAMHT, which nouveau builds in the instance memory it hands to RM. The rehearsal uses the fixture handle `0xbeef_0001`. In addition, `WRITE_INST_MEM` is given a **hard-coded** VRAM block `0x0200_0000` (64 KiB) that nothing reserves. VidMm segment 0 is reported as VRAM `[0, bar1_size)`, so VidMm can place allocations on top of RM's display RAMHT/instance memory. | `ampere.rs:2776-2781`; `src/nvidia/src/rmapi/mod.rs:1964-1966`; `first_modeset_model.rs:439-440`; `grep -ri ramht` finds nothing in `src/` or `kernel-wddm/` | `NV: nvkm/subdev/gsp/rm/r535/disp.c:1481-1497` (`nvkm_gpuobj_new` 64 KiB, then `WRITE_INST_MEM`), `:1668-1670` (RAMHT in `disp->inst`), `:150-155` (`r535_dmac_bind`) |
| D8 | MED-HIGH | `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` is missing. Nothing assigns an OR to `0x800` before training or the modeset, and the model hardcodes `sor: 0`. RM `DP_CTRL` against an unassigned or wrong SOR will fail, or drive the wrong OR. `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (SST TU, watermark, h/vBlankSym, enhanced framing) is also missing, so a valid SST stream cannot be produced: expect no signal or underflow. | `first_modeset_model.rs:423`, trace has no assign/stream step; `ampere.rs:2501` (assign deliberately absent from diagnostics) | `OG: ctrl/ctrl0073/ctrl0073dfp.h:602`, `ctrl0073dp.h:1473`; `NV: r535/disp.c:683-725` (acquire), `:444-470` (`r535_dp_sst`) |
| D7 | MED-HIGH | The training plan mixes two trainers. It writes DPCD `0x100/0x101` itself, issues RM `DP_CTRL` (which runs a full link training inside GSP-RM), then runs **manual CR/EQ loops over AUX** (`0x102/0x103…`). Under GSP-RM, nouveau replaces the manual trainer entirely with one `DP_CTRL` per LTTPR target. A second AUX-driven training after RM finishes puts the sink back into a training pattern: link loss, black screen. The `DP_CTRL` cmd also lacks `TRAIN_PHY_REPEATER` and `SET_ENHANCED_FRAMING` (and `POST_LT_ADJ_REQ_GRANTED` when applicable), and ignores the `err`/`retryTimeMs` protocol. | `src/nvidia/src/gpu/display/dp_train_sequence.rs:184-198`, `:305-325`; `first_modeset_model.rs:1313-1455` | `NV: r535/disp.c:958-1032` (incl. retry on `retryTimeMs`, `ctrl->err`); generic manual trainer `NV: nvkm/engine/disp/dp.c:229-361`, replaced via `r535_dp.dp.train` (`r535/disp.c:1145-1158`); `OG: ctrl0073dp.h:455-528` |
| K1 | MED | The KMD kick interlock **structurally forbids true gate 5**. `evo_kick_begin` is only reached when `heads_before != 0` (an active head to restore). The gate-5 premise is "no active head after reset". Gate 5 needs its own interlock: opt-in, persisted `'B'` lock and once per load are kept, plus an explicit "from-scratch" acknowledgement. The head check must not simply be dropped. | `ampere.rs:2223-2226` | — |
| K2 | MED | RPC replies are matched by `function` only, with no sequence check. Every unmatched message is **consumed and dropped**. The core alloc **retries after its own timeout with the same handle** (3×10 s, legacy 4×20 s), so a late reply to attempt *n* is taken as the reply to attempt *n+1*, or a duplicate-handle error is misread. Asynchronous GSP event messages are also discarded while any RPC waits. The hardware-vblank path (G5-4) depends on those events. Nouveau dispatches non-matching messages to notifier handlers instead. | `ampere.rs:2949-3014` (match `:2999`); retries `:1666-1685`, `:2318-2342` | `NV: nvkm/subdev/gsp/rm/r535/rpc.c:454-500` (`r535_gsp_msg_recv`: match at `:477`, otherwise dispatch to `msgq.ntfy[]` at `:495-497`) |
| K3 | MED | `hw_gate` is not the KMD's EVO interlock. The KMD uses `hw_gate::evaluate_gate` only in the KMDOD present gate. EVO kicks use the file-lock `evo_kick_begin`, and gate 9 uses nothing. The model's "hw_gate runs before any UPDATE" therefore says nothing about the KMD. The two policies also differ: `hw_gate` **allows the first kick after an abrupt boot without an ack**, while the KMD `'B'` lock refuses until a human clears it. | `src/nvidia/src/hw_gate.rs:57-66`; `kernel-wddm/src/dxgk/kmdod/present_gate.rs:24,100`; `ampere.rs:63-93` | docs/HOST_SAFETY_PREFLIGHT.md |
| W1 | MED | `[A]` The C67E window packet omits `SET_POINT_IN`, the identity `SET_FMT_COEFFICIENT_*` (CSC), `SET_COMPOSITION_CONTROL`, ILUT/semaphore ctxdma clears and the notifier. These all hold reset or previous values, which can give a black or garbage plane even if everything else works. | `src/nvidia/src/gpu/display/evo_window.rs:163-206` | `NV: dispnv50/wndwc67e.c` (image_set: POINT_IN/SIZE_IN/SIZE_OUT), `wndwc57e.c` (`csc_clr` identity FMT, ilut), `wndwc37e.c` (blend/composition, ntfy, sema) |
| K4 | MED | StartDevice can block for a long time, though every wait is bounded. Core alloc can take ≤ ~36 s, window alloc ≤ ~24 s, and legacy core alloc ≤ ~89 s (sleep + RPC timeout), all at PASSIVE_LEVEL inside StartDevice. A gate-5 attempt should fail fast and roll back rather than spin for minutes. | `ampere.rs:1666-1685`, `:1704-1779`, `:2318-2342` | — |
| D6 | MED | An invalid head fails open. `u8::try_from(cfg.head).unwrap_or(0)` silently retargets head 0, so `head = 0x100` completes a "modeset" on head 0. | `first_modeset_model.rs:1701`, `:1986` | — |
| V1 | MED | The verification claim is weaker than it reads. The rehearsal's "trace digest" covers step tags and counts only. The planned Core/Window **dwords are discarded** after `plan_scanout` (`core_words` and `window_words` are locals), so the pinned digest `17862967898218945134` would not change if any method value changed. D4 and D5 slipped through for exactly this reason. The `*_oracle_*` tests in `evo_core`/`evo_window` compare against the sibling nvdriver encoder (`[A]`). They are not stock captures. | `first_modeset_model.rs:1735-1755`; `docs/FIRST_MODESET_MODEL.md` §Verification; `evo_core.rs:376`, `evo_window.rs:348` | — |
| V2 | LOW | `docs/EVO_CONSTANTS_AUDIT.md` "PASS" covers 15 constants (class IDs and a few method offsets). It does not cover enum payloads (`pbTargetAperture`), usage-bounds values or head methods, so the PASS is not gate-5 evidence. | `docs/EVO_CONSTANTS_AUDIT.md`; `tools/audit_evo_constants.py` | — |
| L1 | LOW | The link policy picks **fewest lanes first**, giving HBR2×1 at ~82 % of 8b/10b payload before SST overhead. That is a valid config, but it is UNVERIFIED against NVKMS/DPLib link-policy behaviour and has the least margin. The ticket target is HBR3-capable; decide the policy explicitly. | `src/nvidia/src/gpu/display/dp_link_model.rs:551-583` | UNVERIFIED |
| R1 | LOW | Rollback writes DPCD `0x600`=D3 and clears `0x100` over raw AUX. Under GSP-RM, nouveau's `aux_pwr` is a no-op, and release is `DP_CTRL` with lane count 0 followed by OR release. A raw-AUX rollback changes sink state that RM still believes it owns. | `docs/FIRST_MODESET_MODEL.md` §Fail-Closed; `first_modeset_model.rs` rollback | `NV: r535/disp.c:1115-1135` |
| N2 | NIT | The Core header mask is `& 0xfffc`, but `NVC67D_DMA_METHOD_OFFSET` is 13:2 (`0x3ffc`). No live bug (Ampere heads end below `0x4000`), and a guard test was added. The `DP_CTRL` data `TARGET` mask is `0x1ff`, but the field is 22:19 (4 bits); the value is 0 today. | `evo_core.rs:65-67`, `evo_window.rs:35-37`; `dp_train_sequence.rs:197` | `OG: clc67d.h:64-65`; `ctrl0073dp.h:528` |
| N3 | NIT | The module header comment says "NOT run on hardware yet", but runs #75–#84 are recorded below it. This under-claims and is stale. | `ampere.rs:5` vs `:30-31`, `:2232-2234` | — |

**Verified correct `[A]` + `[V]` guards (do not "fix"):**
- C67D Core method offsets used by `evo_core`.
- C67E window method offsets, `X8R8G8B8 = 0xE6`, and pitch/offset units.
- Raster arithmetic for 1080p60, which equals nouveau `head.c:298-306`.
- `NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS` (56 B, `subDeviceId` @48) and `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` (40 B, `subDeviceId` @32). Both match `OG` and `r570_dmac_alloc`.
- `WRITE_INST_MEM` layout and enums (`ADDR_FBMEM=2`, `NV_MEMORY_WRITECOMBINED=2`).
- `NV_DISP_NOTIFIER` 4-dword layout.
- Core/Window user pages `0x680000`/`0x690000+inst*0x1000` (`NV: r535/disp.c:46-58`).
- `NV0073` control IDs used by `rm_display_ctrl` (`SYSTEM_GET_ACTIVE`, `SPECIFIC_OR_GET_INFO`, `DFP_GET_INFO`, `DP_GET_LINK_CONFIG`, `DP_CTRL`, `DP_AUXCH_CTRL`, `DP_GET_CAPS`) and the `DP_CTRL` cmd/data bit positions.
- `ampere_evo_kick` itself is bounded (200 × 1 ms) and refuses unless PUT==GET==0.

**No false `[H]`/`[VM]` claims** were found in the gate-5 modules. The over-claims are V1 and V2: offline digests and audits presented as stronger evidence than they are.

## Review 2: merged-code status and cross-model findings (main `86baf4a`)

### What the merges fixed, and what they did not

| Review-1 item | Status on `86baf4a` |
|---|---|
| D4, D5, W1 (usage bounds, window packet) | **Fixed in the new encoder only.** G5-2 `evo_method_stream::encode_1080p60` emits head usage bounds, `RGB_PACKED4BPP` format bounds, window bounds `0x0010_0796` (two taps, 1942 fetch), `POINT_IN`, identity FMT, composition bypass, notifiers. `first_modeset_model` still calls the **old** `evo_core`/`evo_window` encoders and its literals at `:1709-1713`, so D4/D5 tests still fail on the model path, and V1 (the digest ignores the dwords) is unchanged. |
| D8 (ASSIGN_SOR), D7 (RM-only training) | **Fixed in G5-3 only** (`gate5_rm_sequence_model`: `ASSIGN_SOR`, RM `DP_CTRL` with EF, no manual CR/EQ). The first-modeset model, G5-6 rollback and the KMD still use the old flow. `DP_CONFIG_STREAM` is **still absent** from every model (X2). |
| D1 aperture | **Open.** KMD still writes `2` at `ampere.rs:1623,2289,2387`. G5-1 (branch) uses 3. |
| D2 gate 9 interlock bypass, D3/D9 gate decision after mutations, D6 head fail-open | **Open**, tests still fail. |
| K2 RPC reply aliasing | **Open** (`ampere.rs:2999`). No longer on the vblank critical path (G5-4 uses a host ISR, below), but still hazardous for any GSP event the KMD must see (HPD, `DP_IRQ`). |
| N1 ctxdma/RAMHT | **Open.** G5-1 (branch) defines only `NotifierCtxDma`/`IsoCtxDma` descriptors; no model or KMD code builds the NV01 ctxdma object or writes the display hash. G5-5 documents the ISO ctxdma handle as "RM/KMD-owned" (its OQ-1). G5-2 takes the handles as inputs. Three models assume a handle that nothing creates. |

### Cross-model findings

| # | Sev | Finding | Evidence | Test |
|---|---|---|---|---|
| X1 | HIGH | G5-3 allocates the display root `NVC670_DISPLAY` with a **12-byte** `NVC670_ALLOCATION_PARAMETERS` carrying heads/SORs. Nouveau allocates it with `argc = 0`, this repo's KMD passes `&[]`, and G5-1 uses empty params. The first RM alloc of the sequence is inconsistent between models. `[A]` G5-3's own OQ-5 flags the doubt; the open sources resolve it to "empty". | `NV: r535/disp.c:1424-1432`; `ampere.rs:1574,2309`; `gate5_rm_sequence_model.rs:715,379-398` | `x1` |
| X2 | HIGH | No model issues `NV0073_CTRL_CMD_DP_CONFIG_STREAM (0x731362)`. G5-3's plan goes DP_CTRL → MAIN_LINK power up → verify → monitor power; nouveau programs the SST stream (watermark, h/vBlankSym, EF) between training and the core update. Without it a valid SST stream is not produced (no signal or underflow), and G5-6 has no matching undo. Same defect as D8's second half, now on the model meant to fix it. | `NV: r535/disp.c:444-470` (`r535_dp_sst`), `nvkm/engine/disp/dp.c:418-427`; `ctrl0073dp.h` | `x2` |
| X3 | HIGH | G5-6's forward order does AUX power, DPCD write, link training, root alloc, push-buffer registration and **channel alloc** (steps 0..=5) and only then `HwGateAllow` (step 8). The rollback model therefore documents the D9 inversion as the intended sequence, and contradicts G5-3 (every mutating step is Gate5). | `gate5_rollback_model.rs:54-70`; `docs/GATE5_ROLLBACK.md` forward table | `x3` |
| X4 | HIGH | G5-6 trains the link (step 2) **before** root/caps alloc (step 3). RM `DP_CTRL` needs the display-common object, and G5-3 allocs both objects first. The two models describe incompatible orders, and G5-6's undo order is derived from the wrong one. | same | `x4` |
| X5 | MED | G5-2 validates the scanout offset to 256 B (`byte_offset & 0xff`); G5-5 (`present_model::program_iso_params`, `vram_vaspace_model::SCANOUT_OFFSET_ALIGN`) requires 1024 B, citing `NV_SURFACE_OFFSET_ALIGNMENT_SHIFT = 10` and the assert in `nvCtxDmaOffsetFromBytes`. Offsets `0x100/0x200/0x300` pass one and fail the other. The 1024 B rule is NVKMS policy; whether hardware needs it is UNVERIFIED, but the NVKMS evidence favours 1024. G5-5 also reports a misaligned offset as `PresentError::NullAddress` (wrong label, NIT). | `evo_method_stream.rs:186-193`; `present_model.rs:545`; `vram_vaspace_model.rs:887-892`; `OG: nvkms-types.h:106` | `x5` |
| X6 | MED | Gate numbers alias across three namespaces. KMD selector: `4` = **legacy bare UPDATE kick** (mutating), `5` = denied "4a" stub, `9` = legacy experiment. G5-3: `Gate4a = 4`, `Gate5 = 5`. `hw_gate`: slots `0`/`4` are kick-count positions (slot 4 is `OutOfOrder` on any fresh boot, so `GATE4A_SLOT` can never be an independent policy decision). `docs/GATE_ESCALATION_RUNBOOK.md`'s digit table is also stale. An operator following the G5-3 vocabulary ("write 4 for gate 4a") would arm a bare display UPDATE. | `evo_gate_model.rs:21-32`; `gate5_rm_sequence_model.rs:84-107`; `first_modeset_model.rs:50-52`; `hw_gate.rs:57-66` | `x6` + guard `guard_hw_gate_slot4_…` |
| X7 | MED | G5-6's first two forward steps are raw AUX writes (DPCD `0x600` D0, DPCD `0x100/0x101`) with undo `AuxPowerD3`/`ClearLinkConfig`. Under GSP-RM nouveau's `aux_pwr` is a no-op and RM owns the sink link config (D7/R1). G5-3 is RM-only. The rollback model reintroduces the mixed-trainer hazard. | `GATE5_ROLLBACK.md` rows 0-1, undo 12-13; `NV: r535/disp.c:958-1032,1115-1135` | `x7` |
| X8 | MED | **Protocol and SOR glue is missing.** G5-2 `Route.protocol` and `Route.sor` are caller inputs; G5-3's `DfpAssignSorParams::assigned_masks` returns SOR masks, but no model converts the ASSIGN_SOR readback into `route.sor` or `DpProtocol`. Nouveau derives the SOR protocol from the DP link bit of the assigned output (`dispnv50/disp.c:1822-1850`: `(link & 1) ? DP_A : DP_B`). A wrong protocol drives the wrong sublink. Only the encoder side is pinned (guard `guard_g52_route_…`). | `evo_method_stream.rs:104-112`; `gate5_rm_sequence_model.rs:349-372` | doc only |
| X9 | MED | **Join glue untestable until G5-1 lands.** Required joins: G5-2 `NotifierSlot.context_dma` and `LinearXrgb.context_dma` must equal the handles G5-1 registers; `Route.window` must equal the allocated window-channel instance (user page `0x690000 + inst * 0x1000`); the Core/Window channels must be allocated under the **NVC670 root** (nouveau) and not `NV04_DISPLAY_COMMON`. G5-1's sequencer rollback has no push-buffer unregister, while G5-6 plans `UnregisterPushBuffers` (per my read of `22c6b0c`; re-check when merged). | `22c6b0c`; `NV: r535/disp.c:165-182,1424-1432` | add at G5-1 merge |

### G5-4 hardware vblank (static review only)

G5-4 chooses a **host ISR on the PDISP head-timing interrupt** (DISPATCH `0x611EC0`, STAT `0x611C00`, EVT ack `0x611800`, EN `0x611D80`) instead of RM event callbacks. That is sound as an `[A]` argument (nouveau `tu102.c`/`ga102.c` leave head timing to the host under GSP-RM), and it removes the K2 dependency for vblank. It is **not** wired: no `kernel-wddm` file is touched, and its own open questions are blocking.

| Gap | Why it blocks gate 5 |
|---|---|
| OQ-2: which MSI-X/stall vector carries display head timing on GA104 (`DISP` 2, `DISP_LOW` 181, `DISP_GSP` 169) | Without it the ISR never fires; there is no vblank, and with no software vsync allowed the WDDM present path stalls (explorer/DWM hang class). |
| OQ-3: no open register names the per-head current scanout address | `CompleteFlip` pairs only when the ISR-latched address equals the programmed one. The latch input does not exist, so flip completion fails closed (frozen frames). A pairing source from the window notifier/semaphore payload (G5-2's `updates_finished`) is the open alternative. |
| Head `AWAKE` (`FE_CORE_HEAD_STATE`) is required before the chain emits | Correct and fail-closed; the cold path must latch it after the modeset UPDATE completes. |
| Per-head EN programming (`0x611D80 + 4*i` bit 1, clear pending first) | Not implemented; must be sequenced after the core UPDATE and undone first in rollback (G5-6 `DisarmVblankChain` does this in the model). |

### G5-6 rollback (static review only)

The undo order is internally consistent (disarm before mask before blank; quiesce before channel teardown; frees after teardown; link tail last; gate returns to DENY and the journal always seals), and its journal/budget design is sound. Its problems are the **forward** model it undoes: X3, X4, X7, plus no holdings for SOR assignment or SST stream (`DFP_ASSIGN_SOR` has no unassign in the open RM controls, so the undo for it is "release via DP_CTRL lane 0 / OR release", which G5-3 lists as `RbDpCtrlDisableLinkConfig` but G5-6 does not call). Nothing is wired into `kernel-wddm`.

### What gate 4a means now

**AUX-only gate 4a cannot train the link.** Under GSP-RM the host has no source-PHY training-pattern or drive-level control: source-side training is the RM `NV0073_CTRL_CMD_DP_CTRL` (nouveau replaces its manual trainer with one `DP_CTRL` per LTTPR target; `NV: r535/disp.c:958-1032,1145-1158`). `dp_train_sequence.rs:27-30` already says so, and G5-3 correctly puts `DP_CTRL`, `ASSIGN_SOR` and `MAIN_LINK_CTRL` at Gate5 (guard `guard_g53_gate4a_tier_has_no_mutating_step`). An AUX-only 4a can only be a sink-side readback (DPCD caps, EDID) and an RM read-only query set. Those are useful evidence, but they prove nothing about link training. Two coherent options for the orchestrator:

1. **Retire 4a as a training gate.** 4a becomes "read-only probe": RM allocs + read-only queries + AUX/EDID reads (G5-3 Gate1 steps). Gate 5 is everything else.
2. **Split gate 5** into **5a** (RM-only: `ASSIGN_SOR`, `DP_CTRL` train, `DP_CONFIG_STREAM`, verify via `DP_GET_LINK_CONFIG` + DPCD `0x202-0x204`, then `DP_CTRL` lane 0 + OR release; **no EVO channel alloc, no UPDATE**) and **5b** (EVO modeset). 5a keeps the old 4a purpose (prove the link before any display-engine kick) and fits G5-6's undo. **Recommended**, because a failure in 5a needs no EVO teardown, and nouveau trains the link before any head is attached (`NV: nvkm/engine/disp/dp.c:418-427`), so the open sources show no active-head requirement for the RM train path. Caveat to resolve first: `nvkms-evo.c:5562` (G5-3 OQ-4) warns that `ASSIGN_SOR` before core-channel allocation can hang when the VBIOS/GOP has lit a boot display; in a VFIO VM with an unlit GPU that does not apply, but the 5a precondition must be "no boot display active" read from `SYSTEM_GET_ACTIVE`.

Either way the KMD needs a **new** selector value (X6) and the model's `GATE4A_SLOT` must be removed or renamed.

## Go / no-go checklists

### Gate 4a (as originally defined: AUX/RM link training, display engine untouched)

**Redefinition required (see "What gate 4a means now").** AUX-only 4a cannot train the link, so the checklist below is the checklist for **5a** (RM-only link bring-up, option 2), re-labelled from the original 4a rows. Status as of `86baf4a`:

| Check | Status |
|---|---|
| Gate 9 legacy path removed or behind the same interlock (D2): it shares the selector file, so it blocks **any** VM run | NO-GO (open) |
| A KMD selector for the RM-only stage exists, with a number that does not alias any other model (X6), and `GATE_ISOLATION_AUDIT` proves it cannot reach channel alloc, kick or UPDATE | NO-GO (absent; digit `5` is a deny-only stub) |
| `hw_gate`/interlock evaluated and **Allow** before the first mutating AUX/RM step; deny ⇒ zero mutating steps (D3, D9, X3) | NO-GO (G5-3 tiers it correctly; first-modeset model, G5-6 and KMD do not) |
| SOR acquired with `DFP_ASSIGN_SOR`, OR index read back and turned into `route.sor`/`DpProtocol` (D8, X8) | NO-GO (G5-3 plans it; no glue) |
| Training is RM `DP_CTRL` only; no manual AUX CR/EQ and no raw AUX forward/undo writes (D7, X7) | partial (G5-3 yes; model, G5-6, KMD no) |
| `NVC670` root alloc uses empty params (X1); alloc order root objects → DP_CTRL (X4) | NO-GO |
| `DP_CONFIG_STREAM` after training (X2) | NO-GO (absent everywhere) |
| Readback via `DP_GET_LINK_CONFIG` + DPCD `0x202-0x204` lane status | ready (G5-3 `VerifyLinkConfig`) |
| Rollback = `DP_CTRL` lane-count 0 / disable link config + OR release, not raw DPCD (R1) | partial (G5-3 `Rb*` steps exist; G5-6 does not use them) |
| RPC: no stale-reply aliasing after a timeout (K2) | recommended |
| Offline gate (`fmt`, `clippy -D warnings`, `cargo test --workspace`) | GO |

**Verdict: NO-GO.** Minimal blockers: **D2** (gate-9 bypass), **D3/D9/X3** (gate decision before mutations, in model **and** G5-6), **X1** (empty NVC670 params), **X2** (`DP_CONFIG_STREAM`), **X4/X7** (G5-6 forward order must match G5-3), **X8** (SOR→route glue), **X6** (a non-aliasing selector value), and the KMD wiring of G5-3 itself (nothing in `kernel-wddm` issues the G5-3 plan).

### Gate 5: from-scratch EVO modeset, scanout, hardware vblank

Everything in gate 4a, plus:

| Check | Status |
|---|---|
| `pbTargetAperture = PHYS_PCI_COHERENT (3)` for the snooped cached push buffer, or an uncached buffer with `PHYS_PCI` + `cacheSnoop=0`, consistently (D1) | NO-GO |
| Dedicated gate-5 interlock: opt-in + persisted `'B'` lock + once per load + explicit from-scratch ack; does **not** depend on `heads_before > 0` (K1); one policy shared with `hw_gate` (K3) | NO-GO |
| Display instance memory carved out of VidMm segment 0 (or allocated and reported reserved) instead of the hard-coded `0x0200_0000` (N1) | NO-GO |
| Real ctxdma objects for the scanout surface and the Core/Window notifiers, bound in the display RAMHT (N1); no fixture handles; G5-1/G5-2/G5-5 handles must be the same objects (X9) | NO-GO (no builder in any model) |
| Core: `HEAD_SET_HEAD_USAGE_BOUNDS`; window usage bounds with `MAX_PIXELS_FETCHED_PER_LINE ≥ 1920`, `ILUT_ALLOWED`, TAPS_2; format bounds = only `RGB_PACKED4BPP` (D4, D5) | encoder fixed in G5-2 (landed); **NO-GO** until `first_modeset_model`/KMD use it (D4/D5 tests still fail) |
| Window: `SET_POINT_IN`, identity FMT CSC, `COMPOSITION_CONTROL` bypass, ILUT/semaphore clears, notifier (W1) | `[V]` encoder fixed in G5-2 (landed, golden-tested); wiring open |
| `DP_CONFIG_STREAM` (SST: TU 64, watermark, h/vBlankSym, EF) before the Core UPDATE (D8) | NO-GO (absent from G5-3 as merged; X2) |
| Interlocked Core+Window UPDATE; never wait on Core *completion* before kicking the interlocked Window; bounded notifier wait (nouveau: 2 s, `NV: dispnv50/corec37d.c:82-92`) | G5-2 encodes the interlocked pair (golden); sequencing/bounded wait open until G5-1 lands |
| Hardware vblank delivered from GSP events without the RPC poller dropping them (K2), and no software tick as a vsync source | designed in G5-4 (host ISR), **not wired**; OQ-2 vector and OQ-3 scanout latch unresolved; K2 no longer on this path |
| Invalid head/SOR/window fail closed (D6) | NO-GO |
| Rehearsal digest covers the actual Core/Window dwords (V1); G5-2 and G5-5 agree on surface words and alignment (X5) | NO-GO (words agree, alignment does not) |
| Fail-fast StartDevice budget for the gate-5 attempt, with rollback (K4) | model exists (G5-6) but its forward order contradicts G5-3 (X3/X4/X7); not wired |
| `HANDOFF.md` updated with SHA before the run; KDNET attached; VM only | process |

**Verdict: NO-GO.** Minimal blocker set on `86baf4a`, in the order to clear them:

1. **Safety gating:** D2 (gate-9 bypass), D3/D9/X3 (decision before mutations), K1 (a gate-5 interlock that does not need an active head), X6 (non-aliasing selector).
2. **RM sequence correctness:** X1 (empty NVC670 params), X4 (root objects before DP_CTRL), X2 (`DP_CONFIG_STREAM`), X7/R1 (no raw AUX), X8 (SOR→route/protocol glue), plus wiring G5-3 into the KMD.
3. **Display engine inputs:** D1 (aperture 3), N1/X9 (real ctxdma objects and reserved display instance memory, one set of handles shared by G5-1/G5-2/G5-5), D4/D5/D6/V1 (switch the model and KMD to the G5-2 encoder and fail closed on bad heads), X5 (one alignment rule).
4. **Hardware vblank:** wire G5-4 (OQ-2 vector, per-head EN, head AWAKE), and resolve OQ-3 (use a window-notifier/semaphore completion source, or find the scanout-address latch). K2 must still be fixed for HPD/`DP_IRQ`.
5. **Recovery:** align G5-6's forward/undo model with G5-3 (X3, X4, X7), then wire it.

Everything on the list is offline-only work; none of it needs hardware. The first VM-eligible run is the redefined RM-only stage (5a) once item 1, item 2 and the KMD wiring of G5-3 are done.

## Sibling ticket status (merged-code view)

| Ticket | State | Review-2 verdict |
|---|---|---|
| G5-1 `evo_channel_model` | commit `22c6b0c` on `wt/g5-1-evo-alloc`, **not on main** | Wire structs and aperture HAL (aperture 3) look right; descriptors only, no ctxdma object/RAMHT builder (N1), rollback has no push-buffer unregister (X9). Re-review at merge. |
| G5-2 `evo_method_stream` | merged | Matches the open class headers on every checked method; scalers, usage bounds, notifiers, interlock all correct (guards). Gaps are integration: X5 alignment, X8 protocol/SOR glue, and the model still uses the old encoder. |
| G5-3 `gate5_rm_sequence_model` | merged | Correct tiering and ordering except X1 and X2 (and OQ-4 hibernate caveat). Not wired into the KMD. |
| G5-4 `vblank_notify_model` / `irq_demux_model` | merged | `[A]` Sound design; fail-closed table reviewed against the code; unwired, OQ-2/OQ-3 open. |
| G5-5 scanout model | merged | Words agree with G5-2 (guard); 1024 B rule disagrees with G5-2 (X5); ISO ctxdma creation still unowned. |
| G5-6 `gate5_rollback_model` | merged | Good undo/journal design; forward model contradicts G5-3 (X3, X4, X7). |
| G5-8 runbook | merged | Digit table partly stale (X6); `[A]` correctly says gate 5 needs a training stage that no build can produce yet. |

Each sibling must be re-reviewed against this checklist when its status changes. This document is not yet listed in the `AGENTS.md` docs pointer map (that file is outside this ticket's scope); the orchestrator can register it.
