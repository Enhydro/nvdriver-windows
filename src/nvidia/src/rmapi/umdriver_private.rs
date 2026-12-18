use super::bounds::read_u32_le;
use super::controls::fill_gr_info_entries;
use crate::gpu::ProbedIdentity;
use nv_win_abi::wddm::NVL_ESC_CLIENT_SIGNATURE;
use nv_win_abi::wddm::NVL_ESC_KMD_SIGNATURE;
use nv_win_abi::wddm::NVL_ESC_SIGNATURE;
use nv_win_abi::wddm::UMDRIVERPRIVATE_COMPACT_SIZE;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_ADAPTER_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_ARCH_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_BOARD_ID_A;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_BOARD_ID_B;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_DRV_VER_621;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_GPU_COUNT;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_GPU_COUNT_621;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_GPU_IDS;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_PCI_DEV_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_PCI_REV_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_PCI_SUBSYS_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_PCI_VEN_DEV_ID;
use nv_win_abi::wddm::UMDRIVERPRIVATE_OFF_STATUS;
use nv_win_abi::wddm::UMDRIVERPRIVATE_SIZE_582;
use nv_win_abi::wddm::UMDRIVERPRIVATE_SIZE_621;
use nv_win_abi::wddm::UMDRIVERPRIVATE_VERSION_1_4;
use nv_win_abi::NvStatus;

/// Populates a `KMTQAITYPE_UMDRIVERPRIVATE` (`Type = 0`) buffer supporting BOTH
/// R620 (`621.01`/`621.47`, `0xCDF8` B), R580 (`582.78`, `0xC115` B), and compact (`0x040D` B) UMDs
/// (`nvwgf2umx.dll`, `nvoglv64.dll`, `nvd3dumx.dll`, `nvcuda64.dll`), aligned with live `[O]` `621.01`.
pub fn fill_umdriver_private(
    identity: Option<ProbedIdentity>,
    adapter_id: u32,
    gpu_id: u32,
    out: &mut [u8],
) -> Result<(), NvStatus> {
    fill_umdriver_private_vram(identity, adapter_id, gpu_id, None, out)
}

/// [`fill_umdriver_private`] with an optional hardware-probed local-VRAM byte count (`RmServer::probed_vram`).
pub fn fill_umdriver_private_vram(
    identity: Option<ProbedIdentity>,
    adapter_id: u32,
    gpu_id: u32,
    vram_override: Option<u64>,
    out: &mut [u8],
) -> Result<(), NvStatus> {
    let valid_size = matches!(
        out.len(),
        UMDRIVERPRIVATE_SIZE_621 | UMDRIVERPRIVATE_SIZE_582 | UMDRIVERPRIVATE_COMPACT_SIZE
    );
    if !valid_size {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let (arch_id, impl_id, rev_id, pci_dev_id) = match identity {
        Some(id) => {
            let dev = match id.arch_family {
                crate::gpu::chip_arch::ArchFamily::Volta => 0x1db5u32,
                crate::gpu::chip_arch::ArchFamily::Hopper => 0x2330u32,
                crate::gpu::chip_arch::ArchFamily::Ada => 0x2684u32,
                _ => 0x2b85u32,
            };
            (
                id.boot_id.architecture,
                id.boot_id.implementation,
                (id.boot_id.major_rev << 4) | (id.boot_id.minor_rev & 0xf),
                dev,
            )
        }
        None => (0x1b0, 0x2, 0xa1, 0x2b85),
    };

    // Live-verified [O] compact 0x040D format does not require an NVDA/NV** input header.
    if out.len() == UMDRIVERPRIVATE_COMPACT_SIZE {
        out.fill(0);
        out[0x00..0x04].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
        out[0x04..0x08].copy_from_slice(&UMDRIVERPRIVATE_VERSION_1_4.to_le_bytes());
        out[0x08..0x0C].copy_from_slice(&(UMDRIVERPRIVATE_COMPACT_SIZE as u32).to_le_bytes());
        out[0x0C..0x10].copy_from_slice(&NVL_ESC_KMD_SIGNATURE.to_le_bytes());
        out[0x10..0x14].copy_from_slice(&2u32.to_le_bytes());
        // Engine presence bitmask at +0x1C (parsed by nvcuvid.dll +0x35ff3..+0x36170):
        // bits 0x13..0x14 = 2x NVDEC, bits 0x1B..0x1D = 3x NVENC, bit 0x2B = NVJPG0, bit 0x33 = OFA0.
        const GB202_ENGINE_MASK_LO: u64 = (1u64 << 0x13)
            | (1u64 << 0x14)
            | (1u64 << 0x1b)
            | (1u64 << 0x1c)
            | (1u64 << 0x1d)
            | (1u64 << 0x2b)
            | (1u64 << 0x33);
        out[0x1c..0x24].copy_from_slice(&GB202_ENGINE_MASK_LO.to_le_bytes());
        out[0x34..0x38].copy_from_slice(&pci_dev_id.to_le_bytes());
        out[0x38..0x3c].copy_from_slice(&arch_id.to_le_bytes());
        out[0x3c..0x40].copy_from_slice(&impl_id.to_le_bytes());
        // Compact 0x040D UMDRIVERPRIVATE class list parsed by `nvcuvid.dll` (`+0x3424`/`+0x35a00`)
        // for both `cuvidGetDecoderCaps` (NVDEC) and `nvEncodeAPI64.dll` (NVENC):
        // `+0xE9` = class count, `+0xED..` = RM class IDs.
        const COMPACT_CLASSES: [u32; 17] = [
            0x0000_0080, // NV01_DEVICE_0
            0x0000_2080, // NV20_SUBDEVICE_0
            0x0000_90f1, // FERMI_VASPACE_A
            0x0000_503b, // NV50_P2P (unlocked)
            0x0000_a0bc, // NVENC_SW_SESSION (unlocked)
            0x0000_c96f, // HOPPER_CHANNEL_GPFIFO_A (sets [rbx+88h] in nvcuvid+0x35cf6)
            0x0000_ca6f, // BLACKWELL_CHANNEL_GPFIFO_B
            0x0000_cab5, // BLACKWELL_DMA_COPY_B
            0x0000_cd97, // BLACKWELL_A (3D)
            0x0000_cec0, // BLACKWELL_COMPUTE_B
            0x0000_ceb0, // BLACKWELL_NVDEC (GB202)
            0x0000_ceb7, // BLACKWELL_NVENC (GB202)
            0x0000_ced0, // BLACKWELL_NVJPG (GB202)
            0x0000_cefa, // BLACKWELL_OFA (GB202)
            0x0000_cdb0, // ADA_NVDEC fallback
            0x0000_c9b7, // ADA_NVENC fallback
            0x0000_cdfa, // ADA_OFA fallback
        ];
        out[0x00e9..0x00ed].copy_from_slice(&(COMPACT_CLASSES.len() as u32).to_le_bytes());
        for (i, &cls) in COMPACT_CLASSES.iter().enumerate() {
            let off = 0x00ed + i * 4;
            out[off..off + 4].copy_from_slice(&cls.to_le_bytes()); // panic-audit: guarded(compact size equality and seventeen entry loop bound)
        }
        return Ok(());
    }

    let sig = read_u32_le(out, 0x00)?;
    let client_sig = read_u32_le(out, 0x0C)?;
    // Live Windows dxgkrnl passes a zero-initialized output buffer for KMTQAITYPE_UMDRIVERPRIVATE
    // (pInputData = NULL), while direct callers may pre-fill NVDA / NV**. Accept both.
    let valid_hdr = (sig == 0 && client_sig == 0)
        || (sig == NVL_ESC_SIGNATURE && client_sig == NVL_ESC_CLIENT_SIGNATURE);
    if !valid_hdr {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let out_len = out.len() as u32;
    out[0x00..0x04].copy_from_slice(&NVL_ESC_SIGNATURE.to_le_bytes());
    out[0x04..0x08].copy_from_slice(&UMDRIVERPRIVATE_VERSION_1_4.to_le_bytes());
    out[0x08..0x0C].copy_from_slice(&out_len.to_le_bytes());
    // Live-verified [O] 621.01 overwrites +0x0c from "NV**" to "NVKM" and writes status=1 at +0x10.
    out[0x0C..0x10].copy_from_slice(&NVL_ESC_KMD_SIGNATURE.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_STATUS..UMDRIVERPRIVATE_OFF_STATUS + 4]
        .copy_from_slice(&1u32.to_le_bytes());

    // `+0x001C` is the 0-based WDDM GPU adapter index (`0..31`), used directly by
    // `nvoglv64.dll` (`DrvPresentBuffers+0xaf50`) to index its 32-entry adapter table.
    let gpu_instance = adapter_id.saturating_sub(1).min(31);
    out[UMDRIVERPRIVATE_OFF_ADAPTER_ID..UMDRIVERPRIVATE_OFF_ADAPTER_ID + 4]
        .copy_from_slice(&gpu_instance.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_PCI_DEV_ID..UMDRIVERPRIVATE_OFF_PCI_DEV_ID + 4]
        .copy_from_slice(&pci_dev_id.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_PCI_SUBSYS_ID..UMDRIVERPRIVATE_OFF_PCI_SUBSYS_ID + 4]
        .copy_from_slice(&0x1761_19dau32.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_PCI_REV_ID..UMDRIVERPRIVATE_OFF_PCI_REV_ID + 4]
        .copy_from_slice(&rev_id.to_le_bytes());
    let ven_dev = (pci_dev_id << 16) | 0x10de;
    out[UMDRIVERPRIVATE_OFF_PCI_VEN_DEV_ID..UMDRIVERPRIVATE_OFF_PCI_VEN_DEV_ID + 4]
        .copy_from_slice(&ven_dev.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_ARCH_ID..UMDRIVERPRIVATE_OFF_ARCH_ID + 4]
        .copy_from_slice(&arch_id.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_ARCH_ID + 4..UMDRIVERPRIVATE_OFF_ARCH_ID + 8]
        .copy_from_slice(&impl_id.to_le_bytes());
    out[UMDRIVERPRIVATE_OFF_ARCH_ID + 8..UMDRIVERPRIVATE_OFF_ARCH_ID + 12]
        .copy_from_slice(&rev_id.to_le_bytes());

    // Live NVML clock telemetry in kHz (verified via REA on `nvml.dll +0x11a8a3..+0x11a8b5`):
    // +0x00A8 = Graphics/SM clock (kHz), +0x00AC = Memory clock (kHz), +0x00B0 = Video clock (kHz).
    if out.len() >= 0x00b4 {
        let (gr_khz, mem_khz, vid_khz) = match identity.map(|id| id.arch_family) {
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => {
                (1_530_000u32, 877_000u32, 1_350_000u32)
            }
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => {
                (1_980_000u32, 2_619_000u32, 1_650_000u32)
            }
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => {
                (2_520_000u32, 10_501_000u32, 1_950_000u32)
            }
            _ => (2_407_000u32, 14_001_000u32, 1_950_000u32), // GB202 RTX 5090
        };
        out[0x00a8..0x00ac].copy_from_slice(&gr_khz.to_le_bytes());
        out[0x00ac..0x00b0].copy_from_slice(&mem_khz.to_le_bytes());
        out[0x00b0..0x00b4].copy_from_slice(&vid_khz.to_le_bytes());
    }

    if out.len() >= UMDRIVERPRIVATE_OFF_BOARD_ID_B + 4 {
        // Cached `NV2080_CTRL_GR_INFO[63]` table at `+0x01EB..+0x03E3` (63 * 8B `(index, data)`),
        // read directly by `nvoglv64.dll` (`0x180a79e0d`) to serve `NV2080_CTRL_CMD_GR_GET_INFO`.
        {
            const GR_CACHE_OFF: usize = 0x01eb;
            const GR_CACHE_COUNT: usize = 63;
            for i in 0..GR_CACHE_COUNT {
                let off = GR_CACHE_OFF + i * 8;
                out[off..off + 4].copy_from_slice(&(i as u32).to_le_bytes()); // panic-audit: guarded(board-id length guard and sixty-three entry bound)
                out[off + 4..off + 8].copy_from_slice(&0u32.to_le_bytes()); // panic-audit: guarded(board-id length guard and sixty-three entry bound)
            }
            fill_gr_info_entries(
                identity,
                &mut out[GR_CACHE_OFF..GR_CACHE_OFF + GR_CACHE_COUNT * 8],
            );
        }
        // Cached `NV2080_CTRL_FB_INFO[69]` table at `+0x11AB..+0x13D3` (69 * 8B `(index, data)`),
        // read directly by `nvoglv64.dll` (`0x180a7a259`) to serve `NV2080_CTRL_CMD_FB_GET_INFO`.
        {
            const FB_CACHE_OFF: usize = 0x11ab;
            const FB_CACHE_COUNT: usize = 69;
            let vram_kb: u32 = match identity.map(|id| id.arch_family) {
                Some(crate::gpu::chip_arch::ArchFamily::Ada) => 24 * 1024 * 1024,
                Some(crate::gpu::chip_arch::ArchFamily::Hopper) => 80 * 1024 * 1024,
                Some(crate::gpu::chip_arch::ArchFamily::Volta) => 32 * 1024 * 1024,
                _ => 32_607 * 1024,
            };
            for i in 0..FB_CACHE_COUNT {
                let off = FB_CACHE_OFF + i * 8;
                let idx = i as u32;
                let val: u32 = match idx {
                    0x00 | 0x01 | 0x13 | 0x26 => vram_kb, // RAM_SIZE / HEAP_SIZE / USABLE_SIZE (KiB)
                    0x02 => 18,                           // RAM_TYPE = GDDR7
                    0x05 => 512,                          // BUS_WIDTH
                    0x06 => 16,                           // PARTITION_COUNT
                    0x07 => 256, // RAM_CFG_STRAP (required by D3D12/WinML UMD)
                    0x10 => 96 * 1024 * 1024, // L2_CACHE_SIZE (96 MiB)
                    0x15 => 16,  // FBP_COUNT
                    _ => 0,
                };
                out[off..off + 4].copy_from_slice(&idx.to_le_bytes()); // panic-audit: guarded(board-id length guard and sixty-nine entry bound)
                out[off + 4..off + 8].copy_from_slice(&val.to_le_bytes()); // panic-audit: guarded(board-id length guard and sixty-nine entry bound)
            }
        }
        let pci_bus = (gpu_id >> 8) & 0xff;
        // Bus type at `+0x13d7` = 3 (PCI Express), checked by `nvdxgdmal64.dll` (`0x180002c43`)
        // before copying PCI domain/bus/device (`+0x1537`, `+0x144f`, `+0x1457`).
        out[0x13d7..0x13db].copy_from_slice(&3u32.to_le_bytes());
        // PCI bus / device / domain fields parsed by `nvdxgdmal64.dll` (`0x180002c8e`, `0x1800041b7`).
        out[0x144f..0x1453].copy_from_slice(&pci_bus.to_le_bytes());
        out[0x1457..0x145b].copy_from_slice(&0u32.to_le_bytes());
        out[0x1537..0x153b].copy_from_slice(&0u32.to_le_bytes());
        // Non-zero 16-byte GPU UUID at `+0x15cb` (`nvdxgdmal64.dll` `0x180002bdb`).
        const DEFAULT_UUID: [u8; 16] = [
            0xa1, 0x69, 0xf5, 0x77, 0x17, 0x2e, 0xbb, 0xb9, 0xce, 0x7b, 0xdb, 0x1b, 0x79, 0x29,
            0xcf, 0xa2,
        ];
        out[0x15cb..0x15db].copy_from_slice(&DEFAULT_UUID); // panic-audit: guarded(board-id length guard and fixed sixteen byte write)
                                                            // WDDM DDI version checked at `+0x1763` by `621.01` `nvcuda64.dll` (`cmp eax, 0x2900`).
        out[0x1763..0x1767].copy_from_slice(&0x3200u32.to_le_bytes());
        out[0x18a3..0x18a7].copy_from_slice(&0u32.to_le_bytes());
        out[0x18a7..0x18ab].copy_from_slice(&pci_bus.to_le_bytes());
        out[0x18ab..0x18af].copy_from_slice(&0u32.to_le_bytes());
        out[UMDRIVERPRIVATE_OFF_GPU_COUNT..UMDRIVERPRIVATE_OFF_GPU_COUNT + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        out[UMDRIVERPRIVATE_OFF_GPU_COUNT_621..UMDRIVERPRIVATE_OFF_GPU_COUNT_621 + 4]
            .copy_from_slice(&1u32.to_le_bytes());
        out[UMDRIVERPRIVATE_OFF_GPU_IDS..UMDRIVERPRIVATE_OFF_GPU_IDS + 4]
            .copy_from_slice(&gpu_id.to_le_bytes());
        out[UMDRIVERPRIVATE_OFF_BOARD_ID_A..UMDRIVERPRIVATE_OFF_BOARD_ID_A + 4]
            .copy_from_slice(&gpu_id.to_le_bytes());
        out[UMDRIVERPRIVATE_OFF_BOARD_ID_B..UMDRIVERPRIVATE_OFF_BOARD_ID_B + 4]
            .copy_from_slice(&gpu_id.to_le_bytes());
        if out.len() >= 0x3e8c {
            // Subdevice / GPU count at +0x3df8 checked by nvwgf2umx (+0x21b4fb, +0x22e484).
            out[0x3df8..0x3dfc].copy_from_slice(&1u32.to_le_bytes());
            out[0x3e84..0x3e88].copy_from_slice(&pci_bus.to_le_bytes());
            out[0x3e88..0x3e8c].copy_from_slice(&0u32.to_le_bytes());
        }
        // Cached `NV2080_CTRL_GR_GET_ZCULL_INFO` table at `+0x6fcb..+0x6ff3`,
        // read by `nvwgf2umx.dll` (`0xac6d2b`) during D3D12/D3D11 2D render-target
        // & depth-stencil creation (non-zero SubregionWidthAlignPixels/HeightAlignPixels
        // at `+0x6feb`/`+0x6fef` prevent div-by-zero in ZCull subregion setup).
        if out.len() >= 0x6ff3 {
            let zcull_fields: [(usize, u32); 10] = [
                (0x6fcb, 12288), // aliquotTotal
                (0x6fcf, 16),    // widthAlignPixels
                (0x6fd3, 16),    // heightAlignPixels
                (0x6fd7, 16384), // pixelSquaresByAliquots
                (0x6fdb, 32),    // zcullRegionByteMultiplier
                (0x6fdf, 32),    // zcullRegionHeaderSize
                (0x6fe3, 32),    // zcullSubregionHeaderSize
                (0x6fe7, 0),     // subregionCount
                (0x6feb, 16),    // subregionWidthAlignPixels
                (0x6fef, 16),    // subregionHeightAlignPixels
            ];
            for (off, val) in zcull_fields {
                out[off..off + 4].copy_from_slice(&val.to_le_bytes()); // panic-audit: guarded(at-least 0x6ff3 length check and fixed field offsets)
            }
        }
        // Engine/node table parsed by `nvdxgdmal64.dll` (`0x1800036b0`) and checked by
        // `nvcuda64.dll` (`0x1804c0f00`) during `cuCtxCreate_v2`:
        // `+0x77ff`: node_count (2: node 0 = 3D/Compute `1 -> 0x1000`, node 1 = Copy `0x0b -> 0x2000`)
        // `+0x7327 + i * 0x28`: +0x00 engine_type, +0x08 hw_queue_supported (0 = WDDM 2.0 virtual context)
        if out.len() >= 0x7803 {
            out[0x77ff..0x7803].copy_from_slice(&4u32.to_le_bytes());
            // Node 0: 3D / Graphics / Compute (engine_type = 1 -> 0x1000, +0x04 enabled = 1)
            out[0x7327..0x732b].copy_from_slice(&1u32.to_le_bytes());
            out[0x732b..0x732f].copy_from_slice(&1u32.to_le_bytes());
            out[0x732f..0x7333].copy_from_slice(&0u32.to_le_bytes());
            out[0x7333..0x7337].copy_from_slice(&0u32.to_le_bytes());
            // Node 1: Copy Engine CE0 (engine_type = 0x0b -> 0x2000, +0x04 enabled = 1)
            out[0x734f..0x7353].copy_from_slice(&0x0bu32.to_le_bytes());
            out[0x7353..0x7357].copy_from_slice(&1u32.to_le_bytes());
            out[0x7357..0x735b].copy_from_slice(&0u32.to_le_bytes());
            out[0x735b..0x735f].copy_from_slice(&0u32.to_le_bytes());
            // Node 2: Paging / Copy Engine CE1 (engine_type = 0x0c, +0x04 enabled = 1)
            out[0x7377..0x737b].copy_from_slice(&0x0cu32.to_le_bytes());
            out[0x737b..0x737f].copy_from_slice(&1u32.to_le_bytes());
            out[0x737f..0x7383].copy_from_slice(&0u32.to_le_bytes());
            out[0x7383..0x7387].copy_from_slice(&0u32.to_le_bytes());
            // Node 3: Async Compute / D3D12 Compute Queue (engine_type = 0x17, +0x04 enabled = 1)
            out[0x739f..0x73a3].copy_from_slice(&0x17u32.to_le_bytes());
            out[0x73a3..0x73a7].copy_from_slice(&1u32.to_le_bytes());
            out[0x73a7..0x73ab].copy_from_slice(&0u32.to_le_bytes());
            out[0x73ab..0x73af].copy_from_slice(&0u32.to_le_bytes());
            // Node 4: Video Decode / NVDEC0 (engine_type = 0x02, +0x04 enabled = 1)
            out[0x73c7..0x73cb].copy_from_slice(&0x02u32.to_le_bytes());
            out[0x73cb..0x73cf].copy_from_slice(&1u32.to_le_bytes());
            out[0x73cf..0x73d3].copy_from_slice(&0u32.to_le_bytes());
            out[0x73d3..0x73d7].copy_from_slice(&0u32.to_le_bytes());
            // Node 5: Video Encode / NVENC0 (engine_type = 0x04, +0x04 enabled = 1)
            out[0x73ef..0x73f3].copy_from_slice(&0x04u32.to_le_bytes());
            out[0x73f3..0x73f7].copy_from_slice(&1u32.to_le_bytes());
            out[0x73f7..0x73fb].copy_from_slice(&0u32.to_le_bytes());
            out[0x73fb..0x73ff].copy_from_slice(&0u32.to_le_bytes());
        }
    }
    if out.len() >= UMDRIVERPRIVATE_SIZE_621 {
        // Total local VRAM in bytes at `+0xb968` (`nvdxgdmal64.dll` `0x180004095` -> `cuDeviceTotalMem_v2`).
        let vram_bytes: u64 = match identity.map(|id| id.arch_family) {
            _ if vram_override.is_some() => vram_override.unwrap_or(0),
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => 24u64 * 1024 * 1024 * 1024,
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => 80u64 * 1024 * 1024 * 1024,
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => 32u64 * 1024 * 1024 * 1024,
            _ => 32_607u64 * 1024 * 1024, // 32607 MiB matching live RTX 5090 usable VRAM
        };
        out[0xb968..0xb970].copy_from_slice(&vram_bytes.to_le_bytes());
        // Dedicated/BAR1 & system/GART memory budget in bytes (`nvoglv64.dll` `0x180a7fd67`
        // checks `[rax + 0xB9B0]` = `UMDRIVERPRIVATE[+0xB978]` against SysMem alloc size).
        let sysmem_budget: u64 = 16u64 * 1024 * 1024 * 1024;
        out[0xb970..0xb978].copy_from_slice(&vram_bytes.to_le_bytes());
        out[0xb978..0xb980].copy_from_slice(&sysmem_budget.to_le_bytes());
        // Per-GPU submission/channel caps flags (`UMDRIVERPRIVATE[+0x1D02]`, read by `nvoglv64.dll`
        // at `0xA672DC`: `[r9+0x1D3A]`, stride `0x110` per GPU):
        // bit 7 (`0x80`) -> bit 1 (`0x02`) and bit 8 (`0x100`) -> bit 0 (`0x01`) of `[+0x31A20]`.
        for node_i in 0..8usize {
            let off = 0x1d02 + node_i * 0x110;
            out[off..off + 4].copy_from_slice(&0x0000_0180u32.to_le_bytes()); // panic-audit: guarded(621-size block and eight entry loop bound)
        }
        if out.len() >= 0xcd38 {
            let gname = b"NVIDIA GeForce RTX 5090\0";
            out[0xccf8..0xccf8 + gname.len()].copy_from_slice(gname); // panic-audit: guarded(at-least 0xcd38 length check and fixed name length)
        }
        // Supported GPU RM class list at `+0xb998` (count) and `+0xb99c` (class IDs),
        // copied by `nvdxgdmal64.dll` (`0x1800040da`) and checked for compute class support
        // (`0xcec0` BLACKWELL_COMPUTE_B, `0xc9c0`, `0xcbc0`, etc.) by `nvcuda64.dll` (`0x1804bdffd`).
        let classes: &[u32] = match identity.map(|id| id.arch_family) {
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => {
                &[0xc3c0, 0xc397, 0xc3b5, 0xc36f, 0x90f1, 0x2080, 0x0080]
            }
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => {
                &[0xcbc0, 0xcb97, 0xc8b5, 0xc86f, 0x90f1, 0x2080, 0x0080]
            }
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => {
                &[0xc9c0, 0xc997, 0xc8b5, 0xc86f, 0x90f1, 0x2080, 0x0080]
            }
            _ => &[
                0xcec0, 0xce97, 0xcab5, 0xca6f, 0xceb5, 0xc96f, 0x902d, 0xa140, 0x90f1, 0x2080,
                0x0080, 0xa0bc, 0xd1b0, 0xcfb0, 0xceb0, 0xd1b7, 0xcfb7, 0xceb7, 0xcefa, 0xc9d1,
            ],
        };
        out[0xb998..0xb99c].copy_from_slice(&(classes.len() as u32).to_le_bytes());
        for (i, &cls) in classes.iter().enumerate() {
            let off = 0xb99c + i * 4;
            out[off..off + 4].copy_from_slice(&cls.to_le_bytes()); // panic-audit: guarded(621-size block and class list within size)
        }
        // D3D12 / WDDM 2.x enable flags checked by `nvwgf2umx!OpenAdapter12` and `GetCaps(D3D12_OPTIONS)`:
        // - `+0x189f` bit 31: virtual addressing / tiled resources capability
        // - `+0xcc9c != 0`: TiledResourcesTier 3/4 (required for FL 12_0 / 12_1 / 12_2)
        // - `+0xcca4 != 0`, `+0xccb4 != 0`: D3D12 adapter enable
        // - `+0xccf4 != 0`: ResourceHeapTier 2
        // Internal shader/SM architecture IDs read by nvwgf2umx.dll during D3D12 device init:
        // - +0x024f: SM architecture version (e.g. 0x0809=Ada, 0x0900=Hopper, 0x0A03=Blackwell)
        // - +0x1893: shader binary ISA arch (e.g. 0x7000=Volta, 0x9000=Ada, 0x9001=Hopper, 0x9003=Blackwell)
        let (sm_arch_id, shader_isa_id): (u32, u32) = match identity.map(|id| id.arch_family) {
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => (0x0700, 0x7000),
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => (0x0809, 0x9000),
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => (0x0900, 0x9001),
            _ => (0x0a04, 0x9004),
        };
        let (sm_count, warps_per_sm): (u32, u32) = match identity.map(|id| id.arch_family) {
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => (80, 64),
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => (128, 48),
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => (132, 64),
            _ => (170, 48),
        };
        out[0x022f..0x0233].copy_from_slice(&sm_count.to_le_bytes());
        out[0x024f..0x0253].copy_from_slice(&sm_arch_id.to_le_bytes());
        out[0x0257..0x025b].copy_from_slice(&warps_per_sm.to_le_bytes());
        out[0x02cf..0x02d3].copy_from_slice(&1u32.to_le_bytes());
        // +0x02d7: TotalLaneCount (D3D12DDICAPS_TYPE_SHADER, read by nvwgf2umx+0x5f5ea5).
        let total_lanes = sm_count.saturating_mul(128);
        out[0x02d7..0x02db].copy_from_slice(&total_lanes.to_le_bytes());
        out[0x02ef..0x02f3].copy_from_slice(&1u32.to_le_bytes());
        // Cached `NV2080_CTRL_BUS_INFO` table (`0x34` = 52 entries of `(index: u32, data: u32)`)
        // at `+0x13d3..+0x1573`, read directly by `nvoglv64.dll` (`DrvPresentBuffers+0x1b145`)
        // to service `NV2080_CTRL_CMD_BUS_GET_INFO_V2` (`0x2080_1823`) without a kernel roundtrip.
        // Entry `0x0d` (`GPU_GART_SIZE` in MiB) MUST be non-zero so `nvBaseAllocator` initializes
        // non-zero system-memory/pushbuffer pool capacity during `vkCreateDevice`.
        for idx in 0u32..52u32 {
            let off = 0x13d3 + (idx as usize) * 8;
            let val: u32 = match idx {
                0x00 => 0x03,                 // BUS_TYPE = PCI_EXPRESS
                0x01 => 16,                   // PCIE_GPU_LINK_LINECAPS (x16)
                0x02 => 5,                    // PCIE_GEN (Gen5)
                0x03 => 0x0000_000f,          // P2P caps unlocked
                0x0b => 0x01,                 // COHERENT_DMA_FLAGS
                0x0c => 0x01,                 // NONCOHERENT_DMA_FLAGS
                0x0d => 0x0001_0000,          // GPU_GART_SIZE = 64 GiB (in MiB)
                0x0f => (gpu_id >> 8) & 0xff, // BUS_NUMBER (e.g. PCI bus 6)
                0x32 => 0x00,                 // GPU_GART_SIZE_HI
                _ => 0,
            };
            out[off..off + 4].copy_from_slice(&idx.to_le_bytes()); // panic-audit: guarded(621-size block and fifty-two entry loop bound)
            out[off + 4..off + 8].copy_from_slice(&val.to_le_bytes()); // panic-audit: guarded(621-size block and fifty-two entry loop bound)
        }
        out[0x1893..0x1897].copy_from_slice(&shader_isa_id.to_le_bytes());
        // +0x189f bit 31 is CacheCoherent (read by nvwgf2umx+0x5f6734); must be 0 for discrete non-UMA GPUs.
        out[0x189f..0x18a3].copy_from_slice(&0u32.to_le_bytes());
        out[0xcc9c..0xcca0].copy_from_slice(&1u32.to_le_bytes());
        out[0xcca4..0xcca8].copy_from_slice(&1u32.to_le_bytes());
        out[0xccb4..0xccb8].copy_from_slice(&1u32.to_le_bytes());
        out[0xccf4..0xccf8].copy_from_slice(&1u32.to_le_bytes());
        // UTF-16LE adapter name at `+0xccf8` (`nvdxgdmal64.dll` `0x180003b5a`, max 63 chars).
        let name: &[u8] = match identity.map(|id| id.arch_family) {
            Some(crate::gpu::chip_arch::ArchFamily::Volta) => b"NVIDIA Tesla V100-SXM2-32GB",
            Some(crate::gpu::chip_arch::ArchFamily::Hopper) => b"NVIDIA H100",
            Some(crate::gpu::chip_arch::ArchFamily::Ada) => b"NVIDIA GeForce RTX 4090",
            _ => b"NVIDIA GeForce RTX 5090",
        };
        for (i, &b) in name.iter().take(63).enumerate() {
            let off = 0xccf8 + i * 2;
            out[off] = b; // panic-audit: guarded(621-size block and sixty-three char take bound)
            out[off + 1] = 0; // panic-audit: guarded(621-size block and sixty-three char take bound)
        }
        // ASCII branch string at `+0xcd78` (`nvdxgdmal64.dll` `0x180003bb3`, < 32 bytes).
        const BRANCH: &[u8] = b"r620_97-3\0";
        out[0xcd78..0xcd78 + BRANCH.len()].copy_from_slice(BRANCH); // panic-audit: guarded(621-size block and fixed ten byte branch string)
    }
    if out.len() >= UMDRIVERPRIVATE_OFF_DRV_VER_621 + 4 {
        out[UMDRIVERPRIVATE_OFF_DRV_VER_621..UMDRIVERPRIVATE_OFF_DRV_VER_621 + 4]
            .copy_from_slice(&62147u32.to_le_bytes());
    }
    Ok(())
}
