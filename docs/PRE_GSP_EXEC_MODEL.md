# Pre-GSP Channel, MMU & Unlock Bring-Up Model (Maxwell..Turing Fallback)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`pre_gsp_exec_model.rs`](../src/nvidia/src/gpu/pre_gsp_exec_model.rs) (with [`pre_gsp_exec_model/tests.rs`](../src/nvidia/src/gpu/pre_gsp_exec_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free, zero-I/O Pre-GSP hardware bring-up planner and register/descriptor encoder covering Maxwell (`GM10x`/`GM200`), Pascal (`GP102`), Volta (`GV100`), and Turing (`TU102` Pre-GSP fallback). **[A]**

## Open Reference & Repo Provenance (`file:line`)

**[A]** Every MMIO register, `INST_MEM` PDB field, RAMFC word, runlist entry format, and unlock-parity check is derived from open kernel reference sources and verified repository modules:

- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgf100.c:342-363`, `vmmgm200.c:96-101`, `vmmgp100.c:583-591`, `vmmgv100.c:31-53` — `INST_MEM` PDB target/volatile bits at `0x200..0x208`, MMU Ver2 bit `10`, 64 KiB big-page bit `11`, fault-replay bits `4..5`, and Volta/Turing subcontext PDB replication (`0x2a0`). **[A]**
- `open-gpu-kernel-modules/src/common/inc/swref/published/volta/gv100/dev_ram.h:27-50` — `NV_RAMIN_ALLOC_SIZE` (`4096`), `NV_RAMIN_ENABLE_ATS` (`0x21c` bit `31`), `NV_RAMIN_PASID` (`19:0`), and `NV_RAMIN_SC_PAGE_DIR_BASE_*`. **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/gk104.c:40-119,422-462`, `gm107.c:46-50`, `gp100.c:33-37`, `gv100.c:35-88,182-200`, `tu102.c:35-60` — `NV_CCSR` channel bind/enable (`0x800000`/`0x800004`), `gk104` vs `gv100` RAMFC init sequences, 8-byte vs 16-byte runlist formats, `NV_PFIFO_ENG_RUNLIST_ALLOW` (`0x2630`), `NV_PFIFO_RUNLIST_BASE/SUBMIT` (`0x2270`/`0x2274`), and `NV_USERMODE` doorbell tokens (`chid` on Volta vs `(runlist_id << 16) | chid` on Turing). **[A]**
- Repo contracts [`chip_arch.rs`](../src/nvidia/src/gpu/chip_arch.rs) (`BootId`, `ArchFamily`, `MmuFormat`), [`pre_gsp/mod.rs`](../src/nvidia/src/gpu/pre_gsp/mod.rs) (`boot_pre_gsp_gpu`), [`ada_tensor_unlock.rs`](../src/nvidia/src/gpu/ada_tensor_unlock.rs) (`TURING_FEAT_PLM`, `TURING_SM_SPEED_SELECT_0/1`), [`mmu.rs`](../src/nvidia/src/mmu.rs), [`fifo.rs`](../src/nvidia/src/fifo.rs), and [`PARITY_AND_UNLOCKS.md`](PARITY_AND_UNLOCKS.md). **[A]**

## Model Components

- **`encode_inst_pdb_writes` (`[A]`):** Encodes `INST_MEM` PDB (`0x200..0x20c`), VA limit (`va_limit - 1`), and Volta/Turing ATS/PASID (`0x21c`) + subcontext 0 (`0x2a0`) writes, differentiating Maxwell MMU v1 from Pascal/Volta/Turing MMU v2. **[A]**
- **`encode_ramfc_init_writes` & `encode_runlist_entry` (`[A]`):** Validates alignments, VA limits, power-of-two GPFIFO sizes, and channel IDs (`< 4096`), emitting `gk104` (Maxwell/Pascal) or `gv100` (Volta/Turing) RAMFC words and 8-byte (`gm107`/`gp100`) vs 16-byte (`gv100`/`tu102`) runlist packets. **[A]**
- **`PreGspBringupPlan` & `PreGspUnlockParity` (`[A]`):** Produces a deterministic zero-I/O ordered `PreGspStep` plan validating chip identity (`BootId::decode`), asserting zero artificial software locks across Maxwell..Turing (`allow_p2p`, `allow_rebar1`, `allow_unlimited_nvenc`, `allow_vgpu_guest`, `no_brand_throttling`, plus `TURING_SM_SPEED_SELECT_0/1` FP32 Tensor full-rate unlock), programming `INST_MEM`/RAMFC/USERD/CCSR/runlist/submit registers, and configuring BAR1 vs `NV_USERMODE` doorbells. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`pre_gsp_exec_model/tests.rs`](../src/nvidia/src/gpu/pre_gsp_exec_model/tests.rs) check `INST_MEM` MMU v1 vs MMU v2 + subcontext encoding, `gk104` vs `gv100` RAMFC init words, 8-byte/16-byte runlist packets across Maxwell/Pascal/Volta/Turing, Turing FP32 Tensor unlock step ordering and doorbell tokens, rejection of GSP-only architectures (`Ampere..Rubin`), BootId mismatches, Peer/unaligned arguments, and byte-identical determinism. **[V]**

## UNVERIFIED Items

- Private hardware field names and sub-bit definitions inside RAMFC initialization constants (`0x010=0xface`, `0x030`, `0x084`, `0x094`, `0x09c`, `0x0ac`, `0x0b8`, `0x0e4`, `0x0f4`, `0x0f8`, `0x0fc`) are UNVERIFIED from public headers alone beyond open-source `linux-nouveau` values (`gk104.c:88-102`, `gv100.c:47-59`).
- Exact semantic bitfield names inside `NV_PFIFO_RUNLIST_SUBMIT` (`0x002274` = `(runlist_id << 20) | entry_count`) beyond the verified 32-bit word layout in `gk104.c:460` / `fifo.rs:50-53` are UNVERIFIED.
- Pre-GSP live channel submission, doorbell wakeup, and Turing FP32 Tensor unlock behavior on physical GM200/GP102/GV100/TU102 silicon remain UNVERIFIED (`[VM]`/`[H]`).
