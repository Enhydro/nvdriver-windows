use crate::gpu::ProbedIdentity;
use nv_win_abi::wddm::QueryGpuMmuCaps;
use nv_win_abi::NvStatus;
use nv_win_abi::Wire;

/// Populates exact WDK `DXGK_GPUMMUCAPS` (`DXGKQAITYPE_GPUMMUCAPS = 13`, `0x18` B).
/// Uses 4-level 47-bit (`9+9+8+9+12`) CPU-virtual page tables matching native Blackwell (`GB202`)
/// `GMMU_FMT_VERSION_3` (`PD2 -> PD1 -> dual PD0 (256x16B) -> PT_4K (512x8B)`), wrapped under
/// static per-process `PD4[0] -> PD3[0] -> WDDM PD2`.
pub fn fill_gpu_mmu_caps(
    _identity: Option<ProbedIdentity>,
    out: &mut [u8],
) -> Result<(), NvStatus> {
    if out.len() < QueryGpuMmuCaps::SIZE {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let mmu = QueryGpuMmuCaps {
        flags: 0x11, // ReadOnlyMemorySupported (bit 0) | CacheCoherentMemorySupported (bit 4)
        page_table_update_mode: 0, // DXGK_PAGETABLEUPDATE_CPU_VIRTUAL
        va_bit_count: 47,
        leaf_page_table_size_64k: 0,
        page_table_level_count: 4,
        legacy_behaviors: 0,
    };
    mmu.encode(&mut out[..QueryGpuMmuCaps::SIZE])
        .map_err(|_| NvStatus::INVALID_ARGUMENT)
}

/// Populates exact WDK `DXGK_PAGE_TABLE_LEVEL_DESC` (`DXGKQAITYPE_PAGETABLELEVELDESC = 14`, `0x14` B)
/// matching native Blackwell `GMMU_FMT_VERSION_3` 47-bit hierarchy in implicit system memory (`SegmentId = 0`):
/// - Level 0 (`PT_4K`): 9 index bits (`[20:12]`, 512 x 8 B = 4 KiB)
/// - Level 1 (`PD0` dual PDE): 8 index bits (`[28:21]`, 256 x 16 B = 4 KiB)
/// - Level 2 (`PD1`): 9 index bits (`[37:29]`, 512 x 8 B = 4 KiB)
/// - Level 3 (`PD2` root): 9 index bits (`[46:38]`, 512 x 8 B = 4 KiB)
pub fn fill_page_table_level_desc(level_index: u16, out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 0x14 || level_index >= 4 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    let idx_bits: u32 = if level_index == 1 { 8 } else { 9 };
    // +0x00: PageTableIndexBitCount (9, 8, 9, 9 + 12 = 47 VA bits)
    out[0x00..0x04].copy_from_slice(&idx_bits.to_le_bytes());
    // +0x04: PageTableSegmentId = 0 (implicit CPU-accessible system memory segment)
    out[0x04..0x08].copy_from_slice(&0u32.to_le_bytes());
    // +0x08: PagingProcessPageTableSegmentId = 0 (implicit system memory segment)
    out[0x08..0x0c].copy_from_slice(&0u32.to_le_bytes());
    // +0x0c: PageTableSizeInBytes = 4096 (512*8B or 256*16B)
    out[0x0c..0x10].copy_from_slice(&0x1000u32.to_le_bytes());
    // +0x10: PageTableAlignmentInBytes = 4096
    out[0x10..0x14].copy_from_slice(&0x1000u32.to_le_bytes());
    Ok(())
}

/// Populates WDDM 2.7 / 3.0 / 3.2 extended capability structs (`HwSch`, `WorkGraphs`, `Paravirt`).
/// Live-verified `[O]` on RTX 5090 stock `621.01`: `KMTQAITYPE_WDDM_2_7_CAPS` returns `0x0000_000b`.
pub fn fill_wddm_ext_caps(out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 4 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    out[0..4].copy_from_slice(&0x0000_000bu32.to_le_bytes());
    Ok(())
}

/// Populates exact WDK `DXGK_NODEMETADATA` (`0x4a` B) for `DxgkDdiGetNodeMetadata`:
/// `+0x00` `EngineType`, `+0x04` `FriendlyName[32]` (UTF-16LE), `+0x44` `Flags`, `+0x48` `GpuMmuSupported`.
pub fn fill_node_metadata(node_ordinal: u32, out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 16 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    // DXGK_ENGINE_TYPE: 1=3D, 2=VideoDecode, 3=VideoEncode, 5=Copy, 7=Compute
    let (eng_type, name): (u32, &[u8]) = match node_ordinal {
        0 => (1, b"3D"),
        1 => (5, b"Copy"),
        2 => (5, b"Paging"),
        3 => (7, b"Compute"),
        4 => (2, b"VideoDecode"),
        5 => (3, b"VideoEncode"),
        _ => (7, b"Compute"),
    };
    out[0..4].copy_from_slice(&eng_type.to_le_bytes());
    if out.len() >= 0x44 {
        for (i, &ch) in name.iter().take(31).enumerate() {
            let off = 4 + i * 2;
            out[off] = ch; // panic-audit: guarded(at-least 0x44 length check and thirty-one char bound)
            out[off + 1] = 0; // panic-audit: guarded(at-least 0x44 length check and thirty-one char bound)
        }
    }
    if out.len() >= 0x49 {
        // +0x48: GpuMmuSupported = TRUE
        out[0x48] = 1;
    }
    Ok(())
}
