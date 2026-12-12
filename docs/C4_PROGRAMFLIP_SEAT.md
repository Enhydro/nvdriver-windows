# C4 ProgramFlip seat — design (deny-by-default, NOT enabled) [A]

**[A]** Status: DESIGN ONLY for review (orchestrator + G5-7) before seat code lands. Branch `wt/glm-c4` off Stage B tip `7c42b7d`. This document derives the exact EVO window-flip method sequence from the existing pure builder (`evo_method_stream::build_window_flip_stream`, docs/EVO_METHOD_STREAM.md) and open headers/newk/nvkms sources cited there — nothing is guessed; anything the open sources do not establish is listed as an open question (OQ) below. The seat lands **disabled**: no EVO write is reachable under any default selector, no hardware is contacted, and `program_flip_ready` stays false until a separately approved enabling step. **[A]**

## 1. Exact method sequence for one window flip [A]

**[A]** `build_window_flip_stream` emits two packets submitted as one interlocked pair, both PUTs published without polling between them [A] (EVO_METHOD_STREAM.md §Repeated Window flips):

- **Window packet (C67E):** SET_PRESENT_CONTROL (present interval 1, non-tearing begin mode) → SET_SIZE → SET_STORAGE (pitch layout, pitch in 64-B units via SET_PLANAR_STORAGE(0)) → SET_PARAMS (format 0xe6 X8R8G8B8 / 0xcf B8G8R8A8) → SET_CONTEXT_DMA_ISO(0) + SET_OFFSET(0) (256-B units) → SET_POINT_IN(0,0)/SET_SIZE_IN/SET_SIZE_OUT (1:1 viewport) → SET_FMT_COEFFICIENT identity → SET_CSC11CONTROL identity + SET_CONTEXT_DMA_ILUT NULL → SET_COMPOSITION_CONTROL bypass → SET_CONTEXT_DMA_ACQ_SEMAPHORE / SET_CONTEXT_DMA_SEMAPHORE (release semaphore from the binding record; NULL handles only when no release is bound) → SET_INTERLOCK_FLAGS (Core bit) + SET_WINDOW_INTERLOCK_FLAGS (this window) → UPDATE (RELEASE_ELV, Win IMM disabled). **[A]**
- **Core packet (C67D), paired:** SET_WINDOW_INTERLOCK_FLAGS (`1 << window`) → Core UPDATE (RELEASE_ELV). Interlock masks are header-verified (clc67d.h/clc67e.h) and cross-checked by `audit_evo_constants.py`. **[A]**
- **Begin mode:** `PresentBeginMode::NonTearing` only. `Immediate` is encodable in the pure builder for header testing but the translator must reject it (fail-closed gate here, per M7 VsyncLocked-only ruling). **[A]**

**[A]** Seat translation inputs (from EVO_METHOD_STREAM.md §Repeated): active width/height from the committed mode; `surface_offset` by mapping the flip-chain `ProgramFlip.address` through its segment + registered scanout allocation to the ISO-context-relative offset; `pitch_bytes`/storage layout from the registered buffer; `IsoCtxDma` handle/range from the live channel binding; `WindowSemaphoreRelease` {dma, offset_dwords, value} from the binding record with the release value linked to real flip-fence bookkeeping — never invented. None of these binding records exist at the drain seat today (C3 registration is unlanded), which is one reason the seat below cannot reach encode, let alone push. **[A]**

## 2. Notifier/UPDATE interplay (S1b sampler + OQ-W1) [A]

**[A]** The proof that admits a retrace (`hardware_vblank_proven`) requires a valid core-channel UPDATE notifier snapshot (OQ-W1 pin, docs/OQ_W1_NOTIFIER_SNAPSHOT.md): 16-B record at `core_sync.start + record_index*16`, status bits 31:30 (2=FINISHED), sampled by the S1b seat and fed via `note_notifier_snapshot`. ProgramFlip outcomes are only produced downstream of that proof, so the C4 seat inherits notifier-gated inputs for free; the seat itself performs **no polling** (completion evidence stays the next hardware retrace + chain accounting, never a synchronous wait in DPC). The Pi-K2/OQ-W1 contract for flip-scoped counts: core UPDATE records count UPDATE completions (modeset + flip pairs share the sequencer); the seat does not consume notifier counts directly — `flip_chain_model` owns token accounting, `vblank_chain` owns proof. **[A]**

## 3. Gate/permit placement (deny-by-default) [A]

**[A]** The seat's first statement consults the single gate-6 predicate (`present_gate::consult_gate6(Gate6Stage::FlipChain)`, today hardwired `opt_in_present=false` → always Deny). Deny returns seat code 1 before any encode, any ready-flag write, or any channel touch. Allow (unreachable today) would proceed to encode-then-push; this landing returns code 2 (NotWired) from the Allow branch because the push executor seat (S2/ampere) does not exist yet — the branch stays structurally present so the dominance pin measures the real shape, but no operand in it can execute today. Permit-to-touch is never completion authority (M1): even an Allow only encodes; completion still requires the hardware-vblank proof path. **[A]**

## 4. Readiness-flag protocol (`program_flip_ready`, sole writer) [A]

**[A]** `vblank_chain::note_program_flip_ready` is `pub(crate)` with zero callers today. This seat becomes its only writer: called with `true` exactly once in code, inside the Allow branch after successful encode (unreachable in this landing). Clears already exist and are not modified: `clear_readiness` (invoked by `stop_vblank`, `tdr_reset`, `restart_after_tdr` entry paths) resets `program_flip_ready=false` together with registration/notifier state, so no stale ready can survive stop/TDR/restart (plan §9 durable invariant). The submit predicate (`program_flip_ready(state)` conjunct) therefore stays false end-to-end until a future approved enabling commit. **[A]**

## 5. Failure/rollback table [A]

| Failure | Seat behavior | State left behind |
|---|---|---|
| Gate deny (today, always) | Return 1; token NOT completed by seat | Chain sheds/supersedes per its own rules at next event/drain (A7); no ready set |
| Encode validation error (future Allow branch) | Return reject code; no push | Same as deny; ready stays false |
| Push NotWired (this landing, Allow branch) | Return 2; encode discarded | Same as deny |
| Stop/TDR during drain | Existing drains settle tokens exactly once (landed); `clear_readiness` clears flag | No flip completed by seat; no double-complete (chain exactly-once) |
| Restart after TDR | `restart_after_tdr` clears readiness at entry | Fresh chain must re-earn snapshot/registration/ready |

**[A]** Runtime rollback for a future enabled seat remains adapter-disable → BasicDisplay (proven recovery); code rollback is per-commit revert (seat is additive). **[A]**

## 6. IRQL per step [A]

**[A]** Consult: pure predicate, any IRQL (called under `state_lock` at DISPATCH in the drain). Encode (future Allow branch): pure dword computation, DISPATCH-safe, bounded (6 + 34 dwords), no allocation, no waits — stack frame dominated by `WindowFlipStream` (160 B) well under the 1024 B gate. Push (future, not in this landing): DEFERRED to the executor seat's contract; this module contains **zero** MMIO/channel writes by construction (grep pin). **[A]**

## 7. Klog budget plan (zero growth) [A]

**[A]** No new tags. Deny/not-wired evidence rides existing counters (`flip_programs`, `flip_refused` in `vblank_chain`, already emitted via HwVblank/FlipTokI/FlipTokR records, T-b tags). Seat-internal verdicts are return codes consumed by existing records; if a dedicated record proves necessary at enabling time it goes through the klog generator + budget check then. Budget delta of this landing: 0 new tags, 0 new record sites (return-code plumbing only). **[A]**

## 8. Per-stage approval text (for user review before any enabling) [A]

**[A]** "Enabling the ProgramFlip seat would, per DWM flip at most once per vblank: (a) write EVO Core/Window method-stream dwords (≤40 dwords) into the display channel push buffers via the gate-5 executor — registers touched are the channel PUT/GET doorbells only, no direct MMIO register pokes from the DDI path; (b) set `program_flip_ready` so subsequent flips may be programmed. No other hardware state changes. Reversibility: disable the adapter (BasicDisplay takes over, proven recovery) or revert the enabling commit; in-flight tokens drain exactly-once via the existing TDR/stop drains. Abort path: any hang/TDR/bugcheck → adapter disable + snapshot reinstall. Expected klog evidence on success: HwVblank accepted records, FlipTokIssued/FlipTokRetired pairing per token, zero KdFlipFl refusals. This landing enables none of that: the seat is present, deny-by-default, and unreachable." **[A]**

## 9. Pins and mutation proofs (acceptance) [A]

**[A]** (i) Dominance needle: every write-capable call in `flip_program.rs` sits inside the Allow branch textually after the consult (source-needle test; mutation: hoisting encode above consult fails it). (ii) Default-deny needle: `opt_in_present: false` unchanged in present_gate (mutation: flipping to true fails the seat's unreachable proof — actually the seat stays NotWired even then; needle asserts no `note_program_flip_ready(true)` call site exists outside the Allow branch). (iii) Sole-writer needle: exactly one `note_program_flip_ready(true)` in kernel-wddm/src, inside flip_program.rs. (iv) Clear-on-stop/tdr/restart: existing `clear_readiness` call sites pinned (already landed; seat adds no new setter). (v) Gate-isolation audit stays PASS/new=0 (its scope is the ampere EVO path; plan §7 retraction noted — DDI-seat dominance is proven by these needles + `gate5_review` stageb pins, not by extending that audit). (vi) Offline oracle: kernel `#[cfg(test)]` encode test driving `encode_program_flip` against `build_window_flip_stream` golden parity (compile-checked here, executed at the Windows gate — evidence class [A]+pins until then, per plan §9 follow-up). **[A]**

## 10. Open questions (never guessed) [A]

**[A]** OQ-C4 arm-time address source (firmware latch vs allocation-descriptor VA) — unchanged, blocks nothing here since the seat cannot encode without a binding record anyway. OQ-P1 push executor API/seat (S2/ampere, KMD-lead). OQ-W1: Windows KMD Core/Window UPDATE ordering + INTERLOCK_WITH_WIN_IMM bit12 need (EVO_METHOD_STREAM open questions). Semaphore ownership/monotonicity + fence-to-release binding (caller/runtime responsibility). Inherited window state quiesce (origin/planes/cursor) before first programmed flip. **[A]**

**[A]** Evidence: `[A]` static derivation from docs/EVO_METHOD_STREAM.md, docs/STAGE_B_FLIP_WIRING_PLAN.md (§§4, 8–10), docs/OQ_W1_NOTIFIER_SNAPSHOT.md, docs/FLIP_CHAIN_MODEL.md and the landed `vblank_chain.rs`/`flip_chain_model.rs`/`evo_method_stream.rs` surfaces on `7c42b7d`. No VM/hardware claim. **[A]**
