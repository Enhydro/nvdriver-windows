use super::bounds::read_u64_le;
use nv_win_abi::NvStatus;

/// Populates exact x64 WDK `DXGK_QUERYSEGMENTOUT4` (`DXGKQAITYPE_QUERYSEGMENT4 = 11`, `0x28` B)
/// header (`NbSegment = 1`: segment 1 = local VRAM; `PagingBufferSegmentId = 0` = implicit system memory,
/// `PagingBufferSize = 64 KiB`). WDDM 2.0 `VirtualAddressingSupported` uses implicit system memory
/// (`SegmentId = 0`) rather than legacy aperture segments.
pub fn fill_query_segment4_header(out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 0x28 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    // +0x00: NbSegment = 2 (Segment 1 = local VRAM BAR1; Segment 2 = coherent SysMem Aperture)
    out[0x00..0x04].copy_from_slice(&2u32.to_le_bytes());
    // +0x10: PagingBufferSegmentId = 0 (implicit system memory)
    out[0x10..0x14].copy_from_slice(&0u32.to_le_bytes());
    // +0x14: PagingBufferSize = 64 KiB
    out[0x14..0x18].copy_from_slice(&0x1_0000u32.to_le_bytes());
    // +0x18: PagingBufferPrivateDataSize = 0
    out[0x18..0x1C].copy_from_slice(&0u32.to_le_bytes());
    // +0x20: Preserve caller stride (`0x58` on WDDM 2.0, `0x60`/`0x68` on newer OS builds); set 0x58 only if 0.
    let cur_stride = read_u64_le(out, 0x20)?;
    if cur_stride == 0 {
        out[0x20..0x28].copy_from_slice(&0x58u64.to_le_bytes());
    }
    Ok(())
}

/// Populates one x64 WDK `DXGK_SEGMENTDESCRIPTOR4` entry (`0x58`..`0x68` B):
/// - `seg_index == 0` (SegmentId 1): Local VRAM segment backed by live PCIe BAR1
/// - `seg_index == 1` (SegmentId 2): Shared system memory segment (`PopulatedFromSystemMemory | NonLocalBudgetGroup`)
pub fn fill_segment_descriptor4(
    seg_index: u32,
    bar1_phys: u64,
    bar1_size: u64,
    out: &mut [u8],
) -> Result<(), NvStatus> {
    if out.len() < 0x58 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    match seg_index {
        0 => {
            // CpuVisible (0x4) | LocalBudgetGroup (0x80000)
            let flags: u32 = if bar1_phys != 0 && bar1_size >= 0x10_0000 {
                0x0008_0004
            } else {
                0x0008_0000
            };
            // Report usable BAR1 VRAM aperture size capped at 30 GiB on 32 GiB RTX 5090
            // so WDDM allocations stay cleanly below top-of-VRAM GSP-RM WPR2/FRTS/heap.
            let sz: u64 = if bar1_size >= 0x10_0000 {
                bar1_size.min(0x0000_0007_8000_0000)
            } else {
                0x1000_0000
            };
            out[0x00..0x04].copy_from_slice(&flags.to_le_bytes());
            out[0x08..0x10].copy_from_slice(&0u64.to_le_bytes());
            out[0x10..0x18].copy_from_slice(&sz.to_le_bytes());
            out[0x18..0x20].copy_from_slice(&0u64.to_le_bytes());
            out[0x28..0x30].copy_from_slice(&bar1_phys.to_le_bytes());
        }
        1 => {
            // Aperture (0x1) | CacheCoherent (0x10) | NonLocalBudgetGroup (0x100000).
            // Under WDDM 2.0 GpuMmuSupported without AccessedPhysically, VidMm automatically
            // upgrades allocations targeting this aperture segment to implicit system memory
            // (SegmentId = 0) with real host physical PFNs, including ExistingSysMem.
            let flags: u32 = 0x0010_0011;
            let sz: u64 = 0x0000_0002_0000_0000; // 8 GiB shared system memory aperture
            out[0x00..0x04].copy_from_slice(&flags.to_le_bytes());
            out[0x08..0x10].copy_from_slice(&0u64.to_le_bytes());
            out[0x10..0x18].copy_from_slice(&sz.to_le_bytes());
            out[0x18..0x20].copy_from_slice(&sz.to_le_bytes());
            out[0x28..0x30].copy_from_slice(&0u64.to_le_bytes());
        }
        _ => return Err(NvStatus::INVALID_ARGUMENT),
    }
    Ok(())
}
