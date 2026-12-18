# nvdriver-windows: agent rules

> [!IMPORTANT]
> **STRICT CLEAN-ROOM RULE (Zero Proprietary NVIDIA Code):** Agents must NEVER read, inspect, reference, decompile, or copy from proprietary NVIDIA code, proprietary SDK headers, closed-source binaries (`.sys`/`.dll`/`.exe`/`.bin`/`.fw`), `~/nvdriver-ref/stock-windows/`, `~/nvdriver-ref/ghidra-*`, `~/nvdriver-ref/vbios/`, `C:\Users\Eric\nvdriver-ref\`, or disassembled/decompiled output (`FUN_*`, `LAB_*`, `__int64`). Use ONLY open-source `open-gpu-kernel-modules` (MIT/GPLv2), clearly open-licensed NVIDIA documentation/code (e.g. NVIDIA's openly licensed public doc releases), `linux-nouveau`, `nvdriver`, public industry specifications, public Microsoft WDK / Windows Learn docs, and existing clean-room files in this repository. Merely public or free-to-read NVIDIA material (e.g. `docs.nvidia.com` SDK pages) is NOT allowed unless an explicit open-source license is stated; public availability alone is insufficient, and unstated or ambiguous NVIDIA licensing remains forbidden. All other permitted sources above (public Microsoft WDK / Windows Learn docs, public industry specifications, `open-gpu-kernel-modules`, `linux-nouveau`, `nvdriver`, and existing clean-room repo files) are unchanged.
>
> **Citation and provenance:** For any fact derived from a clearly open-licensed NVIDIA doc or code portion, cite the exact file or URL and the applicable license in code comments, docs, and commit messages. For provenance JSONs under `abi/`, record the license in an existing provenance field only when the current schema has one that permits it; otherwise cite file/URL and license in the adjacent docs or commit message. No schema changes.

These rules apply to every agent and subagent working in this directory. Put them in every subagent brief that could touch hardware, the original NVIDIA Windows driver, or driver logic. They mirror [`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver) so `nvdriver` contributors can move seamlessly between Linux and Windows driver development.

## Repository Layout Map (Aligned 1:1 with `nvdriver`)

- `src/common/abi/` (`nv-win-abi`) — `#![no_std]`, `#![forbid(unsafe_code)]` wire/WDDM/D3DKMTEscape ABI codecs and exact `size_of`/`offset_of` layout tests.
- `src/nvidia/` (`nv-win-core`) — `#![no_std]`, `#![forbid(unsafe_code)]` OS-agnostic GPU hardware, architecture, GSP-RM, and RM escape core aligned with `nvdriver`'s `nv-rs-core`.
- `kernel-wddm/` (`nvdriver_wddm.sys`) — **100% pure `#![no_std]` Rust** Windows WDDM kernel-mode miniport driver (Windows counterpart to `nvdriver/kernel-open/`, with zero C/C++ driver code).
- `abi/` — Clean-room provenance JSONs and verified ABI specifications (`abi/hardware/`, `abi/wddm/`).
- `analysis/` — REA reverse-engineering notes (`analysis/closed-driver-621/`, `analysis/closed-driver-582/`). Zero proprietary binaries or firmware blobs.
- `captures/` — Golden stock captures (`captures/golden/`).
- `docs/` — Architecture, Windows WDK/kernel compatibility, bring-up, testing, and parity/unlock tracking.
- `packaging/` — Clean-room Windows INF and signing templates (`packaging/inf/nvdriver_wddm.inf`).
- `reports/` — Milestone, incident, and audit reports.
- `tests/` — PE kernel-module hygiene gate tests (`tests/kernel-module-gate/`).
- `tools/` — Build, PE hygiene verification, test-signing, and one-command validation (`tools/validate_all.ps1`, `tools/build_sys.ps1`, `tools/check_kernel_module.py`).

## Docs pointer map

- `docs/WINDOWS_WDDM_ARCHITECTURE.md` — WDDM KMD/UMD boundary and `nvdriver` core reuse plan.
- `docs/WDK_COMPAT.md` & `docs/KERNEL_COMPAT.md` — Windows 10/11 WDDM 2.x–3.3, `displib`/`\Device\DxgKrnl`, WDK compatibility rules, and IRQL constraints (read before adding OS-version checks or kernel DDI bindings).
- `docs/PARITY_AND_UNLOCKS.md` — target architecture coverage, Windows verification status, and unlocked hardware capabilities (read before claiming any parity).
- `docs/GPU_BRINGUP_GUIDE.md` — disposable VFIO Windows VM testing, WinDbg/KDNET kernel debugging, and hardware safety procedures.
- [docs/WINDOWS_HOST_RESUME_GUIDE.md](docs/WINDOWS_HOST_RESUME_GUIDE.md) — resuming the project on a Windows PC: verified prerequisites (rustup/WDK/LLVM/`cargo-wdk` status), `tools/validate_all.ps1` gate, VFIO→Windows-host mapping (Hyper-V DDA OPEN/unproven, Linux-only scripts), safety rules, and copy checklist from the handoff folder. Static guide `[A]`, not GPU/VM-verified.
- [docs/DISPLAY_READBACK_REA.md](docs/DISPLAY_READBACK_REA.md) — GA104 read-only RM/SOR/DP head-state REA and 12-field klog evidence set.
- [docs/EVO_CONSTANTS_AUDIT.md](docs/EVO_CONSTANTS_AUDIT.md) — mechanical EVO constant cross-check against open headers.
- [docs/GENERATED_DOCS_REFRESH.md](docs/GENERATED_DOCS_REFRESH.md) — generator-only refresh log for regenerated audit docs.
- [docs/HOST_SAFETY_PREFLIGHT.md](docs/HOST_SAFETY_PREFLIGHT.md) — read-only host-safety preflight (abrupt-boot detection, opt-in flag, AER/link/IOMMU state) required before any passthrough VM launch.
- [docs/INF_PCI_COVERAGE.md](docs/INF_PCI_COVERAGE.md) — INF PCI-ID coverage from core IDs and tracked template.
- [docs/ORCHESTRATION_PLAN.md](docs/ORCHESTRATION_PLAN.md) — central orchestration control plane, thread roster, and fixed owners.
- [docs/UMD_SLOT_AUDIT.md](docs/UMD_SLOT_AUDIT.md) — UMD slot-table baseline audit against the D3D11 contract.
- [docs/UMD_STATE_TRACKER.md](docs/UMD_STATE_TRACKER.md) — host-only UMD state-object validator and slot tracker.
- [docs/UMD_SURFACE_OPS.md](docs/UMD_SURFACE_OPS.md) — host-testable CPU surface copy/rect ops with no GPU touch.
- [docs/UMD_CMDSTREAM.md](docs/UMD_CMDSTREAM.md) — versioned UMD command-record (NVCS v1) encoding; host-tested, not GPU-verified.
- [docs/UMD_DXBC.md](docs/UMD_DXBC.md) — DXBC container and shader-model 4/5 token decoder plus a bounded vs_4_0/ps_4_0 interpreter. Host-tested, not GPU-verified.
- [docs/EDID_PARSER.md](docs/EDID_PARSER.md) — VESA 1.4 + CTA-861 EDID parser and bounded mode list.
- [docs/EDID_DESCRIPTOR_MODELIST_DESIGN.md](docs/EDID_DESCRIPTOR_MODELIST_DESIGN.md) — multi-block/CTA EDID toward QueryDeviceDescriptor + RecommendMonitorModes: WDK offset/status contract, measured single-block state, pure-model extent/multi-CTA design and 64-cap rule. Design only `[A]`, not GPU-verified.
- [docs/DISPLAY_WIRING.md](docs/DISPLAY_WIRING.md) — Phase A display wiring map (WI-0..WI-11 store slices, commits C1–C15): per-WI files/seats, fail-closed store invariants, caps-neutral evidence `[A][V]` and OPEN-question/interpretation register. Store-only `[A][V]`, not GPU/VM-verified.
- [docs/VIDPN_MODEL.md](docs/VIDPN_MODEL.md) — pure VidPN decision model and five stub-fix rules.
- [docs/PRESENT_MODEL.md](docs/PRESENT_MODEL.md) — pure present/flip/VSYNC decision model and blink rules.
- [docs/FLIP_CHAIN_MODEL.md](docs/FLIP_CHAIN_MODEL.md) — pure gate-6 flip-chain lifecycle: hardware-vblank-only token completion (R1), in-order exactly-once retirement, TDR/stop drains.
- [docs/FLIP_CHAIN_ADVERSARIAL_REVIEW.md](docs/FLIP_CHAIN_ADVERSARIAL_REVIEW.md) — hand-written gate-6 flip-chain adversarial review (G5-7): A1–A9 counterexample verdicts against reviewed tips; A4 raw `on_vblank` partial pending G5-5 token-only facade.
- [docs/C4_PROGRAMFLIP_SEAT.md](docs/C4_PROGRAMFLIP_SEAT.md) — C4 flip-program seat contract (consult dominance, encode-in-Allow below consult, verdict mapping); prep-only, enabling landing tracked in plan s11.
- [docs/MODE_CHANGE_FLUSH_DESIGN.md](docs/MODE_CHANGE_FLUSH_DESIGN.md) — F-A7 CommitVidPn flush/confirm seat design (flush-before-arm, confirm-last, fail-closed pending) and decision table.
- [docs/OQ_W1_STALE_NOTIFIER_PROOF.md](docs/OQ_W1_STALE_NOTIFIER_PROOF.md) — OQ-W1 stale `Finished` notifier evaluation and core tightening: open-source record semantics (incl. UNVERIFIED `PRESENT_COUNT` production), chain-level flip-scoped count binding (`ChainError::StaleNotifier`), counterexample/steady-state tests, and the KMD seat spec. Host-tested, not GPU-verified.
- [docs/PROOF_READINESS_SEAM.md](docs/PROOF_READINESS_SEAM.md) — C4 seam: notifier binding epoch (snapshot/seqlock/ISR + in-flight ring check) and the host-testable `ProofReadiness` clear/ready state with KMD adoption calls. Host-tested, not GPU-verified.
- [docs/DP_LINK_MODEL.md](docs/DP_LINK_MODEL.md) — pure DP link-training, bandwidth, and HPD model.
- [docs/CHILD_MODEL.md](docs/CHILD_MODEL.md) — pure child/discovery decision model with hotplug rules.
- [docs/VIDMM_MODEL.md](docs/VIDMM_MODEL.md) — pure GA10x GMMU v2 page-table builder and WDDM VidMm paging model.
- [docs/VRAM_VASPACE_MODEL.md](docs/VRAM_VASPACE_MODEL.md) — pure VRAM/BAR1/GART segment planner and GPU VA-space allocator with GMMU/VidMm seams.
- [docs/SUBMIT_MODEL.md](docs/SUBMIT_MODEL.md) — pure Ampere GPFIFO submission, interrupt, TDR, and node-metadata model.
- [docs/HW_QUEUE_MODEL.md](docs/HW_QUEUE_MODEL.md) — pure WDDM 2.4+ hardware-queue and monitored-fence scheduling model.
- [docs/CHANNEL_ALLOC_MODEL.md](docs/CHANNEL_ALLOC_MODEL.md) — pure GA10x GSP-RM channel allocation, control, rollback, and submit_model seam.
- [docs/ENGINE_PUSH_MODEL.md](docs/ENGINE_PUSH_MODEL.md) — pure GA10x method-stream writer, Copy Engine paging emitter, minimal Compute/3D builders, and ring work-item seam.
- [docs/POWER_LIFECYCLE_MODEL.md](docs/POWER_LIFECYCLE_MODEL.md) — pure GPU+display power/sleep/stop/TDR lifecycle model.
- [docs/POWER_AER_MULTIGPU_SPEC.md](docs/POWER_AER_MULTIGPU_SPEC.md) — `DxgkDdiSetPowerState`/D-state, S3/S4/fast-startup, PCIe ASPM/L1, AER recovery limits (never bus-reset a shared GPU), and multi-adapter/mixed-vendor coexistence spec mapped onto the power model and the h4 wiring spec. Design only `[A]`, not GPU-verified.
- [docs/BAR_ENGINE_INIT_MODEL.md](docs/BAR_ENGINE_INIT_MODEL.md) — pure BAR master-enable, PTIMER, WPR/GFW boot-gate, and engine-reset ordering model.
- [docs/MPO_MODEL.md](docs/MPO_MODEL.md) — pure MPO3 plane validation, HDR/colorimetry, and VRR flip-plan model.
- [docs/HDMI_AUDIO_MODEL.md](docs/HDMI_AUDIO_MODEL.md) — pure HDMI/DP-audio InfoFrame, ELD, and AUX E-DDC model.
- [docs/CONTENT_PROTECTION_SPEC.md](docs/CONTENT_PROTECTION_SPEC.md) — content-protection spec [A]: OPM/HDCP must-not-claim rules, honest not-supported answers, caps rules, DisplayID skip contract, ELD `support_hdcp` rule; ranked offline steps and OPEN questions.
- [docs/MST_TOPOLOGY_MODEL.md](docs/MST_TOPOLOGY_MODEL.md) — pure MST sideband, VCPI, and routing model.
- [docs/COLOR_CURSOR_MODEL.md](docs/COLOR_CURSOR_MODEL.md) — pure display 1D LUT/CSC color pipeline and hardware cursor plane model.
- [docs/IRQ_DEMUX_MODEL.md](docs/IRQ_DEMUX_MODEL.md) — pure GPU interrupt/MSI-X demux, ISR-to-DPC ring, and ControlInterrupt ack model.
- [docs/DMA_SG_IOMMU_MODEL.md](docs/DMA_SG_IOMMU_MODEL.md) — pure PCIe/IOMMU MDL scatter-gather DMA translation and contiguous page-coalescing model.
- [docs/DMA_IOMMU_WIRING_SPEC.md](docs/DMA_IOMMU_WIRING_SPEC.md) — design-only KMD wiring spec mapping the pure SG/IOMMU model to DXGK allocation/MDL lifetime, DMA-remapping and Kernel DMA Protection effects, the complete DmaAllocation inventory with stop/TDR lifetimes, and the ranked safe wiring order. [A]
- [docs/PANEL_EDP_PSR_MODEL.md](docs/PANEL_EDP_PSR_MODEL.md) — pure eDP panel power, PSR, and backlight policy model.
- [docs/SIM_GPU_MODEL.md](docs/SIM_GPU_MODEL.md) — pure deterministic offline fake-GPU / fake-GSP execution oracle (`SimGpuPlatform`).
- [docs/PRE_GSP_EXEC_MODEL.md](docs/PRE_GSP_EXEC_MODEL.md) — pure Pre-GSP Maxwell..Turing channel, MMU, RAMFC, runlist, and unlock bring-up model.
- [docs/VIDEO_ENGINE_MODEL.md](docs/VIDEO_ENGINE_MODEL.md) — pure NVENC/NVDEC/OFA capability matrix, session allocator, and unlock-parity model.
- [docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md](docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md) — how NVDEC/NVENC/OFA would be exposed on Windows (D3D11/DXVA2, D3D12 video, MF, KMD escapes, node enumeration), honest-caps rules, per-arch matrix, ranked steps. Design only `[A]`, not GPU-verified.
- [docs/NVML_POLICY_MODEL.md](docs/NVML_POLICY_MODEL.md) — pure NVML/nvidia-smi policy, P-state, power/thermal limits, and ECC reporting model.
- [docs/FUZZ_SUITE.md](docs/FUZZ_SUITE.md) — deterministic decoder/model fuzz suites (`tools/run_fuzz_suite.sh`).
- [docs/TASKMGR_GPU_TELEMETRY.md](docs/TASKMGR_GPU_TELEMETRY.md) — Task Manager GPU telemetry sources, WDDM contracts, and current KMD gaps.
- [docs/WDDM_ARG_LAYOUTS.md](docs/WDDM_ARG_LAYOUTS.md) — public-documentation DXGKARG layout mirrors (`nv-win-abi` `wddm_args`) and open-layout list.
- [docs/RM_DISPLAY_CTRL.md](docs/RM_DISPLAY_CTRL.md) — RM display-control wire codecs and DP training planner.
- [docs/UMD_KMD_SUBMIT_ABI.md](docs/UMD_KMD_SUBMIT_ABI.md) — versioned UMD<->KMD private submit contract (NVDU/NVSA/NVSB/NVSC envelopes) with fail-closed KMD validator. Host-tested, not GPU-verified.
- [docs/KERNEL_WDDM_HOST_CHECK.md](docs/KERNEL_WDDM_HOST_CHECK.md) — host type-check gate for `kernel-wddm` (known-unwinding-only pass rule; scorecard check #25).
- [docs/WIRING_ROADMAP.md](docs/WIRING_ROADMAP.md) — ranked pure-model wiring roadmap (gate-5 scanout / telemetry / first rendering) with owners, prerequisites, risks, and offline proofs.
- [docs/IRQL_AUDIT.md](docs/IRQL_AUDIT.md) — generated IRQL documentation audit for `kernel-wddm/src/**` handlers/callbacks vs `tools/irql_baseline.json` (baseline may only shrink).
- [docs/KERNEL_STACK_FRAMES.md](docs/KERNEL_STACK_FRAMES.md) — generated heuristic kernel stack-frame audit (`tools/audit_kernel_stack_frames.py`) vs `tools/stack_frame_baseline.json` (baseline may only shrink; WARN >768 B, FAIL class >1024 B).
- [docs/UNSAFE_SAFETY_AUDIT.md](docs/UNSAFE_SAFETY_AUDIT.md) — generated unsafe-site SAFETY coverage audit for `kernel-wddm/src/**` (`tools/audit_unsafe_safety.py`, baseline `tools/unsafe_safety_baseline.json`); regenerate, never hand-edit.
- [docs/TEST_COVERAGE_MATRIX.md](docs/TEST_COVERAGE_MATRIX.md) — generated per-module test-coverage matrix for `nv-win-core`/`nv-win-abi` (`tools/audit_test_coverage_matrix.py`, baseline `tools/test_coverage_baseline.json`); regenerate, never hand-edit.
- [docs/KLOG_BUDGET.md](docs/KLOG_BUDGET.md) — generated klog pressure audit (`tools/audit_klog_budget.py`) over `kernel-wddm/src/**` record sites vs `tools/klog_budget_baseline.json` (baseline may only shrink).
- [docs/ETW_BUGCHECK_DIAG_SPEC.md](docs/ETW_BUGCHECK_DIAG_SPEC.md) — ETW/TraceLogging/WPP vs klog ring diagnostics and bugcheck secondary-dump spec from public MS Learn only; ranked P0–P5 migration keeping klog for VM runs. Design only `[A]`, no code.
- [docs/BLOCKING_CALLS_AUDIT.md](docs/BLOCKING_CALLS_AUDIT.md) — generated static blocking-behavior audit (`tools/audit_blocking_calls.py`) of KMD DDI paths vs `tools/blocking_baseline.json` (baseline may only shrink); feeds the explorer/DWM hang investigation.
- [docs/FIRST_WORKLOAD_MODEL.md](docs/FIRST_WORKLOAD_MODEL.md) — end-to-end first-workload scenario on the SimGpuPlatform oracle, pre-GSP/GSP-arch variants, per-arch matrix, v1/v3 MMU, and arch engine classes.
- [docs/FIRST_MODESET_MODEL.md](docs/FIRST_MODESET_MODEL.md) — pure gate-5 first-modeset rehearsal (displayId 0x800, 1080p60, scripted DPCD sink, hw_gate deny-by-default trace).
- [docs/FIRST_VM_RUN_PROPOSAL.md](docs/FIRST_VM_RUN_PROPOSAL.md) — consolidated read-only first-VM-run proposal (PROPOSED, not approved; flip-fix deploy gate and preconditions).
- [docs/DWM_SESSION_MODEL.md](docs/DWM_SESSION_MODEL.md) — DWM session hang audit: kernel notification truth table, first-stall simulation, ranked minimal fixes.
- [docs/HANG_FIX_QUEUE.md](docs/HANG_FIX_QUEUE.md) — deduped ranked queue consolidating the eight explorer/DWM hang audits (DWM session, SetVis loop, UMD hang, caps handshake, present hang, activation failure, DDI stub triage, blocking calls) with main/branch/open status at `53cb4966`, exact klog discriminators, retiring `VM_RUN_OBSERVATIONS.md` rows, marked contradictions, and coverage gaps. Static consolidation `[A]`, no VM/hardware claim.
- [docs/SETVIS_LOOP_ANALYSIS.md](docs/SETVIS_LOOP_ANALYSIS.md) — guest SetVidPnSourceVisibility(FALSE) retry-loop diagnosis: ranked causes, contract citations, and the one-run klog counters (SetVisC/D/E/I, QcsC, KdAddrGt/KdCommitR/KdUpdPath) that discriminate them.
- [docs/UMD_HANG_AUDIT.md](docs/UMD_HANG_AUDIT.md) — UMD/INF-side explorer AppHang audit: GetScanLine nested-spinlock deadlock fix, PresentToHwQueue stub, deployment fragility, no-UMD INF recommendation.
- [docs/CAPS_HANDSHAKE_AUDIT.md](docs/CAPS_HANDSHAKE_AUDIT.md) — caps-handshake audit of the explorer/DWM hang (KMD vs UMD caps, ranked hypotheses, minimal-honest caps proposal, kernel plan). Host-tested UMD fix included, not GPU-verified.
- [docs/PRESENT_HANG_AUDIT.md](docs/PRESENT_HANG_AUDIT.md) — explorer AppHang audit: fake-vsync/flip-completion findings and the hardware-sourced vblank notify chain.
- [docs/DDI_STUB_TRIAGE.md](docs/DDI_STUB_TRIAGE.md) — ranked triage of all non-implemented WDDM DDI handlers by reachability x harm, with the honest-return fixes applied for the top five.
- [docs/SYNTHETIC_EVENTS_AUDIT.md](docs/SYNTHETIC_EVENTS_AUDIT.md) — generated no-synthetic-hardware-events audit (`tools/audit_synthetic_events.py`) over `kernel-wddm/src/**` notify sites vs `tools/synthetic_events_baseline.json` (shrink-only); only the display-only DDI software vsync is allowlisted.
- [docs/GATE_ISOLATION_AUDIT.md](docs/GATE_ISOLATION_AUDIT.md) — generated gate-4a isolation proof (`tools/audit_gate_isolation.py`) over `ampere_evo_gates` dominance and future 4a-selector reachability vs `tools/gate_isolation_baseline.json` (shrink-only).
- [docs/EVO_METHOD_STREAM.md](docs/EVO_METHOD_STREAM.md) — GA104 first-modeset EVO core/window method-stream builder derived from open headers, with open questions listed (never guessed). Host-tested, not GPU-verified.
- [docs/GATE5_RM_SEQUENCE.md](docs/GATE5_RM_SEQUENCE.md) — pure gate-5 RM control sequence around the first modeset (SOR assignment, DP power, supervisors): READ-ONLY vs MUTATING per step, gate placement, rollback.
- [docs/MODESET_MATRIX_MODEL.md](docs/MODESET_MATRIX_MODEL.md) — pure gate-6c mode-change matrix: EDID mode feasibility on HBR2/HBR3 links, DP stream params, EVO raster derivation, trained-link transition (reuse vs retrain) with rollback.
- [docs/DSC_MODEL.md](docs/DSC_MODEL.md) — pure DSC feasibility planner (bits/slice chunk math, mandatory DP1.4 FEC capacity, fail-closed caps/format checks; no PPS programming). Offline `[A]`/`[V]`, not GPU-verified.
- [docs/SCALER_MODEL.md](docs/SCALER_MODEL.md) — pure integer/aspect/centered/stretched viewport geometry model (no EVO register constants or caller). Offline `[A]`/`[V]`, not GPU-verified.
- [docs/EVIDENCE_TAG_SWEEP.md](docs/EVIDENCE_TAG_SWEEP.md) — hand-written evidence-tag sweep: `docs/`/`reports/` lines with verification words but no tag, category C over-claim candidates with suggested tags, and the `[H]`-on-VFIO-VM census with `[VM]` corrections (no edits to audited docs; feeds the Orch-Helper-2 ledger).
- [docs/PARITY_SUITE_TIMING.md](docs/PARITY_SUITE_TIMING.md) — dated parity-suite timing snapshot on a loaded host (634 tests / 1139 s, slowest-15, the non-hermetic dashboard case, and ranked levers: cascade gating, git-log batching, in-module report caching, runner cap).
- [docs/DISPLAY_TEST_COVERAGE_AUDIT.md](docs/DISPLAY_TEST_COVERAGE_AUDIT.md) — generated unit-test coverage audit of pure display models (`tools/audit_display_test_coverage.py`, baseline `tools/display_test_coverage_baseline.json`, shrink-only); regenerate, never hand-edit.
- [docs/PCI_BUS_TOUCH_AUDIT.md](docs/PCI_BUS_TOUCH_AUDIT.md) — generated outside-our-device PCI/bus touch audit (`tools/audit_pci_bus_touch.py`, baseline `tools/pci_bus_touch_baseline.json`, shrink-only); regenerate, never hand-edit.
- [docs/DEBUG_BREAK_AUDIT.md](docs/DEBUG_BREAK_AUDIT.md) — generated debug-break & halt-hazard audit (`tools/audit_debug_break_sites.py`, baseline `tools/debug_break_baseline.json`, shrink-only); regenerate, never hand-edit.
- [docs/DMA_ALLOCATION_AUDIT.md](docs/DMA_ALLOCATION_AUDIT.md) — generated raw-Mm DMA allocation / `DmaAllocation::alloc_*` inventory audit (`tools/audit_dma_allocation.py`, baseline `tools/dma_allocation_baseline.json`, shrink-only; scorecard check #38); regenerate, never hand-edit.
- [docs/GATE5_READINESS_REVIEW.md](docs/GATE5_READINESS_REVIEW.md) — adversarial gate-5 readiness review against open sources: ranked mismatches and go/no-go checklist for gates 4a and 5.
- [docs/GATE_ACCEPTANCE_AUDIT.md](docs/GATE_ACCEPTANCE_AUDIT.md) — hand-written gate 1–6 acceptance audit: per-gate criteria and evidence, overstatement register, ranked blockers, and the 5a RM-only go/no-go checklist.
- [docs/GATE_LEDGER.md](docs/GATE_LEDGER.md) — generated gate parity/acceptance ledger (`tools/audit_gate_ledger.py`, baseline `tools/gate_ledger_baseline.json`, shrink-only; scorecard check #37): GATE_STATUS/GATE_ACCEPTANCE claims vs HANDOFF `[VM]`/`[H]` tags — PASS-without-evidence, `[H]`-on-VM-run, "on hardware" without `[H]`; regenerate, never hand-edit.
- [docs/GATE6_EVIDENCE_PACKET.md](docs/GATE6_EVIDENCE_PACKET.md) — hand-written gate-6e evidence-packet spec (H2-4): required artifacts per stage 6a–6d with evidence tags and non-substitutes; validated fail-closed by `tools/audit_gate6_packet.py` (reuses G5-8 decoder), enforced by the gate ledger's `packet:PASS` hook.
- [docs/GATE6_INTEGRATION_REVIEW.md](docs/GATE6_INTEGRATION_REVIEW.md) — hand-written gate-6 lane integration review: flip-chain ↔ vblank-chain ↔ EVO-stream interface compatibility, timestamp/token/fence collisions, and ranked mismatches with owners (Orch-Helper-2; rerun when lanes land).
- [docs/VM_RUN_PROTOCOL.md](docs/VM_RUN_PROTOCOL.md) — VM run protocol with the read-only `wait_and_collect` poller and hang-evidence collector (host side, no guest restart).
- [docs/VM_RUN_OBSERVATIONS.md](docs/VM_RUN_OBSERVATIONS.md) — consolidated VM-run observation list `[A]`: every promised runtime observation scored from one klog capture (hand-written; items become evidence only when recorded).
- [docs/GATE5_ROLLBACK.md](docs/GATE5_ROLLBACK.md) — pure gate-5 rollback safety-net model: undo order with bounded budgets, failure-at-every-step property tests, write-ahead klog journal design, BasicDisplay recovery runbook. Host-tested, not hardware-verified.
- [docs/EVO_CHANNEL_MODEL.md](docs/EVO_CHANNEL_MODEL.md) — GA10x EVO core/window channel allocation, ctxdma and notifier model derived from open headers, with rollback and kernel divergences. Host-tested, not GPU-verified.
- [docs/GATE1_RM_CONTROL_AUDIT.md](docs/GATE1_RM_CONTROL_AUDIT.md) — gate-1 (read-only) RM-control audit (`tools/audit_gate1_rm_controls.py`): every control reachable at gate 1 with open-header citation and READ-ONLY/MUTATING verdict; mutating controls stay behind gate 2+.
- [docs/STOP_DEVICE_LATENCY.md](docs/STOP_DEVICE_LATENCY.md) — `DxgkDdiStopDevice`/RemoveDevice blocking-step census, ranked suspects for the ~9 min slow restart, and the bounded `StopBudget` + `KdStopP` phase tracing added to the stop path.
- [docs/ACTIVATION_FAILURE_AUDIT.md](docs/ACTIVATION_FAILURE_AUDIT.md) — activation-time DDI audit (return vs WDK contract) ranking causes of explorer/DWM failure right after adapter activation (R1 no hardware vblank/flip completion … R9), with the two minimal fixes applied. Static audit, [VM]/[H] unverified.
- [docs/SCANOUT_KERNEL_WIRING_SPEC.md](docs/SCANOUT_KERNEL_WIRING_SPEC.md) — per-DDI KMD wiring spec for ScanoutSession incl. power/TDR/stop hook points. Design only, not GPU-verified.
- [docs/STAGE_B_FLIP_WIRING_PLAN.md](docs/STAGE_B_FLIP_WIRING_PLAN.md) — Stage B flip wiring plan: missing seats S1–S6, honest-failure interim, ranked commits/ETA. Design only `[A]`, not GPU-verified.
- [docs/OQ_W1_NOTIFIER_SNAPSHOT.md](docs/OQ_W1_NOTIFIER_SNAPSHOT.md) — OQ-W1 notifier snapshot pin: core UPDATE record layout/address/validity derived from public clc67d.h for the S1b seat. Design only `[A]`.
- [docs/NOTIFIER_BIND_EXECUTOR_DESIGN.md](docs/NOTIFIER_BIND_EXECUTOR_DESIGN.md) — Item 3 executor/sampler design: PASSIVE bind/rebind ordering (withdraw-first, clear-on-rebind), IRQ-tick sampler gate, kernel seat map, mutant table. Host-tested core model, not GPU-verified.
- [docs/G5_7_DESIGN_RULINGS.md](docs/G5_7_DESIGN_RULINGS.md) — G5-7 design rulings: PRESENT_COUNT proof binding (required secondary; OQ-W1), §11.4 pre-mapped sampler refresh (OQ-W1 CommitVidPn pre-C3 fallback), §11.5 IRQL split accepted, and the monotonic binding-generation follow-up with exact tests. Design only [A], not GPU-verified.
- [docs/EVO_CTXDMA_KERNEL_WIRING_SPEC.md](docs/EVO_CTXDMA_KERNEL_WIRING_SPEC.md) — gate-5b KMD wiring spec for display instance-memory carve, RAMHT/ctxdma producer route, handle map, counters, and teardown. Design only, not GPU-verified.
- [docs/NOP_KICK_KERNEL_WIRING_DESIGN.md](docs/NOP_KICK_KERNEL_WIRING_DESIGN.md) — gate-2→3 KMD wiring design: model→DDI map with file:line, ranked blockers, klog inventory, rollback. Design only, not GPU-verified.
- [docs/GATE5_KERNEL_WIRING_DESIGN.md](docs/GATE5_KERNEL_WIRING_DESIGN.md) — offline kernel wiring design for gate 5 (design only, NO-GO pending listed blockers: legacy gate-9 bypass, permit/audit integration, RM sequence/rollback mismatches, ctxdma/RAMHT, scanout backing, hardware vblank vector/latch).
- [docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md](docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md) — gate-5 permit persistence/Allow-path design: epoch check placement, persisted state, atomic-write ruling. Design only `[A]`, no code.
- [docs/NOP_KICK_MODEL.md](docs/NOP_KICK_MODEL.md) — pure gate-2→gate-3 NOP-kick handoff model: exit checklist, dense-fence kick plan, rollback. Host-tested, not GPU-verified.
- [docs/SCANOUT_BACKING_MODEL.md](docs/SCANOUT_BACKING_MODEL.md) — pure gate-5 scanout backing model: pinned VRAM + arch-GMMU video-aperture mapping with ScanoutSession residency. Host-tested, not GPU-verified.
- [docs/PRESENT_BLIT_MODEL.md](docs/PRESENT_BLIT_MODEL.md) — pure gate-6 present-blit path model: WARP/desktop sysmem to VRAM scanout via BAR1 write-combine or CE DMA, dirty-rect coalescing, tiling math, fence-gated flip, fail-closed rollback. Host-tested, not GPU-verified.
- [docs/COMPUTE_ONLY_AND_VIRT_SPEC.md](docs/COMPUTE_ONLY_AND_VIRT_SPEC.md) — MCDM compute-only (DXGK_DRIVERCAPS, prohibited/display DDIs, TCC-parity needs) and GPU-PV/DDA/VFIO virtualization spec: caps/DDI/INF tables vs repo at 53cb4966, safe-vs-unclaimed claim discipline, ranked offline steps, OPEN questions; every Learn URL cited. Design only `[A]`, not GPU-verified.
- [docs/HLK_AND_INSTALL_LIFECYCLE_SPEC.md](docs/HLK_AND_INSTALL_LIFECYCLE_SPEC.md) — HLK/WHCP graphics categories mapped to DDI status/honesty debt/rig needs, plus install/update/uninstall/rollback/PnP lifecycle spec (stop-and-release, post-display ownership, COPYFLG_IN_USE_RENAME, BasicDisplay fallback) with ranked offline proofs. Design only `[A]`, not HLK/VM-verified.
- [docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md](docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md) — DX12/WDDM 2.x kernel contract spec from public WDK docs (no CreateContextVirtual DDI; VA contexts via CreateContext+VirtualAddressing). Static `[A]`, not GPU-verified.
- [docs/UMD_VULKAN_CUDA_PLAN.md](docs/UMD_VULKAN_CUDA_PLAN.md) — UMD Vulkan/OpenGL/CUDA plan (loader ICD, D3DKMT seam, honest CUDA scope). Static `[A]`, not GPU-verified.
- [docs/RESIZABLE_BAR_SPEC.md](docs/RESIZABLE_BAR_SPEC.md) — Resizable BAR spec for GA10x/Ada/Blackwell (read-only detection, size-aware segment plan, no-resize ruling). Static `[A]`, not GPU-verified.
- [docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md](docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md) — MPO3/HDR/VRR kernel wiring spec (roadmap rank 28). Design `[A]`, not GPU-verified.
- [docs/INF_PACKAGING_REVIEW.md](docs/INF_PACKAGING_REVIEW.md) — INF packaging review vs public Microsoft requirements. Static `[A]`, not GPU-verified.
- [docs/TDR_RECOVERY_KERNEL_SPEC.md](docs/TDR_RECOVERY_KERNEL_SPEC.md) — WDDM TDR kernel spec: QueryEngineStatus/ResetEngine/ResetFromTimeout/RestartFromTimeout/CollectDbgInfo/PreemptCommand contracts vs current seats on main, pure-model decisions (present_gate note_tdr, submit/hw-queue TDR plans, flip-chain drain), exact drain order, GSP/FLR exclusion on GA104, post-mortem klog/WinDbg data, ranked wiring commits R1–R7. Design only [A], not GPU-verified.
- [docs/HVCI_VBS_COMPAT_SPEC.md](docs/HVCI_VBS_COMPAT_SPEC.md) — HVCI/VBS/Secure Boot/Kernel DMA Protection/CFG/CET requirements vs the Rust build and PE gate; ranked offline PE-gate additions (RWX sections, alignment, import functions), OPEN questions. Design only `[A]`, not GPU-verified.
- [docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md](docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md) — telemetry/NVML kernel wiring spec: QueryAdapterInfo perf data, Task Manager, escape diagnostics, ECC/clock/power policy (ranks 8/9). Design `[A]`, not GPU-verified.
- [docs/PROBE_TEARDOWN_AUDIT.md](docs/PROBE_TEARDOWN_AUDIT.md) — probe teardown audit: end-of-run paths, partial-init unwind, ranked hang risks in `kernel-wddm`. Static `[A]`, not GPU-verified.
- [docs/ESCAPE_SECURITY_REVIEW.md](docs/ESCAPE_SECURITY_REVIEW.md) — escape/user-reachable DDI security review (F1–F12) at `53cb4966`. Static `[A]`, not GPU-verified.
- [docs/OPEN_SOURCE_REFERENCES.md](docs/OPEN_SOURCE_REFERENCES.md) — open-source license table, ranked pull-in list, excluded material, and OPEN-item answer status (incl. probe-required six; companion papers/repos files under `docs/open-sources/`). Static `[A]`.
- [docs/GA104_PROBE_PACK_SPEC.md](docs/GA104_PROBE_PACK_SPEC.md) — minimal read-only GA104 probe pack design for seven OPEN items (PRESENT_COUNT, UPDATE ordering, arm-time address, RAMHT/ctxdma bind, ReBAR, PDISP-vs-leaf6, timer vector): exact reads, decision tables, B CLEAR + approval gating. Design only `[A]`, nothing runs.
- [docs/FRAME_PACING_WIRING.md](docs/FRAME_PACING_WIRING.md) — frame-pacing wiring record (P1–P8): offline `PacingSeat` shadow seats in `kernel-wddm/src/dxgk/kmdod/pacing.rs`, frozen caps, and hardware-vblank-only completion feed; never changes an `NTSTATUS`, caps field, or flip-chain decision. Static `[A]`, host tests `[V]` only, not GPU/VM-verified.
- [docs/S2_STEPS23_STAGE.md](docs/S2_STEPS23_STAGE.md) — S2 steps 2–3 real capability ops per-stage approval text: deny-default capability implementation and M1 teardown seat behind the `consult_gate6(StaticScanout)` deny; nothing enables any hardware operation and the enabling commit is separate. `[A]`.
- [docs/REFACTOR3_CORE_SPLIT_PLAN.md](docs/REFACTOR3_CORE_SPLIT_PLAN.md) — `nv-win-core`/`nv-win-abi` file-split plan behind facades. Plan `[A]`, not GPU-verified.
- [docs/SOURCE_PIN_REGISTRY.md](docs/SOURCE_PIN_REGISTRY.md) — shared source-pin logical source registry (`tools/source_pin_registry.tsv`) used by the refactor lanes. `[A]`.
- [docs/REFACTOR2_KMD_SPLIT_PLAN.md](docs/REFACTOR2_KMD_SPLIT_PLAN.md) — `kernel-wddm` non-`dxgk` split plan, invariance checker, and registry routing. Plan `[A]`, not GPU-verified.
- [docs/DXGK_SPLIT_PLAN.md](docs/DXGK_SPLIT_PLAN.md) — `dxgk.rs` portion split plan behind the facade. Plan `[A]`, not GPU-verified.
- [docs/REFACTOR4_UMD_TESTS_SPLIT_PLAN.md](docs/REFACTOR4_UMD_TESTS_SPLIT_PLAN.md) — UMD/CPL/oversized-test split plan and composition inventory. Plan `[A]`, not GPU-verified.

---

## 1. Exact-logic parity with stock NVIDIA drivers (7-step REA-first loop)

We are building a **100% pure-Rust (`#![no_std]`), clean-room** Windows WDDM driver (`nvdriver_wddm.sys`) that shares the OS-independent Rust hardware core with [`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver) and matches the **exact hardware and WDDM behavior** of stock NVIDIA Windows drivers (`621.47 WHQL` R620 WDDM on RTX 5090 `GB202`, `621.14` R620 TCC, `582.78` R580 WDDM, and `582.99` R580 TCC) across Maxwell through Blackwell and Rubin — not approximations, guesses, or placeholder stubs.

### Mandatory 7-step development loop (never "guess -> try -> watch it BSOD -> patch symptom")

1. **REA to map the architecture first:** Understand the subsystem's full call graph, WDDM DDI contract (`dxgkrnl.sys`), object ownership, IRQL boundaries, and lock hierarchy before writing any code (inspecting reference binaries stored outside this repo, e.g. `C:\Users\Eric\nvdriver-ref\`).
2. **REA the exact algorithm step-by-step for each function:** Decompile/disassemble the target hardware/RM/GSP-RM/WDDM sequence completely (struct layouts, field offsets, bitmasks, `NTSTATUS` / `NV_STATUS` error ordering, hardware register sequences). Cross-reference against `nvdriver/nvdriver`'s verified hardware core where shared.
3. **Implement the full algorithm faithfully in pure `#![no_std]` Rust and verify offline first:** Match the derived algorithm exactly — **zero C/C++ driver code** — and verify against `tools/validate_all.ps1` (host unit tests, layout proofs, Fake GSP / hardware-core oracles, `clippy -D warnings`, `.sys` build, and PE hygiene gate) before touching a Windows VM or real hardware.
4. **Record canonical actions on a real card + stock NVIDIA Windows driver:** Capture baseline `DxgkDdiEscape` / RM / WDDM / CUDA / graphics transcripts and output digests in a test environment.
5. **Replay those exact recorded actions against `nvdriver_wddm.sys`:** Run side-by-side inside disposable VFIO QEMU/KVM or Hyper-V DDA Windows VMs before any bare-metal run.
6. **For every failed or diverging scenario, REA what the stock driver does differently:** Fix the root algorithm/architecture, never a one-off symptom.
7. **Keep hardware testing isolated in disposable Windows VMs:** Always prefer VFIO passthrough Windows VMs with WinDbg over KDNET so a bugcheck (BSOD) or GPU hang costs a fast VM restart + crash dump analysis instead of a bare-metal host power cycle. Never silently rebind a GPU back to stock `nvlddmkm.sys` after an unclean crash without verifying hardware state.

### Rules for REA and verification

1. **Plan with REA before implementing.**
   - Before writing or changing any WDDM DDI handler (`DxgkDdi*`), `DxgkDdiEscape` / RM control, class constructor/destructor, VidMm/VidSch paging or scheduling path, VidPn display/modesetting path, MMU/page-table format, FIFO/runlist sequence, or Pre-GSP/GSP-RM firmware protocol, inspect the corresponding Windows WDK contract (`dxgkrnl.sys`) and stock driver behavior (`nvlddmkm.sys` / `nvdriver/nvdriver` REA notes) first.
   - Do **not** guess struct layouts, field offsets, bitfields, IRQL levels, `NTSTATUS`/`NV_STATUS` codes, error ordering, or hardware register sequences.
   - Treat any shared Ghidra / reverse-engineering project as **read-only**: never call project-mutating or destructive tools.
   - **Strict clean-room boundary:** Never copy proprietary NVIDIA binaries (`.exe`, `.sys`, `.dll`, `.bin`, `.fw`), firmware blobs, SDK headers, or decompiled code into this repository. Any required signed firmware (such as GSP firmware) is loaded from the user's own system at runtime.

2. **100% Pure Rust (`#![no_std]`) End-to-End.**
   - Do **not** introduce C/C++ driver code. Both the shared GPU hardware core (`src/nvidia`) and the Windows WDDM kernel miniport (`kernel-wddm` -> `nvdriver_wddm.sys`) must be written in `#![no_std]` Rust with `panic = "abort"`.
   - Keep `unsafe` confined strictly to thin WDK FFI, MMIO/DMA, and interrupt boundaries; keep hardware and driver logic safe and `#![forbid(unsafe_code)]` wherever possible (`src/common/abi` and `src/nvidia`).

3. **Verify exact logic after implementing.**
   - Cross-check every implemented handler, bit encoding, error status, IRQL requirement, and register write sequence directly against REA / WDK documentation and offline oracle tests.
   - Whenever a live VM or hardware probe diverges, bugchecks, or returns a non-zero `NTSTATUS`/`NV_STATUS`, capture the WinDbg stack/dump and inspect the failing path via REA before patching.
   - Keep evidence categories strictly separate in commits, PRs, notes, and reports:
     - `[T]` / `[O]` — observed stock NVIDIA Windows driver behavior
     - `[A]` / `[D]` / `[E]` — static analysis, disassembly, or offline emulation
     - `[V]` — offline unit / mock / oracle tests & PE hygiene gate
     - Disposable VFIO Windows VM execution
     - `[H]` — bare-metal physical silicon execution
   - Never claim physical-silicon or Windows-VM verification that was not actually run.

4. **Windows kernel-driver hygiene & validation gate.**
   - Every commit/PR must pass `powershell -NoProfile -ExecutionPolicy Bypass -File tools\validate_all.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `tools/check_inf_lint.py`, `tools/build_sys.ps1`, `tools/check_kernel_module.py`, and `tests/kernel-module-gate/test_pe_gate_cases.py`):
     - `#![no_std]` with `panic = "abort"`, PE32+ AMD64 (`0x8664`), `Subsystem = IMAGE_SUBSYSTEM_NATIVE (1)`
     - `DllCharacteristics` includes `DYNAMIC_BASE`, `HIGH_ENTROPY_VA`, `NX_COMPAT`, `FORCE_INTEGRITY`
     - Zero user-mode or CRT DLL imports (`kernel32.dll`, `msvcrt.dll`, `vcruntime*.dll`, `api-ms-win-crt*`, `ntdll.dll`)
     - Stack frames `<= 1,024` bytes per function (Windows kernel stacks are tiny — 24 KiB on x64)
     - Strict IRQL compliance: never allocate paged pool, acquire pageable locks (`FAST_MUTEX`/`ERESOURCE`), or touch pageable code/data at `>= DISPATCH_LEVEL` or `DIRQL`
     - No unintended x87/SIMD floating-point or AVX/FMA instructions in kernel paths (any necessary extended state must be guarded with `KeSaveExtendedProcessorState` / `KeRestoreExtendedProcessorState`)
     - Explicit DMA / MDL / MMIO lifetimes and full cleanup on every error and `DxgkDdiRemoveDevice` / `DriverUnload` path
     - No artificial NVIDIA software locks reintroduced (see `docs/PARITY_AND_UNLOCKS.md`)

---

## 2. Machine & Windows test safety rules

A kernel bug in a WDDM miniport causes an immediate Windows bugcheck (BSOD) or a wedged GPU that requires a full power cycle. Treat bare-metal hosts as high-risk.

### Never do these

- Never run `shutdown`, `Restart-Computer`, `reboot`, or force-restart a host machine yourself. Rebooting a host is always the user's decision.
- Never modify host Secure Boot, BitLocker, or `bcdedit` (`testsigning`, `debug`) on a bare-metal machine without explicit user confirmation for that specific change. Test-signing and kernel debugging belong inside disposable test VMs.
- Never force a PCI bus reset on a GPU shared with or bound to stock `nvlddmkm.sys` (or Linux `nvidia.ko` on a VFIO host). Many boards cannot recover without a cold power cycle.
- Never bypass Windows driver signing, HVCI, or OS security boundaries using undocumented hacks or exploits. Use Microsoft's documented test-signing mode inside a dedicated test VM (or properly signed builds).
- Never run a bare-metal hardware experiment whose failure mode could leave the GPU unrecoverable without first warning the user and getting explicit approval.

### Before any action that touches a GPU or loads `nvdriver_wddm.sys`

1. **Prefer a disposable VFIO Windows VM** (QEMU/KVM on Linux host or Hyper-V DDA) with KDNET WinDbg attached and automatic memory dump collection enabled.
2. **Verify the offline gate passes first** (`tools/validate_all.ps1`) on a clean tree before loading any `.sys` binary.
3. **Bound every test command with an explicit timeout** and treat a timeout, TDR hang (`VIDEO_TDR_FAILURE`), or bugcheck as a stop signal — inspect the WinDbg trace / minidump (`%SystemRoot%\Minidump` or `MEMORY.DMP`) before retrying.
4. **Update `HANDOFF.md` before each hardware run** so progress and exact commit SHAs are persisted on disk before any possible BSOD.

---

## 3. PR review and merge gate

- **Automated review approval is required before merging code changes.** Agents are only allowed to merge PRs containing code changes after an approved automated review on the latest head commit with no unresolved actionable findings.
- **Primary reviewer (CodeRabbit):** Wait for CodeRabbit to complete its review (never merge while CodeRabbit is `Review in progress`, unreviewed, or has unresolved actionable findings).
- **Rate-limit fallback (Greptile):** When CodeRabbit is `Review rate limited`, do not merge unreviewed — either wait for CodeRabbit quota to refill (`@coderabbitai review`) **or** trigger `@greptileai` and confirm a completed Greptile review on the latest head commit with all actionable findings resolved before merging.
