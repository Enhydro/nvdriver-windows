use super::chip_specs::{chip_specs, rd32, wr32, ChipSpecs};
use super::constants::{
    NVENC_SESSIONS_UNLIMITED, P2P_CAPS_UNLOCKED_MASK, SYSTEM_FEATURES_UNLOCKED_MASK,
};
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::ProbedIdentity;
use nv_win_abi::NvStatus;
use nv_win_abi::DRIVER_VERSION;

#[path = "dispatch.rs"]
pub(super) mod dispatch;

#[inline(never)]
fn handle_sys_build_version(params: &mut [u8]) -> NvStatus {
    if params.len() < 16 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // `NV0000_CTRL_SYSTEM_GET_BUILD_VERSION_PARAMS` (40 B):
    // +0x00 sizeOfStrings, +0x08 pDriverVersionBuffer, +0x10 pVersionBuffer,
    // +0x18 pTitleBuffer, +0x20 changelistNumber, +0x24 officialChangelistNumber.
    // Preserve caller user-mode pointers at +0x08..+0x20!
    if params.len() >= 48 {
        params.fill(0);
        wr32(params, 0, 32);
        let n = DRIVER_VERSION.len().min(31);
        params[16..16 + n].copy_from_slice(&DRIVER_VERSION[..n]); // panic-audit: guarded(at-least 48 length check and n at most 31)
    } else {
        wr32(params, 0, 64);
        if params.len() >= 0x28 {
            wr32(params, 0x20, 62101);
            wr32(params, 0x24, 62101);
        }
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_sys_p2p_caps(params: &mut [u8]) -> NvStatus {
    if params.len() < 16 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // Always advertise unlocked PCIe & BAR1 P2P without brand/GeForce denylists.
    wr32(params, 0x08, P2P_CAPS_UNLOCKED_MASK);
    wr32(params, 0x0c, 0); // p2pOptimalReadCEs / status = OK
    NvStatus::OK
}

#[inline(never)]
fn handle_sys_features(params: &mut [u8]) -> NvStatus {
    if params.len() < 4 {
        return NvStatus::INVALID_ARGUMENT;
    }
    wr32(params, 0, SYSTEM_FEATURES_UNLOCKED_MASK);
    NvStatus::OK
}

#[inline(never)]
fn handle_gpu_attached_ids(gpu_id: u32, params: &mut [u8]) -> NvStatus {
    if params.len() < 8 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // Live-verified [O] on RTX 5090 621.01:
    // - GPU_GET_ATTACHED_IDS (128B = 32 dwords): gpuIds[0] = gpu_id, [1..32] = 0xFFFFFFFF
    // - GPU_GET_PROBED_IDS (384B = 96 dwords): gpuIds[0] = gpu_id, [1..32] & excludedGpuIds[32..64] = 0xFFFFFFFF
    let slots = (params.len() / 4).min(64);
    wr32(params, 0, gpu_id); // GPU 0 ID
    for i in 1..slots {
        wr32(params, i * 4, u32::MAX);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_gpu_id_info(default_gpu_id: u32, params: &mut [u8], v2: bool) -> NvStatus {
    if params.len() < 32 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let gpu_id = rd32(params, 0);
    let eff_id = if gpu_id == 0 { default_gpu_id } else { gpu_id };
    if v2 {
        // Live-verified [O] 32-byte NV0000_CTRL_GPU_GET_ID_INFO_V2_PARAMS (621.01):
        // +0x00 gpuId, +0x04 gpuFlags=1, +0x08 devInst=0, +0x0c subDevInst=0,
        // +0x10 sliStatus=1, +0x14 boardId, +0x18 gpuInst=0, +0x1c numaId=-1
        params.fill(0);
        wr32(params, 0x00, eff_id);
        wr32(params, 0x04, 1);
        wr32(params, 0x10, 1);
        wr32(params, 0x14, eff_id);
        wr32(params, 0x1c, u32::MAX);
    } else if params.len() >= 40 {
        // 40-byte NV0000_CTRL_GPU_GET_ID_INFO_PARAMS: preserve caller's `szName` pointer at +0x10..+0x18.
        wr32(params, 0x00, eff_id);
        wr32(params, 0x04, 0x0000_0003); // gpuFlags: IN_USE | ATTACHED
        wr32(params, 0x08, 0); // deviceInstance
        wr32(params, 0x0c, 0); // subDeviceInstance
        wr32(params, 0x18, 1); // sliStatus
        wr32(params, 0x1c, eff_id); // boardId
        wr32(params, 0x20, 0); // gpuInstance
        wr32(params, 0x24, u32::MAX); // numaId = -1
    } else {
        params.fill(0);
        wr32(params, 0x00, eff_id);
        wr32(params, 0x04, 0x0000_0003); // gpuFlags: IN_USE | ATTACHED
        wr32(params, 0x08, 0); // deviceInstance
        wr32(params, 0x0c, 0); // subDeviceInstance
        wr32(params, 0x10, eff_id); // boardId
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_dev_classlist(params: &mut [u8]) -> NvStatus {
    if params.len() < 8 {
        return NvStatus::INVALID_ARGUMENT;
    }
    const CLASSES: [u32; 21] = [
        0x0080, // NV01_DEVICE_0
        0x2080, // NV20_SUBDEVICE_0
        0x90f1, // FERMI_VASPACE_A
        0x503b, // NV50_P2P (unlocked)
        0xa0bc, // NVENC_SW_SESSION (unlocked)
        0xb2cc, // MAXWELL_PROFILER_DEVICE (unprivileged)
        0xc96f, // HOPPER_CHANNEL_GPFIFO_A
        0xca6f, // BLACKWELL_CHANNEL_GPFIFO_B
        0xce97, // BLACKWELL_B (3D)
        0xcab5, // BLACKWELL_DMA_COPY_A
        0xceb5, // BLACKWELL_DMA_COPY_B
        0xcec0, // BLACKWELL_COMPUTE_B (GB202)
        0xcdc0, // BLACKWELL_COMPUTE_A
        0xd1b0, // NVD1B0_VIDEO_DECODER (Blackwell NVDEC)
        0xcfb0, // NVCFB0_VIDEO_DECODER
        0xceb0, // NVCEB0_VIDEO_DECODER
        0xd1b7, // NVD1B7_VIDEO_ENCODER (Blackwell NVENC)
        0xcfb7, // NVCFB7_VIDEO_ENCODER
        0xceb7, // NVCEB7_VIDEO_ENCODER
        0xcefa, // NVCEFA_VIDEO_OFA (Blackwell OFA)
        0xc9d1, // NVC9D1_VIDEO_NVJPG (NVJPG)
    ];
    let cap = ((params.len() - 4) / 4).min(CLASSES.len());
    wr32(params, 0, cap as u32);
    // panic-audit: guarded(cap is min of capacity and class count)
    for (i, &cls) in CLASSES[..cap].iter().enumerate() {
        wr32(params, 4 + i * 4, cls);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_gpu_name(specs: &ChipSpecs, short: bool, params: &mut [u8]) -> NvStatus {
    if params.len() < 8 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // Live-verified [O] on RTX 5090 621.01:
    // - 0x2080_0110 (68B in R620, 132B in R580): +0x00 = flags (0), +0x04 = ASCII name
    // - 0x2080_0111 (64B): +0x00 = ASCII short name ("GB202-A\0"), NO 4-byte flags prefix!
    let (src, dst_off) = if short {
        (specs.short_name, 0)
    } else {
        (specs.name, 4)
    };
    params.fill(0);
    let max_len = params.len().saturating_sub(dst_off);
    let n = src.len().min(max_len);
    params[dst_off..dst_off + n].copy_from_slice(&src[..n]); // panic-audit: guarded(n is min of source length and remaining space)
    NvStatus::OK
}

#[inline(never)]
fn handle_gpu_engines(params: &mut [u8]) -> NvStatus {
    if params.len() < 8 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // Engine type IDs: GR0=1, COPY0..3=0x16..0x19, NVDEC0=0x0d, NVENC0..2=0x0e..0x10
    const ENGINES: [u32; 9] = [1, 0x16, 0x17, 0x18, 0x19, 0x0d, 0x0e, 0x0f, 0x10];
    let cap = ((params.len() - 4) / 4).min(ENGINES.len());
    wr32(params, 0, cap as u32);
    // panic-audit: guarded(cap is min of capacity and engine count)
    for (i, &eng) in ENGINES[..cap].iter().enumerate() {
        wr32(params, 4 + i * 4, eng);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_gpu_info_v2(identity: Option<ProbedIdentity>, params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let count = rd32(params, 0) as usize;
    let max_items = (params.len() - 4) / 8;
    if count > max_items {
        return NvStatus::INVALID_ARGUMENT;
    }
    let (major_rev, minor_rev) = identity.map_or((0xa, 0x1), |id| {
        (id.boot_id.major_rev, id.boot_id.minor_rev)
    });
    for i in 0..count {
        let base = 4 + i * 8;
        let idx = rd32(params, base);
        let val = match idx {
            0x01 => major_rev,                // EC_MAJOR_REV
            0x02 => minor_rev,                // EC_MINOR_REV
            0x14 => NVENC_SESSIONS_UNLIMITED, // NVENC max sessions (unlocked!)
            0x15 => 1,                        // Unprivileged profiling allowed
            _ => 0,
        };
        wr32(params, base + 4, val);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_fb_info_v2(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let count = rd32(params, 0) as usize;
    let max_items = (params.len() - 4) / 8;
    if count > max_items {
        return NvStatus::INVALID_ARGUMENT;
    }
    for i in 0..count {
        let base = 4 + i * 8;
        let idx = rd32(params, base);
        let val = match idx {
            // Linux nvdriver PR #824: NV2080_CTRL_FB_INFO_INDEX_RAM_SIZE (0x07) is physical VRAM KiB,
            // BUS_WIDTH is 0x05, HEAP_SIZE is 0x13. Keep 0x00..0x02/0x09 aliases for legacy callers.
            0x00 | 0x01 | 0x02 | 0x07 | 0x09 | 0x13 => specs.vram_mb * 1024,
            0x05 => specs.bus_width_bits, // BUS_WIDTH
            _ => 0,
        };
        wr32(params, base + 4, val);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_mc_arch_info(identity: Option<ProbedIdentity>, params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let (arch, impl_id, rev) = match identity {
        Some(id) => (
            id.boot_id.architecture,
            id.boot_id.implementation,
            (id.boot_id.major_rev << 4) | (id.boot_id.minor_rev & 0xf),
        ),
        None => (0x1b0, 0x2, 0xa1), // GB202 A1
    };
    wr32(params, 0x00, arch);
    wr32(params, 0x04, impl_id);
    wr32(params, 0x08, rev);
    if params.len() >= 16 {
        wr32(params, 0x0c, 1); // subRevision (live-verified [O] on GB202 A1)
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_bus_pci_info(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    if params.len() < 16 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let pci_dev_id = (u32::from(specs.pci_device_id) << 16) | 0x10de;
    wr32(params, 0x00, pci_dev_id);
    wr32(params, 0x04, 0x1761_19da); // subsys
    wr32(params, 0x08, 0xa1); // rev
    wr32(params, 0x0c, u32::from(specs.pci_device_id)); // pciExtDeviceId (live-verified [O])
    NvStatus::OK
}

/// Live-verified `[O]` 200-byte `NV2080_CTRL_CMD_BUS_GET_PCI_BAR_INFO` (`0x2080_1803`, `621.01`).
#[inline(never)]
fn handle_bus_pci_bar_info(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    if params.len() < 200 {
        return NvStatus::INVALID_ARGUMENT;
    }
    params.fill(0);
    // 4 BARs matching live RTX 5090: BAR0 64 MiB, BAR1 full ReBAR VRAM, BAR2 32 MiB, BAR3 IO
    wr32(params, 0x00, 4);
    // Each entry is 24 bytes starting at +0x08: [flags:u32, barSizeMB:u32, barSizeBytes:u64, barOffset:u64]
    let bar0_mb: u32 = if specs.pci_device_id == 0x2b85 {
        64
    } else {
        16
    };
    let bar0_bytes = u64::from(bar0_mb) << 20;
    let bar1_mb = specs.vram_mb;
    let bar1_bytes = u64::from(bar1_mb) << 20;
    let bar2_mb: u32 = 32;
    let bar2_bytes = u64::from(bar2_mb) << 20;

    wr32(params, 0x0c, bar0_mb);
    params[0x10..0x18].copy_from_slice(&bar0_bytes.to_le_bytes());
    params[0x18..0x20].copy_from_slice(&0x0000_0000_8000_0000u64.to_le_bytes());

    wr32(params, 0x24, bar1_mb);
    params[0x28..0x30].copy_from_slice(&bar1_bytes.to_le_bytes());
    params[0x30..0x38].copy_from_slice(&0x0000_3828_0000_0000u64.to_le_bytes());

    wr32(params, 0x3c, bar2_mb);
    params[0x40..0x48].copy_from_slice(&bar2_bytes.to_le_bytes());
    params[0x48..0x50].copy_from_slice(&0x0000_3830_0000_0000u64.to_le_bytes());

    params[0x60..0x68].copy_from_slice(&0x6000u64.to_le_bytes());
    NvStatus::OK
}

#[inline(never)]
fn handle_bus_info_v2(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let count = rd32(params, 0) as usize;
    let max_items = (params.len() - 4) / 8;
    if count > max_items {
        return NvStatus::INVALID_ARGUMENT;
    }
    for i in 0..count {
        let base = 4 + i * 8;
        let idx = rd32(params, base);
        let val = match idx {
            0x00 => 2,                // BUS_TYPE = PCI_EXPRESS
            0x01 => specs.pcie_lanes, // PCIE_GPU_LINK_LINECAPS / width
            0x02 => specs.pcie_gen,   // PCIE_GEN
            0x03 => P2P_CAPS_UNLOCKED_MASK,
            0x0b => 0x01,        // COHERENT_DMA_FLAGS (supported)
            0x0c => 0x01,        // NONCOHERENT_DMA_FLAGS (supported)
            0x0d => 0x0001_0000, // GPU_GART_SIZE (64 GiB in MiB -> unlocks 64-bit WDDM sysmem pool)
            0x32 => 0,           // GPU_GART_SIZE_HI (MiB high 32 bits)
            _ => 0,
        };
        wr32(params, base + 4, val);
    }
    NvStatus::OK
}

#[inline(never)]
fn fill_gr_info_entries_specs(specs: &ChipSpecs, entries: &mut [u8]) {
    let count = entries.len() / 8;
    let warps_per_sm = (specs.max_threads_per_sm / 32).max(32);
    let sm_ver = (specs.cc_major << 8) | specs.cc_minor;
    for i in 0..count {
        let base = i * 8;
        let idx = rd32(entries, base);
        let val = match idx {
            0x00 => specs.sm_count,
            0x01 => 32, // warp size
            0x02 => specs.max_threads_per_sm,
            0x03 => specs.cc_major,
            0x04 => specs.cc_minor,
            0x07 => specs.sm_count, // THREAD_STACK_SCALING_FACTOR / SHADER_PIPE_COUNT (non-zero divisor in nvoglv64)
            0x08 => specs.sm_count, // SHADER_PIPE_SUB_COUNT
            0x09 => sm_ver,         // SM_VERSION (0x0c00 for GB202)
            0x0b => specs.sm_count * 128, // GPU_CORE_COUNT
            0x0c => 12,             // LITTER_NUM_GPCS
            0x0d => 8,              // LITTER_NUM_TPC_PER_GPC
            0x0e => warps_per_sm,   // MAX_WARPS_PER_SM (48 on GB202)
            0x10 => 12,             // LITTER_NUM_GPCS
            0x14 => specs.sm_count, // LITTER_NUM_TPC / SHADER_PIPE_COUNT
            0x17 => 1,              // MIN_WARP_PER_SM
            0x1a => 1,              // THREAD_STACK_SCALING_FACTOR
            0x20 => 2,              // LITTER_NUM_SM_PER_TPC
            0x22 => 16,             // LITTER_NUM_FBPS
            _ => 0,
        };
        wr32(entries, base + 4, val);
    }
}

/// Fills an array of `NV2080_CTRL_GR_INFO` `(index: u32, data: u32)` pairs for
/// `NV2080_CTRL_CMD_GR_GET_INFO` (`0x2080_1201`) and `GR_GET_INFO_V2`.
#[inline(never)]
pub fn fill_gr_info_entries(identity: Option<ProbedIdentity>, entries: &mut [u8]) {
    let specs = chip_specs(identity);
    fill_gr_info_entries_specs(&specs, entries);
}

#[inline(never)]
fn handle_gr_info_v2(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let count = rd32(params, 0) as usize;
    let max_items = (params.len() - 4) / 8;
    if count > max_items {
        return NvStatus::INVALID_ARGUMENT;
    }
    fill_gr_info_entries_specs(specs, &mut params[4..4 + count * 8]); // panic-audit: guarded(count at most max_items check above)
    NvStatus::OK
}

#[inline(never)]
fn handle_fifo_info(params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let count = rd32(params, 0) as usize;
    let max_items = (params.len() - 4) / 8;
    if count > max_items {
        return NvStatus::INVALID_ARGUMENT;
    }
    for i in 0..count {
        let base = 4 + i * 8;
        let idx = rd32(params, base);
        let val = match idx {
            0x00 => 4096, // MAX_CHANNELS
            0x01 => 4,    // RUNLIST_COUNT
            _ => 0,
        };
        wr32(params, base + 4, val);
    }
    NvStatus::OK
}

#[inline(never)]
fn handle_thermal_temp(params: &mut [u8]) -> NvStatus {
    if params.len() < 8 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // T5 (docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md §6): the local
    // dispatcher has no live sensor source — the real temperature path
    // is the KMD's live GSP-RM thermal read (kernel-wddm
    // `query_live_temp_deci_c`). Report unavailable instead of a
    // fabricated constant; params are left untouched.
    NvStatus::NOT_SUPPORTED
}

#[inline(never)]
fn handle_gpu_gid_info(specs: &ChipSpecs, params: &mut [u8]) -> NvStatus {
    // Live-verified [O] NV2080_CTRL_GPU_GET_GID_INFO_PARAMS (621.01, 268 B):
    // +0x00 index, +0x04 flags (bit 0 = ASCII "GPU-..." format), +0x08 length, +0x0c data[...]
    if params.len() < 28 {
        return NvStatus::INVALID_ARGUMENT;
    }
    let flags = rd32(params, 0x04);
    if (flags & 1) != 0 && params.len() >= 0x0c + 41 {
        const ASCII_GID: &[u8; 41] = b"GPU-4e562b85-aa12-0005-8001-10de00000001\0";
        wr32(params, 0x08, ASCII_GID.len() as u32);
        params[0x0c..0x0c + ASCII_GID.len()].copy_from_slice(ASCII_GID); // panic-audit: guarded(at-least 0x0c plus 41 length check)
        return NvStatus::OK;
    }
    wr32(params, 0x08, 16);
    // Deterministic 16-byte GPU UUID derived from PCI device ID + SM count.
    let uuid: [u8; 16] = [
        0x4e,
        0x56,
        (specs.pci_device_id >> 8) as u8,
        (specs.pci_device_id & 0xff) as u8,
        (specs.sm_count & 0xff) as u8,
        specs.cc_major as u8,
        specs.cc_minor as u8,
        specs.pcie_gen as u8,
        0x80,
        0x01,
        0x10,
        0xde,
        0x00,
        0x00,
        0x00,
        0x01,
    ];
    params[0x0c..0x1c].copy_from_slice(&uuid); // panic-audit: guarded(at-least 28 length check at entry)
    NvStatus::OK
}

#[inline(never)]
fn handle_clk_info(params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // T5 (docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md §6): the local
    // dispatcher has no live clock source, and the pointer-bearing
    // CLK_GET_INFO reply shape is unvalidated (the old empty-list OK
    // shape is refused here too). Report unavailable; params are left
    // untouched instead of writing per-PCI-ID fabricated kHz values.
    NvStatus::NOT_SUPPORTED
}

#[inline(never)]
fn handle_pmgr_power(params: &mut [u8]) -> NvStatus {
    if params.len() < 12 {
        return NvStatus::INVALID_ARGUMENT;
    }
    // T5 (spec §6): no live PMGR sensor read exists in the local
    // dispatcher (live forwarding is the T3 KMD seat). Report
    // unavailable instead of per-chip fabricated draw/limit values;
    // params are left untouched.
    NvStatus::NOT_SUPPORTED
}

#[inline(never)]
fn handle_nvlink_caps(identity: Option<ProbedIdentity>, params: &mut [u8]) -> NvStatus {
    let family = identity.map_or(ArchFamily::Blackwell2, |id| id.arch_family);
    let profile = crate::gpu::nvlink::NvlinkProfile::for_family(family);
    let mask = if profile.max_links == 0 {
        0
    } else {
        (1u64 << profile.max_links) - 1
    };
    crate::gpu::nvlink::encode_caps(profile, mask, mask, params)
}
