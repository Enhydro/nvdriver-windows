# Gate-5 Readiness Review (G5-7, adversarial)

**Evidence class: `[A]` static analysis plus `[V]` offline tests only.** No VM, no GPU, and no host action was run for this review. Nothing here is VM- or silicon-verified. Reference sources: `open-gpu-kernel-modules` 620.85 (`~/nvdriver-ref/open-gpu-kernel-modules`, cited as `OG:`), nouveau (`~/nvdriver-ref/linux-nouveau/drivers/gpu/drm/nouveau`, cited as `NV:`), and this repo. No closed binary, decompiled output or stock-capture file was read.

Target: true gate 5 = a from-scratch 1920x1080@60 DP SST modeset on GA104 (displayId `0x800`, DP-A, HBR3-capable sink, untrained link, no active head), scanning out a driver surface with hardware-sourced vblank. Full WDDM, nothing faked.

Reviewed tree: `8a2b5c7` (wt/g5-7-review). Sibling tickets G5-1..G5-6 and G5-8 had **no commits** on their branches when this was written. Their uncommitted WIP was skimmed and is noted at the end. It is not reviewed as landed code.

Regression tests: [`src/nvidia/tests/gate5_review.rs`](../src/nvidia/tests/gate5_review.rs) holds 6 guards (pass) and 9 defect tests D1–D9. The defect tests carry `#[ignore = "G5-7 Dn …"]` and **fail on the current tree**. Run them with `cargo test -p nv-win-core --test gate5_review -- --ignored`. Each fix commit removes its own `#[ignore]`.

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

## Go / no-go checklists

### Gate 4a: DP link training only (display engine untouched)

| Check | Status |
|---|---|
| Gate 9 legacy path removed or behind the same interlock (D2): it shares the selector file, so it blocks **any** VM run | NO-GO |
| A KMD gate-4a selector exists, and `GATE_ISOLATION_AUDIT` proves it cannot reach channel alloc, kick or UPDATE | NO-GO (absent) |
| `hw_gate`/interlock evaluated and **Allow** before the first mutating AUX/RM step; deny ⇒ zero mutating steps (D3, D9 test) | NO-GO |
| SOR acquired with `DFP_ASSIGN_SOR` (`sorExcludeMask`, displayId `0x800`) and the OR index read back, not hardcoded (D8) | NO-GO |
| Training is RM `DP_CTRL` only: per-LTTPR target, `TRAIN_PHY_REPEATER`, EF and post-LT flags from DPCD, bounded `retryTimeMs` handling, `err` checked; no manual AUX CR/EQ (D7) | NO-GO |
| Readback via `DP_GET_LINK_CONFIG` + DPCD `0x202-0x204` lane status | ready (model) |
| Rollback = `DP_CTRL` lane-count 0 / disable link config + OR release, not raw DPCD (R1) | NO-GO |
| RPC: no stale-reply aliasing after a timeout (K2) | recommended |
| Offline gate (`fmt`, `clippy -D warnings`, `cargo test --workspace`) | GO |

**Verdict: NO-GO.** Minimal blockers: D2, D3/D9, D8 (assign SOR), D7.

### Gate 5: from-scratch EVO modeset, scanout, hardware vblank

Everything in gate 4a, plus:

| Check | Status |
|---|---|
| `pbTargetAperture = PHYS_PCI_COHERENT (3)` for the snooped cached push buffer, or an uncached buffer with `PHYS_PCI` + `cacheSnoop=0`, consistently (D1) | NO-GO |
| Dedicated gate-5 interlock: opt-in + persisted `'B'` lock + once per load + explicit from-scratch ack; does **not** depend on `heads_before > 0` (K1); one policy shared with `hw_gate` (K3) | NO-GO |
| Display instance memory carved out of VidMm segment 0 (or allocated and reported reserved) instead of the hard-coded `0x0200_0000` (N1) | NO-GO |
| Real ctxdma objects for the scanout surface and the Core/Window notifiers, bound in the display RAMHT (N1); no fixture handles | NO-GO |
| Core: `HEAD_SET_HEAD_USAGE_BOUNDS`; window usage bounds with `MAX_PIXELS_FETCHED_PER_LINE ≥ 1920`, `ILUT_ALLOWED`, TAPS_2; format bounds = only `RGB_PACKED4BPP` (D4, D5) | NO-GO (G5-2 WIP addresses this, unlanded) |
| Window: `SET_POINT_IN`, identity FMT CSC, `COMPOSITION_CONTROL` bypass, ILUT/semaphore clears, notifier (W1) | NO-GO (G5-2 WIP, unlanded) |
| `DP_CONFIG_STREAM` (SST: TU 64, watermark, h/vBlankSym, EF) before the Core UPDATE (D8) | NO-GO (absent from G5-3 WIP too) |
| Interlocked Core+Window UPDATE; never wait on Core *completion* before kicking the interlocked Window; bounded notifier wait (nouveau: 2 s, `NV: dispnv50/corec37d.c:82-92`) | open (G5-1/G5-2) |
| Hardware vblank delivered from GSP events without the RPC poller dropping them (K2), and no software tick as a vsync source | open (G5-4) |
| Invalid head/SOR/window fail closed (D6) | NO-GO |
| Rehearsal digest covers the actual Core/Window dwords (V1) | NO-GO |
| Fail-fast StartDevice budget for the gate-5 attempt, with rollback (K4) | open (G5-6) |
| `HANDOFF.md` updated with SHA before the run; KDNET attached; VM only | process |

**Verdict: NO-GO.** Minimal blocker set: D1, D2, D3/D9, D4+D5 (+W1), D7, D8 (`ASSIGN_SOR` + `CONFIG_STREAM`), N1 (ctxdma + reserved inst mem), and K1 (gate-5 interlock). K2 must be fixed before the hardware-vblank criterion can be met.

## Sibling ticket WIP (uncommitted, skimmed only, not a review)

- **G5-2** (`evo_method_stream.rs`, WIP): adds `HEAD_SET_HEAD_USAGE_BOUNDS = TAPS_2`, `FORMAT_USAGE_BOUNDS = RGB_PACKED4BPP`, window usage bounds `TAPS_2 | max_fetch`, `POINT_IN`, identity FMT, `COMPOSITION_CONTROL` bypass, notifiers. That covers D4, D5 and W1 in principle. Two points to check once it lands: (a) NVKMS C5+ also sets `ILUT_ALLOWED` by default (`nvkms-evo3.h:46-55`); (b) whether `first_modeset_model` switches to it, because D5 tests the model's literals.
- **G5-3** (`gate5_rm_sequence_model.rs`, WIP): adds `DFP_ASSIGN_SOR` and RM-only `DP_CTRL` with EF, which covers D7 and half of D8. `DP_CONFIG_STREAM` is **not** present yet.
- **G5-5** (`vram_vaspace_model`, WIP): display pitch/offset alignment. Nothing yet carves display instance memory out of segment 0 (N1).
- **G5-1, G5-4, G5-6, G5-8**: G5-1 shows no changes yet. The others have WIP not relevant to the defects above, not reviewed.

Each sibling must be re-reviewed against this checklist when it is committed.
