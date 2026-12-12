# Gate-5 Readiness Review (G5-7, adversarial)

**Evidence class: `[A]` static analysis plus `[V]` offline tests only.** No VM, no GPU, and no host action was run for this review. Nothing here is VM- or silicon-verified. Reference sources: `open-gpu-kernel-modules` 620.85 (`~/nvdriver-ref/open-gpu-kernel-modules`, cited as `OG:`), nouveau (`~/nvdriver-ref/linux-nouveau/drivers/gpu/drm/nouveau`, cited as `NV:`), and this repo. No closed binary, decompiled output or stock-capture file was read.

Target: true gate 5 = a from-scratch 1920x1080@60 DP SST modeset on GA104 (displayId `0x800`, DP-A, HBR3-capable sink, untrained link, no active head), scanning out a driver surface with hardware-sourced vblank. Full WDDM, nothing faked.

Reviewed trees: **review 1** `8a2b5c7` (findings D1–N3). **Review 2** `86baf4a` (G5-2/3/4/5/6/8 merged; cross-model findings X1–X9). **Review 3 (G5-7c)** `13c029e` = `main` with the first-modeset adaptation, G5-3b, G5-6b, G5-2c, G5-4c, G5-1 ctxdma/RAMHT, G5-9 runbook and the scanout ISO join merged. **Review 4 (G5-7d)** `97c6c70` = `main` with the KMD safety batch (`bd17b0d`), the Pi-2 e2e fixes (Y1–Y5, `3228db7`/`f0cb138`) and the G5-3d stream calculator (`48d3ce4`) merged. Review 4 is the authoritative status and go/no-go **for that tree**; the Review 3/4 tables are kept as history.

**G-ACC-2 status update (main `661a24d`, current):** Z1 is fixed in code — `G5MutationPermit::consult` now uses the independent `evaluate_gate5` / `Gate5Stage` policy (`6077c54`, `7da1799`), not `evaluate_gate`'s `boot_kicks`; the old `z1` test still asserts the removed mapping and is stale/ignored. Z2 is fixed (`4cf90ba`, `b4146e9`): the calculator takes nouveau's symbol rate and the vectors are `(20, 947, 6796)`. Z3 and Z4 are fixed (`22e1e00`, `b4146e9`): the e2e calls `compute_dp_stream_watermark` + `apply_stream_params` and uses `hardware_vblank_proven`. `GET_ACTIVE` `0x1f` remains open. Current gate status and the ranked blocker table are in [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md) §6–§7.

**Headline of review 3: `git diff 86baf4a 13c029e -- kernel-wddm` was empty.** Every merge since review 2 is a pure model, test or document. The KMD is unchanged, so every KMD-side finding (D1, D2, K1–K4, N1's hard-coded instance memory) is still open, and none of the models is wired. A tripwire test (`tripwire_kmd_has_no_gate5_dispatcher_yet`) fails when the dispatcher from `GATE5_KERNEL_WIRING_DESIGN.md` lands, to force a re-review of the wired code. **Review 4 headline: the KMD diff `13c029e..97c6c70` only removes or denies hardware writes; it enables none, and the Gate-5 dispatcher is still absent.** The e2e and calculator findings are in "Review 4" below.

Regression tests, two files (guards pass; the remaining `#[ignore = "G5-7 …"]` entries are N1 and the stale Z1 mapping, which fail or assert removed code; each fix commit removes its own `#[ignore]`):

- [`src/nvidia/tests/gate5_review.rs`](../src/nvidia/tests/gate5_review.rs): review 1, 6 guards + defects D1–D9. D1 and D2 were fixed by `bd17b0d` and are un-ignored (D2 is rewritten as `d2_gate9_legacy_update_path_is_closed`); D3–D9 target only the legacy `run_modeset`/`run_gate_ladder` rehearsal and stay ignored with that stated. Run with `-- --ignored`.
- [`src/nvidia/tests/gate5_cross_model.rs`](../src/nvidia/tests/gate5_cross_model.rs): reviews 2–3. X1–X5, X7, X8 and Y1–Y6 were fixed by their owners and are un-ignored guards; N1 remains open, and the old Z1/Z2 entries are stale on current main (see the G-ACC-2 status update above). Run `cargo test -p nv-win-core --test gate5_cross_model -- --ignored`.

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

## Review 2: merged-code status and cross-model findings (main `86baf4a`, historical; see Review 3 for current status)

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
| X5 | MED | **Fixed in G5-2c.** `IsoProgram::matches_surface` validates through G5-5's resolver, so both paths reject offsets not divisible by 1024 bytes. The C67E payload remains encoded in 256-byte units. The 1024-byte requirement follows the open NVKMS policy; actual silicon acceptance remains unverified. | `evo_method_stream.rs`; `present_model.rs`; `vram_vaspace_model.rs:887-892`; `OG: nvkms-types.h:106` | `x5` enabled |
| X6 | MED | Gate numbers alias across three namespaces. KMD selector: `4` = **legacy bare UPDATE kick** (mutating), `5` = denied "4a" stub, `9` = legacy experiment. G5-3: `Gate4a = 4`, `Gate5 = 5`. `hw_gate`: slots `0`/`4` are kick-count positions (slot 4 is `OutOfOrder` on any fresh boot, so `GATE4A_SLOT` can never be an independent policy decision). `docs/GATE_ESCALATION_RUNBOOK.md`'s digit table is also stale. An operator following the G5-3 vocabulary ("write 4 for gate 4a") would arm a bare display UPDATE. | `evo_gate_model.rs:21-32`; `gate5_rm_sequence_model.rs:84-107`; `first_modeset_model.rs:50-52`; `hw_gate.rs:57-66` | `x6` + guard `guard_hw_gate_slot4_…` |
| X7 | MED | G5-6's first two forward steps are raw AUX writes (DPCD `0x600` D0, DPCD `0x100/0x101`) with undo `AuxPowerD3`/`ClearLinkConfig`. Under GSP-RM nouveau's `aux_pwr` is a no-op and RM owns the sink link config (D7/R1). G5-3 is RM-only. The rollback model reintroduces the mixed-trainer hazard. | `GATE5_ROLLBACK.md` rows 0-1, undo 12-13; `NV: r535/disp.c:958-1032,1115-1135` | `x7` |
| X8 | MED | **Protocol and SOR glue is missing.** G5-2 `Route.protocol` and `Route.sor` are caller inputs; G5-3's `DfpAssignSorParams::assigned_masks` returns SOR masks, but no model converts the ASSIGN_SOR readback into `route.sor` or `DpProtocol`. Nouveau derives the SOR protocol from the DP link bit of the assigned output (`dispnv50/disp.c:1822-1850`: `(link & 1) ? DP_A : DP_B`). A wrong protocol drives the wrong sublink. Only the encoder side is pinned (guard `guard_g52_route_…`). | `evo_method_stream.rs:104-112`; `gate5_rm_sequence_model.rs:349-372` | doc only |
| X9 | MED | **Partially fixed in G5-2c.** `NotifierSlot` carries `NotifierCtxDma`; `FirstModeset.surface_dma` carries `IsoCtxDma`; the builder checks record bounds and requires the ISO program handle to match its descriptor. Actual RM object creation/RAMHT binding, route-to-Window allocation identity, NVC670 root parentage and real resource lifetime remain integration work. G5-1 rollback still has no push-buffer unregister while G5-6 plans it. | G5-2 `evo_method_stream.rs`; G5-1 `evo_channel_model.rs`; `NV: r535/disp.c:165-182,1424-1432` | type-level joins guarded; RM binding remains open |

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

## Review 3: status on `13c029e` (G5-7c)

### Status of every finding

| ID | Status on `13c029e` | Evidence |
|---|---|---|
| D1 aperture 2 vs 3 | **OPEN** (KMD unchanged). | `d1` fails; `ampere.rs:1623,2289,2387` |
| D2 gate-9 bypass | **OPEN** (KMD unchanged). Blocks any VM run: it shares the selector file. | `d2` fails |
| D3/D9 mutating steps before the gate decision | **OPEN in the legacy rehearsal and reproduced in the new e2e** (Y1, Y2). The G5-6b forward order is correct (gate = step 0); the e2e that claims to follow it is not. | `d3`, `d9`, `y1`, `y2` |
| D4/D5/W1 usage bounds, window packet | **Fixed** in the G5-2 encoder, which the e2e uses. The legacy `run_modeset` still calls the old `evo_core`/`evo_window` encoders and its `0x0012_0000`/`u32::MAX` literals. Severity LOW now (the legacy rehearsal is not wired). | `d4`, `d5` still fail; `guard_g52_head_and_window_usage_bounds_…` passes `[V]` |
| D6 invalid head → head 0 | **OPEN**, in the legacy model and twice in the e2e (Y3). | `d6`, `y3` |
| D7 mixed trainers | **Fixed in the plans**: G5-3b plans RM `DP_CTRL` only and G5-6b has no raw-AUX forward steps. `dp_train_sequence` still emits manual CR/EQ steps; the e2e uses it only to pick a rate/lane ladder. LOW. | `x7` passes; `d7` fails `[V]` |
| D8 SOR assign + stream config | **Fixed in the G5-3b plan** (`AssignSor`, `DpConfigStream`, glue `route_sor_and_protocol`). The e2e does not use the glue (Y5), and the stream parameters are never computed (Y6). | `x2`, `x8` pass; `y5`, `y6` |
| K1 interlock needs an active head | **OPEN**; design only (`G5MutationPermit`, `GATE5_KERNEL_WIRING_DESIGN.md`). | — |
| K2 RPC reply aliasing; K3 policy split; K4 StartDevice budget; N3 stale comment | **OPEN** (KMD unchanged). | — |
| N1 ctxdma / RAMHT / instance memory | **Model done, KMD open.** `evo_ctxdma_model` mirrors nouveau (guard added: RAMHT hash and context word match an independent transcription of `ramht.c`/`r535_dmac_bind`; GA102 `ramht_size = 0x2000` confirmed). The KMD still hard-codes `INST_VRAM = 0x0200_0000`. Which producer route GSP-RM accepts (host-written descriptor + RAMHT entry as nouveau does, versus RM alloc `NV01_CONTEXT_DMA` + bind as NVKMS does) is **UNVERIFIED**; the model supplies both encoders. | `guard_ramht_…` passes; `n1_kmd_…` fails |
| V1 digest ignores dwords | **OPEN**. The e2e is not digested; it reports dword counts (12/68/68) and `updates_finished` (Y4). | `y4` |
| X1, X2, X3, X4, X5, X7, X8 | **Fixed** by G5-3b/G5-6b/G5-2c; tests un-ignored and passing on `13c029e`. | `x1`–`x5`, `x7`, `x8` |
| X6 aliasing gate numbers | **Resolved by design, not by code**: the wiring design uses a separate exact-token file `nvwin_g5_stage.txt` (`1` = 5a, `2` = 5b) and leaves the legacy digits alone, and the G5-9 runbook says so. The legacy selector (digit 4 = bare UPDATE) still exists, so the test stays ignored until the dispatcher is implemented; replace it then with an exact-token parser test. | `x6` |
| X9 G5-1 joins | **Partly closed** (descriptors, `evo_ctxdma_model`, scanout ISO join). Push-buffer unregister was removed by verdict (G5-1 cites five open sources that show no unregister on any teardown path; accepted on that evidence, not re-derived here). Window-instance identity and NVC670 parentage are KMD work. | — |
| G5-4 OQ-2 / OQ-3 | **Closed as mechanism/negative result.** OQ-3: no open scanout-address register exists, so completion is proven by notifier FINISHED + tracked address + `LAST_DATA` retrace (`hardware_vblank_proven`, used by the fuzz suite). That is an inference, not a hardware readback, and is the right fail-closed design. OQ-2: the vector comes from `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE` (`0x20800a5c`, exists in `ctrl2080internal.h:1480`). It is an INTERNAL control, and whether GSP-RM serves it to our host client is **UNVERIFIED**; treat it as a read-only probe to validate first. The e2e still uses the old tautological `hardware_vblank_latched(addr)` (the address it passes in is the address it programmed), not the proven path. | `y4`; code review |

### New findings (review 3)

| # | Sev | Finding | Test |
|---|---|---|---|
| Y1 | HIGH (model) | `run_full_ladder_e2e` evaluates `hw_gate` after the AUX, RM-train, scanout-bind and method-encode stages. With **no opt-in**, its own rollback report lists eight completed mutating steps (`completed_mask = 0x03de`: root alloc, SOR assign, sink power, DP train, push-buffer registration, channel alloc, ISO resources, notifier arm) before the gate says no. D9 reproduced on the new e2e path (the legacy rehearsal is unchanged and not wired), and it contradicts the G5-6b order (gate = step 0) that it imports; see [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md) O9. | `y1` |
| Y2 | MED (model) | The e2e builds its failure prefix with the `AuxPowerD0` / `WriteLinkConfig` / `TrainLink` compatibility aliases, which now name `SinkPowerD0` / `AssignSor` / `DpCtrlTrain`. The AUX-only probe is therefore recorded as an RM SOR assignment and sink power-up, and no failure prefix contains the gate bit. The rollback tests pass (`Clean`) because the simulator accepts any mask, not because the prefixes are valid. | `y2` |
| Y3 | MED | Invalid head `0x100` completes: `u8::try_from(cfg.head).unwrap_or(0)` appears twice in the e2e (D6). | `y3` |
| Y4 | MED (model) | The e2e passes the encoded Core/Window **method words** to `updates_finished`, which takes the **notifier** snapshots. The happy path reports `updates_finished == Some(false)` and still completes the flip. The "update finished" proof the design requires before arming the head is not exercised. | `y4` `[V]` |
| Y5 | MED | The e2e route is `cfg.sor` plus a hard-coded `DpProtocol::A`; `route_sor_and_protocol` (X8 glue) is never called. | `y5` |
| Y6 | **HIGH** | **`DP_CONFIG_STREAM` cannot be issued with valid values.** `waterMark`, `hBlankSym`, `vBlankSym` are left 0 ("OQ-12: caller timing values"), and nothing computes them. Nouveau derives them from mode, link rate, lane count and bpp (`dispnv50/disp.c:1607-1730`). A zero watermark is the "no signal / underflow" failure that the step is there to prevent. X2 added the step; this is the missing half. | `y6` |
| L2 | LOW | The e2e maps the trained rate only for RBR/HBR2 (`_ => None` → `InvalidSurface` at "MethodEncode"). The planner's fewest-lanes ladder reaches HBR2×1 first, so the canonical case works, but a sink that trains only at HBR3 fails with a misleading stage. | — `[A]` |
| L3 | LOW | The gate-deny and encode failures are both reported as `E2eStage::MethodEncode`, so a denied gate is indistinguishable from an encoder error in the report. | — |

### Verified correct on `13c029e` (no action)

- G5-3b plan order and codecs: roots → reads → audio off → `ASSIGN_SOR` → `NOTIFY_LT` → main link down → OD packet → `DP_CTRL` (`arg2 = 0x41401` for HBR2×1, EF) → `NOTIFY_LT` end → `DP_CONFIG_STREAM` → main link up → verify → monitor power → AVI/GCP; `NOTIFY_LT 0x73138f` exists in `ctrl0073dp.h:3689`; the NVC670 root is allocated empty; every mutating step is Gate5.
- G5-6b forward order (gate first, root before train, no raw AUX) and its holdings.
- G5-2/G5-5 word agreement on the C67E surface words, 1024-byte alignment, format `0xe6`/`0xcf`.
- G5-1 `evo_ctxdma_model` hash/context/size constants against nouveau (guard).

## Review 4: status on `97c6c70` (G5-7d)

### KMD diff audit (`git diff 13c029e 97c6c70 -- kernel-wddm`)

Question asked: does anything in the diff **enable** a new hardware write? Answer: **no** `[A]`. Details:

| Area | Result `[A]` |
|---|---|
| Gate-9 legacy EVO path (D2) | Deleted: `ampere_core_channel_legacy`, `ampere_window_channel`, `ampere_log_window_state`, `ampere_core_push_probe` no longer exist. Selector 9 now logs `LegacyExperimentDenied` and runs only the read-only probe tail. `d2_gate9_legacy_update_path_is_closed` passes `[V]`. |
| Permit ordering | `ampere_display_probe` returns before the first RM allocation when an experimental selector (Probe / AllocateChannels / NopKick / LegacyBareUpdate) is not permitted. `ampere_evo_gates` is reached only after `evo_mutation_permit`. The permit consults `hw_gate::evaluate_gate` first, then `evo_kick_begin()` stays as the second layer (persisted `B` lock, once per load, active head). Deny logs `EvoSafe`. |
| Permit semantics | `G5MutationPermit` is a **deny-all stub**: `hw_gate_decision` hard-codes `opt_in_present: false, boot_kicks: 0`. No code path can produce `Allow`. This is fail-closed, and it means the VM ladder is closed until persistence is wired (not a defect; see Z1 for the design problem behind it). |
| Token parsing | `nvwin_evo_gate.txt` requires exactly one byte (`evo_gate()`: `bytes.len() == 1`). `nvwin_g5_stage.txt` matches the exact slices `[b'1']` and `[b'2']`; everything else (empty, `"1\n"`, `"01"`, `"3"`) is `Disabled`. No fail-open parse path found. A trailing newline from an editor therefore disables the stage (strict by design; document it in the runbook). |
| New selector reach | The G5 selector is a distinct deny-only namespace (`x6_gate5_selector_is_a_distinct_deny_only_namespace` passes `[V]`). It does not alias the legacy digits. |
| Aperture (D1) | `pb[40..44]` now writes `3` (`PHYS_PCI_COHERENT`). The site is behind the denied permit, so it is unreachable today. `d1` passes `[V]`. |
| `dxgk.rs` | Comment-only SAFETY annotations (211 lines); no code change found. |
| Error ordering / rollback | Denied selectors return before any allocation, so there is nothing to roll back. No new allocation was added. |
| IRQL / locking | No new lock, wait or IRQL-sensitive call in the diff. The permit runs in `DxgkDdiStartDevice` (PASSIVE) like the code it guards. |
| Still reachable (LOW) | Selector 0/5/unsupported/9 still run client/device/subdevice/display-common RM allocation plus read-only queries, which is more than the "gate 1 read-only" description implies. They are not EVO mutations, but they are RM writes. Worth listing in the runbook. |
| Still open (KMD) | K2 (RPC reply aliasing), K3 (policy split), K4 (StartDevice budget), N3 (stale comment), N1 (`INST_VRAM = 0x0200_0000` hard-coded). |

### Status of every finding

**This table is the Review 4 snapshot (`97c6c70`). Current status is in the G-ACC-2 update above and in [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md).**

| ID | Status on `97c6c70` | Evidence |
|---|---|---|
| D1 aperture | **Fixed** (aperture 3, unreachable today). | `d1` passes `[V]` |
| D2 gate-9 bypass | **Fixed** (code deleted). | `d2_…closed` passes `[V]` |
| D3/D9 mutating steps before the gate | **Fixed** in the e2e (gate = step 0) and in the KMD (`d9_hw_gate_denies_before_selector_mutations`). The legacy rehearsal is unchanged and stays ignored. | `y1`, `d9_…` pass `[V]` |
| D4–D8 | Legacy rehearsal only; ignored with that stated. | — |
| Y1–Y5 | **Fixed** by `f0cb138`; tests un-ignored and passing. | `y1`–`y5` `[V]` |
| Y6 | **Fixed on current main** (Z2/Z3); see the G-ACC-2 update. | `y6`, `z2` pass `[V]` |
| X6 | Resolved: separate exact-token namespace, implemented as deny-only. | `x6_…` passes `[V]` |
| K1 | **Fixed on current main** (Z1: independent `evaluate_gate5`/`Gate5Stage` policy); see the G-ACC-2 update. | `z1` is stale/ignored |
| K2, K3, K4, N1, N3 | **Open** (KMD). | `n1` fails |
| X9, OQ-2, OQ-3 | Unchanged from review 3. | — |

### New findings (review 4)

| # | Sev | Finding | Test |
|---|---|---|---|
| Z1 | MED (design) | `G5MutationPermit::consult` maps `RmOnly => requested_gate 1` and `FullModeset => 2`, and the legacy digits 1–4 map the same way. `hw_gate::evaluate_gate` only advances when `requested_gate == boot_kicks`, so on a fresh boot (`boot_kicks == 0`) every such request is `OutOfOrder` **even with the opt-in present**. Once persistence is wired, the permit can never `Allow` the first stage. The deny-all stub hides this today. The mapping must be changed (stage → slot 0 for 5a, slot 1 for 5b, or a separate gate-5 counter) before the permit is un-stubbed. | `z1` (ignored) |
| Z2 | **HIGH** (latent) | The G5-3d calculator takes `link_rate_hz_per_lane`, and its tests and vectors pass the **bit rate** `5_400_000_000` for HBR2. Nouveau's `nv50_sor_dp_watermark_sst` uses `minRate = outp->dp.link_bw * 1000`, where `link_bw` is in kB/s of payload per lane (`{810000, 540000, 270000, 162000}`), so HBR2 is `540_000_000`. The pinned HBR2×1 vector `(20, 9732, 68323)` is 10x too large; with nouveau's unit the result is `(20, 947, 6796)`. 9732 hBlankSym exceeds the 1018 symbols that fit in 1080p60 horizontal blanking at HBR2. The arithmetic is correct: with nouveau's unit it matches an independent transcription (`guard_dp_stream_calculator_matches_nouveau_with_nouveau_units` passes `[V]` for HBR2×1/×4, HBR3×4, RBR×4). The defect is the unit and the pinned vectors. A caller passing the DPCD line rate would program ten times too many symbols into `DP_CONFIG_STREAM`. Fix: take nouveau's unit (kB/s or DPCD code), re-pin the vectors, and reject results that exceed the blanking interval. | `z2` (ignored) |
| Z3 | MED (model) | `run_full_ladder_e2e` never calls `compute_dp_stream_watermark` or `DpConfigStreamParams::apply_stream_params`, so the e2e plan still carries `DP_CONFIG_STREAM` with zero fields. Y6 passes because "some model computes" the values, not because the e2e uses them. Wire it after Z2 is fixed. | — `[A]` |
| Z4 | LOW (model) | The e2e still uses the tautological `hardware_vblank_latched(head8, hw_addr)` instead of the proven-latch path; `unwrap_or(0)` remains in the legacy rehearsal (lines for `head8`/dimensions). Neither is reachable from the KMD. | — `[A]` |

### Verified correct on `97c6c70` (no action)

- KMD safety batch: permit before first mutation, strict token parsing, legacy path deleted, aperture 3 `[A][V]`.
- G5-3d arithmetic against nouveau, given nouveau's unit `[V]`.
- Y1–Y5 e2e fixes: gate first, valid failure prefixes, head fail-closed, notifier proof, SOR route from readback `[V]`.

## Go / no-go (G5-7d, main `97c6c70`)

Replaces the review-3 table. Stage names as before. "Model" = offline pure-model readiness; "KMD" = state of `kernel-wddm`.

| # | Criterion | 5a | 5b | Model | KMD | Blockers |
|---|---|:-:|:-:|---|---|---|
| 1 | Dedicated exact-token selector, no aliasing | req | req | done | **parser + deny-only; no dispatcher** | — |
| 2 | Gate-9 legacy path removed | req | req | n/a | **done** | — |
| 3 | One permit before the first mutation; deny ⇒ zero mutating calls | req | req | **GO** (e2e fixed) | stub, deny-all, ordering correct | **Z1** (slot mapping), persistence |
| 4 | RM roots allocated empty | req | req | **GO** | not wired | — |
| 5 | `ASSIGN_SOR` readback → route | req | req | **GO** | absent | — |
| 6 | Single RM source trainer | req | req | **GO** | not wired | — |
| 7 | `DP_CONFIG_STREAM` computed values | req | req | calculator exists, **wrong unit**; e2e does not use it | absent | **Z2**, Z3 |
| 8 | Link verify + RM-owned rollback | req | req | **GO** | not wired | — |
| 9 | Fail closed on bad head / SOR / window | req | req | **GO** in e2e | — | — |
| 10 | No EVO channel / push buffer / UPDATE in 5a | req | n/a | **GO** | selector absent | dispatcher |
| 11 | Push-buffer aperture 3 | n/a | req | **GO** | **fixed** (unreachable) | — |
| 12 | Reserved instance memory; real ctxdma + RAMHT | n/a | req | **GO** | hard-coded `0x0200_0000` | N1 |
| 13 | EVO methods from the G5-2 encoder | n/a | req | encoder **GO** | not wired | — |
| 14 | UPDATE pair, notifier FINISHED proven before head arm | n/a | req | **GO** (Y4 fixed) `[V]` | absent | — |
| 15 | Scanout surface pinned, one format | n/a | req | **GO** | not wired | — |
| 16 | Hardware vblank (OQ-2 vector UNVERIFIED on GSP-RM) | n/a | req | models GO; e2e uses old latch | absent | OQ-2, Z4 |
| 17 | No synthetic completion | n/a | req | GO | existing audit | — |
| 18 | RPC hygiene, bounded StartDevice | req | req | n/a | **OPEN** | K2, K4 |
| 19 | Rollback journal wired into Stop/TDR/D3 | req | req | **GO** (model) | absent | — |
| 20 | Offline gate | req | req | **GO** | GO | — |
| 21 | `HANDOFF.md` updated first; VFIO VM + KDNET; host never restarted | req | req | process | process | — |

**Verdict 5a (RM-only link bring-up): NO-GO**, but closer: the KMD no longer has an unsafe bypass, and the model blockers shrank to Z2/Z3. Minimal remaining blockers, in order:

1. **Z2 then Z3** (model): fix the calculator's unit and vectors; call it from the e2e and from the plan builder.
2. **Z1** (design): fix the permit slot mapping, then wire the persisted opt-in and boot counter so `Allow` is reachable.
3. **KMD dispatcher** for `nvwin_g5_stage.txt` stage 1 only, executing the G5-3b plan with the G5-6b journal and rollback, bounded and failing fast (K2, K4). The tripwire fails when it lands and forces a re-review.

**Verdict 5b (EVO modeset + vblank): NO-GO**, behind 5a evidence. Additional blockers: N1 (reserved instance memory plus the verified ctxdma producer route), wiring the G5-2 encoder with handles that match the bound ctxdma objects (X9), the G5-4 vblank wiring with the OQ-2 probe validated first, and the proven-latch path in place of Z4. `[A]`

The first VM-eligible run is still **5a**, after items 1–3. Everything before it is offline work.

## Go / no-go (G5-7c, main `13c029e`, historical)

Stage names follow `GATE_ESCALATION_RUNBOOK.md` §6 and `GATE5_KERNEL_WIRING_DESIGN.md`: gate 4a is a deny-only isolation proof and trains nothing; **5a** = RM-only link bring-up (no EVO channel, no UPDATE); **5b** = EVO modeset + scanout + hardware vblank (requires 5a evidence). "Model" = offline pure-model readiness; "KMD" = state of `kernel-wddm`.

| # | Criterion | 5a | 5b | Model | KMD | Blockers |
|---|---|:-:|:-:|---|---|---|
| 1 | Dedicated exact-token selector (`nvwin_g5_stage.txt`), no aliasing with legacy digits | req | req | design only | absent | X6 |
| 2 | Gate-9 legacy path interlocked or removed | req | req | n/a | **OPEN** | D2 |
| 3 | One `G5MutationPermit` (opt-in, persisted `B` lock, once per load, no active-head requirement) taken **before the first mutation**; deny ⇒ zero mutating calls | req | req | G5-6b order OK; **e2e wrong** | absent | K1, K3, D3, D9, Y1, Y2 |
| 4 | RM roots allocated empty (NVC670 `argc 0`), before any DP control | req | req | **GO** | not wired | — |
| 5 | `ASSIGN_SOR` readback → `route.sor` + protocol; no hard-coded SOR/protocol | req | req | plan + glue GO; e2e ignores glue | absent | Y5 |
| 6 | Single RM source trainer (`NOTIFY_LT`, bounded `DP_CTRL` retry, status decode), no manual AUX CR/EQ | req | req | **GO** (plan, rollback) | not wired | D7 (LOW) |
| 7 | `DP_CONFIG_STREAM` with computed watermark / h/vBlankSym | req | req | step GO; **values missing** | absent | **Y6** |
| 8 | Link verify (`DP_GET_LINK_CONFIG` + DPCD `0x202-0x204`) and RM-owned rollback (`DP_CTRL` off, stream disable, main link down; SOR assignment held) | req | req | **GO** | not wired | — |
| 9 | Fail closed on bad head / SOR / window | req | req | legacy + e2e fail open | — | D6, Y3 |
| 10 | No EVO channel alloc, no push-buffer registration, no UPDATE in the 5a path (isolation provable by `GATE_ISOLATION_AUDIT`) | req | n/a | **GO** (G5-3 tiers) | selector absent | X6 |
| 11 | Push-buffer aperture `PHYS_PCI_COHERENT (3)` for the snooped cached buffer | n/a | req | G5-1 uses 3 | **writes 2** | **D1** |
| 12 | Display instance memory reserved outside VidMm; real ctxdma + RAMHT entries (route chosen and verified); no fixture handles | n/a | req | **GO** (`evo_ctxdma_model`) | hard-coded `0x0200_0000`; unwired | N1 `[A]` |
| 13 | EVO methods from the G5-2 encoder (usage bounds, window packet, notifiers, interlock); handles = the ctxdma objects actually bound | n/a | req | encoder **GO**; legacy path stale | not wired | D4/D5 (LOW) |
| 14 | Core+Window UPDATE published as an interlocked pair, bounded notifier wait, **notifier FINISHED proven before head arm** | n/a | req | sequencer GO; **e2e does not prove it** | absent | Y4 `[A]` |
| 15 | Scanout surface pinned VRAM, 1024-byte aligned, one format agreed by WDDM/allocator/encoder | n/a | req | **GO** (X5, ISO join) | not wired | — |
| 16 | Hardware vblank: stall vector found from `INTR_GET_KERNEL_TABLE` (**UNVERIFIED on GSP-RM**), per-head EN after the UPDATE, head AWAKE, ISR ack, proven-latch completion | n/a | req | design + models GO; e2e uses old latch API | absent | OQ-2 (probe), OQ-3 closed negative |
| 17 | No software vsync / synthetic completion on the full-WDDM path | n/a | req | GO | existing audit | — |
| 18 | RPC hygiene: no reply aliasing across retries, bounded StartDevice time | req | req | n/a | **OPEN** | K2, K4 |
| 19 | Rollback journal and bounded teardown wired into Stop/TDR/D3 | req | req | **GO** (model) | absent | — |
| 20 | Offline gate (`fmt`, `clippy -D warnings`, `cargo test --workspace`) | req | req | **GO** | GO | — |
| 21 | `HANDOFF.md` updated with SHA first; disposable VFIO VM, KDNET attached; host never restarted | req | req | process | process | — |

**Verdict 5a (RM-only link bring-up): NO-GO.** The model side is ready except Y6 (stream values) and the e2e fixes (Y1/Y2/Y3/Y5). The blocker is the KMD: rows 1, 2, 3, 18 and 19 have no implementation, and nothing issues the G5-3 plan. Minimal blocker list, in order:

1. **KMD safety:** remove or interlock gate 9 (D2); implement the exact-token `nvwin_g5_stage.txt` dispatcher and one `G5MutationPermit` that denies before every mutation (K1, K3, X6). Take the persisted lock before the first RM allocation.
2. **Model fixes needed before wiring:** Y6 (compute watermark/blank symbols from nouveau `nv50_sor_dp_watermark_sst` and the symbol math), Y1/Y2 (e2e gate first, valid prefixes), Y3 (head), Y5 (use the route glue).
3. **KMD execution of the G5-3b plan:** RM roots, `ASSIGN_SOR`, `NOTIFY_LT`/`DP_CTRL`, stream config, verify, with the G5-6b journal and rollback (rows 4–8, 19), bounded and failing fast (K2, K4).

**Verdict 5b (EVO modeset + vblank): NO-GO**, and it stays behind 5a evidence by design. Additional blockers beyond 5a: D1 (aperture 3), N1 (reserved instance memory plus the verified ctxdma producer route), the G5-2 encoder wired in place of the legacy path with handles that match the bound ctxdma objects (X9), Y4 (prove notifier FINISHED before head arm), and the G5-4 vblank wiring with the OQ-2 vector probe validated first. K2 must be fixed for HPD/`DP_IRQ`. `[A]`

Everything above except the VM run itself is offline work. The first VM-eligible run is **5a**, after items 1–3.

## Sibling ticket status (merged-code view, `13c029e`, historical; see Review 4 for current)

| Ticket | State | Review-3 verdict |
|---|---|---|
| G5-1 `evo_channel_model`, `evo_ctxdma_model` | merged | Channel structs and aperture HAL correct; N1 model complete and matches nouveau; KMD does not use either. |
| G5-2 / G5-2c `evo_method_stream` | merged | Correct against the class headers; alignment and ISO join agree with G5-5. Remaining issue is its consumer (Y4, Y5). |
| G5-3 / G5-3b `gate5_rm_sequence_model` | merged | X1, X2, X8 fixed. Missing: stream values (Y6). Not wired. |
| G5-4 / G5-4c vblank + irq | merged | Sound; OQ-3 closed negative with a proven-latch design; OQ-2 depends on an unverified INTERNAL control. Unwired. |
| G5-5 scanout model | merged | Agrees with G5-2c. Unwired. |
| G5-6 / G5-6b rollback + journal | merged | Forward order now correct (gate first, RM-only). Its consumer (the e2e) does not follow it (Y1, Y2). Unwired. |
| G5-8 / G5-9 runbook | merged | Adopts the deny-only 4a and 5a/5b staging; selector design resolves X6 on paper. |
| `first_modeset_model` adaptation | merged | Legacy rehearsal unchanged (D3–D9 shape); new `run_full_ladder_e2e` uses the real builders but has Y1–Y5. |

## G5-2 follow-up status (local work based on main `97c6c70`)

| Finding | Update | Evidence |
|---|---|---|
| D4/D5/W1 legacy `run_modeset` path | Routed the GA104 rehearsal through `evo_method_stream::encode_1080p60`; enabled regression guards check head bounds, format/fetch bounds, point-in, CSC, composition, ISO and notifier methods. The 68/68 method arrays replace the reduced `scanout_plan` output in this rehearsal. | `gate5_review.rs` D4/D5/W1 `[V]` |
| V1 trace digest | `EvoPlanScanout` trace payload now carries FNV-1a hashes of each complete method array. The golden EVO vector is unchanged; the trace pin changed because its payload now includes actual methods. | `first_modeset_model::tests::legacy_trace_pins_the_encoded_g5_method_dwords` `[V]` |
| UPDATE completion | `UpdateSequence` now decodes raw Core/Window notifier snapshots, has explicit per-wait poll budgets and classifies malformed record, timeout and transport/readback failures. Any uncertain completion after PUT holds resources for quiescence. | `evo_update_sequence/tests.rs` `[V]` |
| G5-3d vs G5-2 timing | Added a cross-model guard connecting DP stream clock/depth/blanking inputs with the encoded C67D head pixel clock and EDID raster/blank coordinates. | `gate5_cross_model::g53d_dp_stream_matches_g52_head_clock_depth_and_blanking` `[V]` |

The separate `evo_bringup::ValidatedScanout` transaction still accepts the legacy reduced `ModeTiming`/surface shape and lacks the trained-lane and ownership inputs needed to substitute `FirstModeset` safely. The new first-modeset rehearsal no longer consumes that path. Wiring the runtime sequencer to G5-2 remains open; no guessed link rate or fabricated ctxdma descriptor was added.

Each sibling must be re-reviewed when its status changes. When the KMD dispatcher lands, the tripwire test fails; re-run this review against the wired code first.
