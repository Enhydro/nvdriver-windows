//! Tier-0 "minimal-honest caps" decision model for the full-WDDM miniport
//! (`docs/CAPS_HANDSHAKE_AUDIT.md`, section "Minimal-honest caps for a driver
//! that cannot yet scan out").
//!
//! Pure, heap-free, `#![no_std]`, `#![forbid(unsafe_code)]`; host-only, no KMD
//! wiring, no I/O, no MMIO, no heap. Evidence: `[A]` static cross-check of the
//! public WDK pages and repo documents named below; `[V]` host-only unit and
//! fuzz tests in this crate. Nothing here claims a `[VM]` or `[H]` run.
//!
//! Module layout:
//! - [`constants`] — WDK bit positions, enum values, and pinned baseline caps.
//! - [`types`] — proof inputs, caps structs, and refusal/obligation types.
//! - [`nodes`] — canonical node table plus proof-gated enumeration.
//! - [`plan`] — pure decision functions mapping proofs to the caps plan.
//! - `tests` — sibling host unit tests (`[V]`).
//!
//! Public WDK references (Microsoft Learn):
//! - `DXGK_DRIVERCAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps>
//! - `DXGK_FLIPCAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_flipcaps>
//! - `DXGK_VIDSCHCAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidschcaps>
//! - `DXGK_VIDMMCAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps>
//! - `DXGK_PRESENTATIONCAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentationcaps>
//! - `DXGK_GPUENGINETOPOLOGY`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_gpuenginetopology>
//! - `DXGK_NODEMETADATA`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata>
//! - `D3DKMDT_PREEMPTION_CAPS`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_d3dkmdt_preemption_caps>
//! - `D3DKMDT_GRAPHICS_PREEMPTION_GRANULARITY`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-_d3dkmdt_graphics_preemption_granularity>
//! - `D3DKMDT_COMPUTE_PREEMPTION_GRANULARITY`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-_d3dkmdt_compute_preemption_granularity>
//! - `DXGKDDI_PRESENTTOHWQUEUE` / `DXGKDDI_CREATEHWQUEUE` /
//!   `DXGKDDI_SUBMITCOMMANDTOHWQUEUE`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_presenttohwqueue>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_createhwqueue>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_submitcommandtohwqueue>
//!
//! Repo references:
//! - `docs/CAPS_HANDSHAKE_AUDIT.md` (minimal-honest caps plan; H2/H3/H4 waits)
//! - `docs/DISPLAY_SCANOUT_CONTRACT.md` §3 (flip/presentation cap contract)
//! - `docs/FLIP_COMPLETION_CONTRACT.md` §6/§7 (flip completion proof, M4/M5,
//!   #153 unknown why FlipCaps=0 fails start)
//! - `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §2.2/§6.1/§6.2/§7-R1
//! - `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md` §1.1/§2.2 (bit order and reserved bits)
//! - `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §3.2/§4 (zero overclaims, flip
//!   queue stays off)
//! - `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9 (node enumeration honesty)
//! - `docs/ACTIVATION_FAILURE_AUDIT.md` R6/R8 and `docs/HANG_FIX_QUEUE.md`
//!   Q1/Q7/Q29 (hardware queue present refusal, node-count reconciliation)
//! - `docs/HLK_AND_INSTALL_LIFECYCLE_SPEC.md` C5/C8/C9/S6 (caps-honesty pass)
//! - `src/nvidia/src/rmapi/mod.rs` (`fill_driver_caps_baseline`,
//!   `fill_node_metadata`, `fill_gpu_mmu_caps`)
//! - `src/nvidia/src/gpu/submit_model.rs` (`AMPERE_WDDM_NODES` table)
//!
//! The load-bearing constraint is repo-recorded `[VM]` run #153: zeroing
//! `FlipCaps` made dxgkrnl fail adapter start (`CM_PROB_FAILED_POST_START`),
//! so the honest set keeps `FlipCaps = 0x2` (`FlipOnVSyncMmIo`) and
//! `MaxQueuedFlipOnVSync = 1` while refusing every *additional* wait-inviting
//! capability whose completion path is not proven. Why `FlipCaps = 0` fails
//! start is UNVERIFIED from public docs (`docs/FLIP_COMPLETION_CONTRACT.md`
//! §7); keep the recorded constraint and do not invent a public-doc reason.

pub mod constants;
pub mod nodes;
pub mod plan;
pub mod types;

#[cfg(test)]
mod tests;
