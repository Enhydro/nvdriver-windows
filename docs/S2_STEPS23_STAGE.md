# S2 steps 2-3 real capability ops — per-stage approval text `[A]`

**Status:** FLIP-3 landing. Deny-default capability implementation and
M1 teardown seat only; **nothing in this landing enables any hardware
operation**. `SessionStepIo` implementations sit behind the existing
`consult_gate6(StaticScanout)` deny (hardwired opt-in false, FLIP-6)
and the executor's exactly-4 failure-undo sites. No DDI/dispatch
caller reaches step 2+; the enabling commit is separate and requires
this text approved verbatim.

## 1. Exact stage-description text (for user review before any enabling) `[A]`

**[A]** "Enabling S2 steps 2-3 would, per scanout registration:
(a) install the display GMMU root page directory with
`NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY` (`0x801813`, 32-byte params:
`physAddress` u64@0, `numEntries` u32@8, `flags` u32@12 with aperture
bits 1:0 = VIDMEM, `hVASpace` u32@16, `chId` u32@20, `subDeviceId`
u32@24, `pasid` u32@28) issued only through the kernel RmLink
transport (epoch re-read + journal-before-issue); all channels must
be idle/unscheduled during the call; hardware touched: GSP-RM
control RPC and the GPU VA root page-directory binding (no direct
MMIO writes); (b) allocate an `NV01_CONTEXT_DMA` (`0x02`) object with
32-byte alloc params (`hSubDevice` u32@0, `flags` u32@4,
`hMemory` u32@8, `offset` u64@16 = 0, `limit` u64@24 = inclusive
tile end), surface flags `HASH_TABLE_DISABLE | PTE_KIND_PITCH`
(`0x2002_0000`), then bind it to the window channel with
`NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`, 4-byte params
`{hChannel}`); hardware touched: RM display-client object/hash and
ctxdma mapping through GSP-RM control/alloc RPCs; scanout fetch uses
the bound ISO ctxdma aperture plus `SET_OFFSET >> 8`, not GMMU
translation. Teardown frees the ctxdma bare via
`rpc_free_v03_00` (`NV_VGPU_MSG_FUNCTION_FREE` 10, 16-byte params
`hRoot@0, hObjectParent@4, hObjectOld@8, status@12`), never sends
`NV0002_CTRL_CMD_UNBIND_CONTEXTDMA` (`0x20103`), then leaf-only GMMU
unmap (`clear_gmmu_map`) and slot free, execute-then-apply at
PASSIVE_LEVEL only, never under `state_lock` or a spinlock. No other
hardware state changes. Reversibility: disable the adapter
(BasicDisplay takes over, proven recovery) or revert the enabling
commit; per-commit revert restores the deny-default tree. Abort
path: any hang/TDR/bugcheck → adapter disable + snapshot reinstall;
a failed teardown action is not applied and is re-emitted next call.
Expected klog evidence on success: existing `CommitVP` counters only
(`a` arm failures, `b` S2 unwinds, `c` S2 refusals, `d` mode-change
failures; no new tags); zero S2-refusal increments. This landing
enables none of that: the capability is present, deny-by-default,
and unreachable; root install and ctxdma alloc still refuse
fail-closed where prerequisites are open."

## 2. Exact write surfaces and contracts `[A]`

### 2.1 GMMU root install (step 2a)

| Item | Contract | Open-source citation |
|---|---|---|
| RM control ID | `NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY` = `0x801813` | OGKM-MIT `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080dma.h:762-826`; nouveau GPLv2 `drivers/gpu/drm/nouveau/nvkm/subdev/gsp/rm/r535/nvrm/vmm.h:96-107` |
| Params layout (32 B) | `physAddress` u64@0, `numEntries` u32@8, `flags` u32@12 (`APERTURE` 1:0 = VIDMEM 0), `hVASpace` u32@16, `chId` u32@20, `subDeviceId` u32@24, `pasid` u32@28 | same, and repo codec `src/nvidia/src/gpu/display/gmmu_root_install.rs:99-181` |
| Precondition | all channels idle/unscheduled during the call | OGKM-MIT `ctrl0080dma.h:762-826` |
| Surface touched | GSP-RM control RPC via session shm queue; display VA-space top-level page-directory binding | repo `kernel-wddm/src/gsp_session/ampere_s2_steps.rs`; plan §11.7 Item 2(b) |
| IRQL / lock | PASSIVE_LEVEL, serialized seat, not under `state_lock`/spinlock | plan §10.2/§11.5; `scanout_teardown_model` R12 |
| Reversibility | adapter disable → BasicDisplay recovery, or revert enabling commit | plan §8; C4 §8 pattern |
| Abort path | hang/TDR/bugcheck → adapter disable + snapshot reinstall | plan §8 |
| Current landing | `install_gmmu_root` validates PA then refuses `CapabilityRefused`; no RM control is issued. Kernel RmLink transport (Item 4) is not landed and raw `forward_rm_control_obj_live` was not authorized in the dispatch. | `ampere_s2_steps.rs`; OPEN item 1 below |

### 2.2 ISO ctxdma alloc/bind/free (step 3)

| Item | Contract | Open-source citation |
|---|---|---|
| Object class | `NV01_CONTEXT_DMA` = `0x02` | OGKM-MIT `src/common/sdk/nvidia/inc/class/cl0002.h:42` |
| Alloc params (32 B) | `hSubDevice` u32@0, `flags` u32@4, `hMemory` u32@8, `offset` u64@16, `limit` u64@24 | OGKM-MIT `src/common/sdk/nvidia/inc/nvos.h:1609-1619`; repo `evo_ctxdma_model::CtxDmaAllocParams` |
| Surface flags | `HASH_TABLE_DISABLE` (bit29) \| `PTE_KIND_PITCH` (bits17:16 = 2) = `0x2002_0000` | OGKM-MIT `nvos.h:338-344,376-378`; `src/nvidia-modeset/src/nvkms-rm.c:5948-5976` |
| Bind control | `NV0002_CTRL_CMD_BIND_CONTEXTDMA` = `0x20102`, 4 B `{hChannel}` | OGKM-MIT `src/common/sdk/nvidia/inc/ctrl/ctrl0002.h:147-153` |
| Unbind control | `NV0002_CTRL_CMD_UNBIND_CONTEXTDMA` = `0x20103` exists; open nvkms never sends it, so teardown is bare free | OGKM-MIT `ctrl0002.h:169`; OGKM-MIT `nvkms-ctxdma.c:156-181` |
| Free RPC | `NV_VGPU_MSG_FUNCTION_FREE` = 10, `rpc_free_v03_00` 16 B: `hRoot@0`, `hObjectParent@4`, `hObjectOld@8`, `status@12` | nouveau GPLv2 `.../r535/nvrm/alloc.h:22-36`, `.../r535/alloc.c:28-46` |
| Scanout aperture | ISO ctxdma range + `SET_OFFSET >> 8` (256-B units), not GMMU translation | OGKM-MIT `src/nvidia-modeset/src/nvkms-evo3.c:3735-3750`, `include/nvkms-utils.h:182-188` |
| Surface touched | GSP-RM alloc/control/free RPCs, RM display-client objects/hash/ctxdma map | `kernel-wddm/src/gsp_session/ampere_s2_steps.rs` |
| IRQL / lock | PASSIVE_LEVEL, serialized seat, not under `state_lock`/spinlock | plan §10.2/§11.5 |
| Reversibility | adapter disable → BasicDisplay; per-commit revert; teardown free ctxdma → leaf-only unmap → slot free | plan §8; `scanout_teardown_model` |
| Abort path | hang/TDR/bugcheck → adapter disable + snapshot reinstall | plan §8 |
| Current landing | validate-then-issue helpers present for alloc/bind/free over `ampere_rm_alloc_r570` / `ampere_rm_ctrl_r570` / `ampere_rm_free_r570` and the landed encoders. `alloc_surface_ctxdma` refuses `CapabilityRefused` because `h_memory` and ctxdma target handle are OPEN; bind/free are unreachable while alloc refuses and the StaticScanout consult denies. | `ampere_s2_steps.rs`; OPEN items below |

## 3. Evidence and OPEN items `[A]` / `[V]`

- `[V]` core host tests in `src/nvidia/src/gpu/display/scanout_register_model/tests.rs` cover both-arch plan/map/decode verify, refuse-before-write arena byte-identity, ctxdma zero-handle refusal, and failure-at-every-step exact-reverse unwind.
- `[A]` kernel pins (`tests/parity/test_s2_register_seat.py`, `src/nvidia/tests/gate5_review.rs`): per-function normalized pins, consult dominance, exactly-4 undo sites, no `register_buffer`/`note_buffer_resident` in step 2/3 slices.
- OPEN (unchanged; never guessed):
  1. Kernel RmLink transport readiness (roadmap Item 4); `forward_rm_control_obj_live` is not used.
  2. Root-install ownership/handle inputs (`hVASpace`, `chId`, `subDeviceId`) and complete ownership write-up; `gmmu_root_install` codec stays unissued.
  3. `h_memory` source for the step-1 planner tile and RM object/device-parent handle source for `NV01_CONTEXT_DMA` alloc.
  4. GSP-RM support for `NV0002_CTRL_CMD_BIND_CONTEXTDMA` `0x20102` is not found in open sources; nouveau GSP host-writes RAMHT/instmem instead (`.../r535/disp.c:1476-1497,150-155,1669-1670`, GPLv2). Producer-route choice remains the KMD lead's.
  5. F3 two-phase teardown execute/confirm split (execute-then-apply until it lands); F5 GMMU codec semantic validation; legacy `bind_vaspace_live` codec routing (§12 correction).
  6. Multi-slot persistent-builder glue ownership (FLIP-2 decision).

This document is the exact stage text referred to by the FLIP-3 brief;
landing it in the deny-default tree enables none of the operations
above.
