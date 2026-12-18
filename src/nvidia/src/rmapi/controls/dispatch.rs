use super::super::chip_specs::{chip_specs, rd32, wr32};
use super::super::cmd;
use super::{
    handle_bus_info_v2, handle_bus_pci_bar_info, handle_bus_pci_info, handle_clk_info,
    handle_dev_classlist, handle_fb_info_v2, handle_fifo_info, handle_gpu_attached_ids,
    handle_gpu_engines, handle_gpu_gid_info, handle_gpu_id_info, handle_gpu_info_v2,
    handle_gpu_name, handle_gr_info_v2, handle_mc_arch_info, handle_nvlink_caps, handle_pmgr_power,
    handle_sys_build_version, handle_sys_features, handle_sys_p2p_caps, handle_thermal_temp,
};
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::ProbedIdentity;
use nv_win_abi::NvStatus;

/// Dispatches core `NV0000` / `NV0080` / `NV2080` RM controls on `params` in-place.
#[inline(never)]
pub fn dispatch_rm_control(
    identity: Option<ProbedIdentity>,
    control_cmd: u32,
    params: &mut [u8],
) -> NvStatus {
    dispatch_rm_control_with_gpu_id(identity, 0x0100, control_cmd, params)
}

#[inline(never)]
pub fn dispatch_rm_control_with_gpu_id(
    identity: Option<ProbedIdentity>,
    gpu_id: u32,
    control_cmd: u32,
    params: &mut [u8],
) -> NvStatus {
    let specs = chip_specs(identity);
    match control_cmd {
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_BUILD_VERSION => handle_sys_build_version(params),
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_P2P_CAPS | cmd::NV0000_CTRL_CMD_SYSTEM_GET_P2P_CAPS_V2 => {
            handle_sys_p2p_caps(params)
        }
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_FEATURES => handle_sys_features(params),
        cmd::NV0000_CTRL_CMD_GPU_GET_ATTACHED_IDS | cmd::NV0000_CTRL_CMD_GPU_GET_PROBED_IDS => {
            handle_gpu_attached_ids(gpu_id, params)
        }
        cmd::NV0000_CTRL_CMD_GPU_GET_ID_INFO => handle_gpu_id_info(gpu_id, params, false),
        cmd::NV0000_CTRL_CMD_GPU_GET_ID_INFO_V2 => handle_gpu_id_info(gpu_id, params, true),
        cmd::NV0000_CTRL_CMD_GPU_GET_ACTIVE_DEVICE_IDS => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 1); // bit 0 = device 0 active
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_GET_VIDEO_LINKS => {
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 1);
            wr32(params, 4, 0);
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_SYSTEM_GET_CPU_INFO => {
            if params.len() < 108 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params[0..93].fill(0);
            params[96..101].fill(0);
            params[104..108].fill(0);
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_GET_UUID_FROM_GPU_ID => {
            if params.len() < 0x10c {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GSYNC_GET_ATTACHED_IDS => {
            if params.len() < 16 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params[0..16].fill(0xff);
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_GET_SLI_CONFIG_INFO => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_ATTACH_IDS => {
            if params.len() >= 0x84 {
                wr32(params, 0x80, u32::MAX); // failedId = NV0000_CTRL_GPU_INVALID_ID
            }
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_DETACH_IDS
        | cmd::NV0000_CTRL_CMD_GPU_ASYNC_ATTACH_ID
        | cmd::NV0000_CTRL_CMD_GPU_WAIT_ATTACH_ID => NvStatus::OK,
        cmd::NV0000_CTRL_CMD_GPU_GET_INIT_STATUS => {
            // 0x0000_021B (`NV0000_CTRL_CMD_GPU_GET_PCI_INFO`, 12 B, verified via REA on `nvml+0x34a05`):
            // +0x00 gpuId, +0x04 domain (u32), +0x08 bus (u16), +0x0A slot (u16).
            if params.len() >= 12 {
                let req_id = rd32(params, 0);
                let eff_id = if req_id != 0 { req_id } else { gpu_id };
                let domain = (eff_id >> 16) & 0xffff;
                let bus = ((eff_id >> 8) & 0xff) as u16;
                let slot = (eff_id & 0xff) as u16;
                wr32(params, 0x04, domain);
                params[0x08..0x0a].copy_from_slice(&bus.to_le_bytes());
                params[0x0a..0x0c].copy_from_slice(&slot.to_le_bytes());
            }
            NvStatus::OK
        }
        cmd::NV0000_CTRL_CMD_GPU_GET_DRAIN_AND_RESET => {
            if params.len() >= 12 {
                wr32(params, 0x04, 0);
                wr32(params, 0x08, 0);
            }
            NvStatus::OK
        }
        cmd::NV0080_CTRL_CMD_GPU_GET_NUM_SUBDEVICES => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 1);
            NvStatus::OK
        }
        cmd::NV0080_CTRL_CMD_GPU_GET_VIRTUALIZATION_MODE => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 0); // NONE / bare-metal (no hypervisor penalty)
            NvStatus::OK
        }
        cmd::NV0080_CTRL_CMD_GPU_GET_CLASSLIST_V2 => handle_dev_classlist(params),
        cmd::NV0080_CTRL_CMD_FB_GET_CAPS_V2 | cmd::NV0080_CTRL_CMD_FIFO_GET_CAPS_V2 => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params.fill(0);
            params[0] = 0x01; // Resizable BAR / baseline cap bit
            NvStatus::OK
        }
        cmd::NV0080_CTRL_CMD_DMA_GET_CAPS => {
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params.fill(0);
            wr32(params, 0, if specs.uses_gsp { 57 } else { 49 }); // GPU VA bits
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_GPU_GET_NAME_STRING => handle_gpu_name(&specs, false, params),
        cmd::NV2080_CTRL_CMD_GPU_GET_SHORT_NAME_STRING => handle_gpu_name(&specs, true, params),
        cmd::NV2080_CTRL_CMD_GPU_GET_SIMULATION_INFO => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 0); // SILICON
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_GPU_GET_ID => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, gpu_id);
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_TIMER_GET_GPU_CPU_TIME_CORRELATION_INFO => {
            // `0x108` B: +0x00 source (u8), +0x01 sampleCount (u8), +0x08 + i*16 = (cpuTime, gpuTime).
            if params.len() < 0x18 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let count = (params[1] as usize).clamp(1, 16);
            for i in 0..count {
                let off = 8 + i * 16;
                if off + 16 > params.len() {
                    break;
                }
                let t = 1_000_000_000u64.wrapping_add((i as u64) * 1_000);
                params[off..off + 8].copy_from_slice(&t.to_le_bytes()); // panic-audit: guarded(off plus 16 at most length break above)
                params[off + 8..off + 16].copy_from_slice(&t.to_le_bytes()); // panic-audit: guarded(off plus 16 at most length break above)
            }
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_GPU_GET_ENGINES_V2 => handle_gpu_engines(params),
        cmd::NV2080_CTRL_CMD_GPU_GET_INFO_V2 => handle_gpu_info_v2(identity, params),
        cmd::NV2080_CTRL_CMD_THERMAL_GET_TEMPERATURE
        | cmd::NV2080_CTRL_CMD_THERMAL_SYSTEM_EXECUTE_V2 => handle_thermal_temp(params),
        cmd::NV2080_CTRL_CMD_FIFO_GET_INFO => handle_fifo_info(params),
        cmd::NV2080_CTRL_CMD_GR_GET_INFO_V2 => handle_gr_info_v2(&specs, params),
        cmd::NV2080_CTRL_CMD_FB_GET_INFO_V2 => handle_fb_info_v2(&specs, params),
        cmd::NV2080_CTRL_CMD_MC_GET_ARCH_INFO => handle_mc_arch_info(identity, params),
        cmd::NV2080_CTRL_CMD_BUS_GET_PCI_INFO => handle_bus_pci_info(&specs, params),
        cmd::NV2080_CTRL_CMD_BUS_GET_PCI_BAR_INFO => handle_bus_pci_bar_info(&specs, params),
        cmd::NV2080_CTRL_CMD_BUS_GET_INFO_V2 => handle_bus_info_v2(&specs, params),
        cmd::NV2080_CTRL_CMD_BUS_GET_C2C_INFO | 0x2080_012f | 0x2080_2a03 => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params.fill(0);
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_GSP_GET_FEATURES => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, u32::from(specs.uses_gsp));
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_GPU_GET_GID_INFO => handle_gpu_gid_info(&specs, params),
        cmd::NV2080_CTRL_CMD_GPU_GET_ACTIVE_PARTITION_IDS => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            params.fill(0);
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_EVENT_SET_NOTIFICATION => NvStatus::OK,
        cmd::NV2080_CTRL_CMD_CLK_GET_DOMAINS => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 0x0000_0003); // GPC + MCLK
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_CLK_GET_INFO | cmd::NV2080_CTRL_CMD_CLK_GET_PSTATES2_INFO => {
            handle_clk_info(params)
        }
        cmd::NV2080_CTRL_CMD_BUS_GET_PCIE_SUPPORTED_GPU_ATOMICS => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 0x07); // FETCHADD + SWAP + CAS unlocked
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            // T5 (spec §6): the P-state *encoding* is a bitmask (1 << N),
            // but the local dispatcher has no live P-state source, so the
            // value itself is unavailable — never a constant P0.
            NvStatus::NOT_SUPPORTED
        }
        cmd::NV2080_CTRL_CMD_PERF_GET_UTILIZATION => {
            if params.len() < 16 {
                return NvStatus::INVALID_ARGUMENT;
            }
            // T5 (spec §6): utilization requires real submission/completion
            // accounting (T6); no fabricated idle percentage.
            NvStatus::NOT_SUPPORTED
        }
        cmd::NV2080_CTRL_CMD_PMGR_PWR_MONITOR_GET_STATUS
        | cmd::NV2080_CTRL_CMD_PMGR_PWR_POLICY_LIMIT_GET => handle_pmgr_power(params),
        cmd::NV2080_CTRL_CMD_FAN_COOLER_GET_STATUS => {
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            // T5 (spec §6): no live fan sensor read in the local
            // dispatcher; report unavailable, params untouched.
            NvStatus::NOT_SUPPORTED
        }
        cmd::NV2080_CTRL_CMD_NVLINK_GET_NVLINK_CAPS => handle_nvlink_caps(identity, params),
        cmd::NV2080_CTRL_CMD_NVLINK_GET_NVLINK_STATUS => {
            params.fill(0);
            NvStatus::OK
        }
        cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS => {
            // T5 (spec §6): zero-filled counts with OK read as a healthy
            // ECC state, which no live read backs. Report unavailable;
            // params are left untouched.
            NvStatus::NOT_SUPPORTED
        }
        cmd::NV90F1_CTRL_CMD_VASPACE_GET_GMMU_FORMAT => {
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let fmt = crate::mmu::Architecture::from_arch_family(
                identity.map_or(ArchFamily::Blackwell2, |id| id.arch_family),
            )
            .capability()
            .format;
            wr32(params, 0, u32::from(fmt));
            NvStatus::OK
        }
        cmd::NVA0BC_CTRL_CMD_NVENC_SW_SESSION_UPDATE_INFO => NvStatus::OK,
        // NV0090 (KERNEL_GRAPHICS_CONTEXT) controls queried by nvoglv64.dll during vkCreateDevice
        // (e.g. 0x0090_010B = set/configure graphics context property, 4-byte param).
        0x0090_0100..=0x0090_01ff => NvStatus::OK,
        0x2080_1213 | 0x2080_122b | 0x2080_0138 => {
            // Wave 27 (Linux nvdriver PR #795): physical GPC ID -> TPC mask lookup.
            // Stock non-MIG path returns NV_OK with mask 0 for fused or out-of-range physical GPCs.
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let phys_gpc_id = rd32(params, 0);
            let active_gpc_mask: u32 = match identity.map(|id| id.arch_family) {
                Some(ArchFamily::Blackwell2) => 0x07ff, // GB202: 11 active GPCs (GPC11 floorswept)
                Some(ArchFamily::Ada | ArchFamily::Hopper) => 0x0fff,
                _ => 0x003f,
            };
            let tpc_mask: u32 = if phys_gpc_id < 32 && ((active_gpc_mask >> phys_gpc_id) & 1) != 0 {
                0x00ff
            } else {
                0
            };
            wr32(params, 4, tpc_mask);
            NvStatus::OK
        }
        0x2080_1206 => {
            // NV2080_CTRL_CMD_GR_GET_ZCULL_INFO (40 B = 10 dwords, verified live on GB202):
            // widthAlignPixels, heightAlignPixels, pixelSquaresByAliquots, aliquotTotal,
            // zcullRegionByteMultiplier, zcullRegionHeaderSize, zcullSubregionHeaderSize,
            // subregionCount, subregionWidthAlignPixels, subregionHeightAlignPixels.
            if params.len() < 40 {
                return NvStatus::INVALID_ARGUMENT;
            }
            const GB202_ZCULL_INFO: [u32; 10] = [
                0x550, 0x20, 0x2a80, 0x1400, 0x160, 0x180, 0x900, 0x10, 0x550, 0x40,
            ];
            for (i, &v) in GB202_ZCULL_INFO.iter().enumerate() {
                wr32(params, i * 4, v);
            }
            NvStatus::OK
        }
        0x2080_1207 => {
            // NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND (24 B): { hClient, hChannel, vMemPtr: u64, zcullMode, pad }.
            if params.len() < 24 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let zcull_mode = rd32(params, 0x10);
            if zcull_mode > 3 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_1208 => {
            // NV2080_CTRL_CMD_GR_SET_CTXSW_ZCULL_MODE (12 B)
            if params.len() < 12 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_9009 => {
            // NV2080_CTRL_CMD_CLK_GET_PUBLIC_DOMAINS (8 B, verified live on GB202: [0x0, 0xd])
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 0, 0);
            wr32(params, 4, 0x0d); // GPC | SYS | MCLK
            NvStatus::OK
        }
        0x2080_9064 => {
            // NV2080_CTRL_CMD_CLK_GET_PUBLIC_DOMAINS_INFO (0x208 B, used by nvml.dll)
            if params.len() < 0x18 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let count = rd32(params, 4).min(16) as usize;
            let (gr_khz, mem_khz, vid_khz) = match identity.map(|id| id.arch_family) {
                Some(ArchFamily::Volta) => (1_530_000u32, 877_000u32, 1_350_000u32),
                Some(ArchFamily::Hopper) => (1_980_000u32, 2_619_000u32, 1_650_000u32),
                Some(ArchFamily::Ada) => (2_520_000u32, 10_501_000u32, 1_950_000u32),
                _ => (2_407_000u32, 14_001_000u32, 1_950_000u32),
            };
            for i in 0..count {
                let base = 8 + i * 0x18;
                if base + 0x18 > params.len() {
                    break;
                }
                let dom = rd32(params, base);
                let freq = match dom {
                    0x01 | 0x04 => gr_khz,
                    0x08 => mem_khz,
                    _ => vid_khz,
                };
                wr32(params, base + 4, 1);
                wr32(params, base + 8, freq);
                wr32(params, base + 12, freq);
            }
            NvStatus::OK
        }
        0x2080_e0af | 0x2080_a0a4 => {
            // NV2080_CTRL_CMD_PERF_LIMITS_SET_STATUS (0x2080_e0af, nvidia-smi -lgc) &
            // NV2080_CTRL_CMD_PERF_BOOST (0x2080_a0a4): accept on pre-GSP, forwarded to GSP-RM on Turing+.
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x00fe_0101 => {
            // NV00FE_CTRL_CMD_SUBMIT_OPERATIONS (NV_MEMORY_MAPPER, Linux PR #838 / Vulkan sparse bind):
            // Enforce admission cap (<= 256 ops per batch) and return NV_OK.
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let op_count = rd32(params, 0);
            if op_count > 256 {
                return NvStatus::INVALID_ARGUMENT;
            }
            wr32(params, 4, op_count); // operationsProcessedCount
            NvStatus::OK
        }
        0x00fe_0102 => {
            // NV00FE_CTRL_CMD_RESIZE_QUEUE (NV_MEMORY_MAPPER, Linux PR #838): cap queue size <= 4096.
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let new_size = rd32(params, 0);
            if new_size == 0 || new_size > 4096 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x0000_0293 => {
            // NV0000_CTRL_CMD_SYSTEM_GET_P2P_CAPS_MATRIX (Datacenter/Tesla 582.99 / 621.14):
            // Report full unlocked P2P read/write/atomics (0x7) across all queried GPU pairs.
            if params.len() < 16 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let a_cnt = rd32(params, 0).min(8) as usize;
            let b_cnt = rd32(params, 4).min(8) as usize;
            for i in 0..a_cnt {
                for j in 0..b_cnt {
                    let off = 0x48 + (i * 8 + j) * 4;
                    if off + 4 <= params.len() {
                        wr32(params, off, 0x0000_0007); // READ | WRITE | ATOMICS unlocked
                    }
                }
            }
            NvStatus::OK
        }
        0x0000_027c | 0x0080_028a => {
            // NV0000_CTRL_CMD_GPU_SET_PERSISTENT_MODE & TCC/compute mode query (582.99 / 621.14).
            NvStatus::OK
        }
        0x2080_2080 => {
            // NV2080_CTRL_CMD_PERF_GET_VIRTUAL_PSTATE_INFO (Linux nvdriver PR #797):
            // For virtual P-state 0x400 (TURBO_BOOST), return GB202/arch boost frequency in kHz.
            if params.len() < 16 {
                return NvStatus::INVALID_ARGUMENT;
            }
            let vpstate_id = rd32(params, 0);
            let boost_khz = match identity.map(|id| id.arch_family) {
                Some(ArchFamily::Volta) => 1_530_000u32,
                Some(ArchFamily::Hopper) => 1_980_000u32,
                Some(ArchFamily::Ada) => 2_520_000u32,
                _ => 2_407_000u32,
            };
            let freq = if vpstate_id == 0x400 || vpstate_id == 0x100 {
                boost_khz
            } else {
                boost_khz / 2
            };
            wr32(params, 4, 0); // pstate index P0
            wr32(params, 8, freq);
            wr32(params, 12, freq);
            NvStatus::OK
        }
        0x2080_2081 | 0x2080_2082 => {
            // NV2080_CTRL_CMD_PERF_GET/SET_PSTATES20_DATA
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_3003 | 0x2080_3004 | 0x2080_3006 => {
            // NVLink error info / counters / inband data (582.99 / 621.14 Datacenter)
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_3402 => {
            // ECC detailed error counts & client-exposed counters (582.99 / 621.14 Datacenter)
            if params.len() < 8 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_3701..=0x2080_3703 => {
            // MIG / GPU Instance partition query & capacity (582.99 / 621.14 Datacenter)
            if params.len() < 4 {
                return NvStatus::INVALID_ARGUMENT;
            }
            NvStatus::OK
        }
        0x2080_e61e => {
            // Wave 27 (Linux nvdriver PR #796): refuse local power-limit mutation on GSP-RM GPUs.
            if identity.is_none_or(|id| id.gsp_firmware.is_some()) {
                NvStatus::NOT_SUPPORTED
            } else {
                NvStatus::OK
            }
        }
        _ => NvStatus::NOT_SUPPORTED,
    }
}
