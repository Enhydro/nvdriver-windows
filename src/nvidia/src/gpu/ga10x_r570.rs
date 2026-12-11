//! R570 (Linux `570.x` `gsp_ga10x.bin`) GSP-RM host transport for Ampere (GA10x), derived from nouveau's
//! `nvkm/subdev/gsp/rm/r535` + `r570` (queue element framing, RPC header, `GspSystemInfo` r570 layout,
//! `GSP_ARGUMENTS_CACHED`, LibOS init table). The R620 path uses MCTP/NVDM framing instead (see `gsp_rpc`).
//!
//! Layout constants were measured from the nouveau r570 headers with a C compiler (`sizeof(GspSystemInfo)=928`,
//! `sizeof(GSP_ARGUMENTS_CACHED)=72`). `#![forbid(unsafe_code)]` pure core.

pub const PAGE: usize = 0x1000;
/// `sizeof(struct r535_gsp_msg)`: 16 B auth tag + 16 B aad + checksum + sequence + elem_count + pad.
pub const ELEM_HDR_BYTES: usize = 0x30;
/// `sizeof(struct nvfw_gsp_rpc)`.
pub const RPC_HDR_BYTES: usize = 0x20;
pub const RPC_VERSION: u32 = 0x0300_0000;
/// `'V' 'R' 'P' 'C'` read as the little-endian u32 `('C'<<24)|('P'<<16)|('R'<<8)|'V'`.
pub const RPC_SIGNATURE: u32 = 0x4350_5256;
pub const FN_GSP_SET_SYSTEM_INFO: u32 = 72;
pub const FN_SET_REGISTRY: u32 = 73;
pub const EVENT_GSP_INIT_DONE: u32 = 0x1001;
pub const EVENT_GSP_RUN_CPU_SEQUENCER: u32 = 0x1002;
pub const SYSTEM_INFO_BYTES: usize = 928;
pub const RMARGS_BYTES: usize = 72;
/// LibOS region init entry: `id8, pa, size, kind(u8), loc(u8)` padded to 32 bytes.
pub const LIBOS_ENTRY_BYTES: usize = 32;
pub const LIBOS_KIND_CONTIGUOUS: u8 = 1;
pub const LIBOS_LOC_SYSMEM: u8 = 1;

/// Bounds-checked little-endian store: `None` when fewer than 4 bytes remain at `off`.
#[inline]
fn put_u32(b: &mut [u8], off: usize, v: u32) -> Option<()> {
    b.get_mut(off..off.checked_add(4)?)?
        .copy_from_slice(&v.to_le_bytes());
    Some(())
}

/// Bounds-checked little-endian store: `None` when fewer than 8 bytes remain at `off`.
#[inline]
fn put_u64(b: &mut [u8], off: usize, v: u64) -> Option<()> {
    b.get_mut(off..off.checked_add(8)?)?
        .copy_from_slice(&v.to_le_bytes());
    Some(())
}
#[inline]
fn get_u32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// Shared-memory sizes (`r535_gsp_shared_init`): returns `(pte_count, ptes_bytes)` for two `queue_bytes` queues.
pub const fn shm_ptes(queue_bytes: usize) -> (usize, usize) {
    let nr = (2 * queue_bytes) / PAGE;
    let nr = nr + (nr * 8).div_ceil(PAGE);
    (nr, (nr * 8).div_ceil(PAGE) * PAGE)
}

/// Fills the PTE array and both queue headers in `shm` (`ptes | cmdq | msgq`), per `r535_gsp_shared_init`.
/// `queue_bytes` is `0x40000`. Returns `(cmdq_offset, msgq_offset, pte_count)`.
pub fn init_shm(shm: &mut [u8], shm_pa: u64, queue_bytes: usize) -> Option<(usize, usize, usize)> {
    let (nr, ptes_bytes) = shm_ptes(queue_bytes);
    let total = ptes_bytes + 2 * queue_bytes;
    if shm.len() < total {
        return None;
    }
    for i in 0..nr {
        put_u64(shm, i * 8, shm_pa.wrapping_add((i * PAGE) as u64))?;
    }
    let cmdq = ptes_bytes;
    let msgq = ptes_bytes + queue_bytes;
    let count = ((queue_bytes - PAGE) / PAGE) as u32;
    // cmdq msgqTxHeader: version, size, msgSize, msgCount, writePtr, flags, rxHdrOff, entryOff.
    put_u32(shm, cmdq, 0)?;
    put_u32(shm, cmdq + 4, queue_bytes as u32)?;
    put_u32(shm, cmdq + 8, PAGE as u32)?;
    put_u32(shm, cmdq + 12, count)?;
    put_u32(shm, cmdq + 16, 0)?;
    put_u32(shm, cmdq + 20, 1)?;
    put_u32(shm, cmdq + 24, 0x20)?; // offsetof(rx.readPtr) = sizeof(msgqTxHeader)
    put_u32(shm, cmdq + 28, PAGE as u32)?;
    Some((cmdq, msgq, nr))
}

/// `GSP_ARGUMENTS_CACHED` (72 B): messageQueueInitArguments{sharedMemPhysAddr, pageTableEntryCount, cmdQueueOffset,
/// statQueueOffset}, srInitArguments{oldLevel, flags, bInPMTransition}, rest zero.
pub fn write_rmargs(
    out: &mut [u8],
    shm_pa: u64,
    pte_count: u32,
    cmdq_off: u64,
    statq_off: u64,
) -> Option<()> {
    if out.len() < RMARGS_BYTES {
        return None;
    }
    out.get_mut(..RMARGS_BYTES)?.fill(0);
    put_u64(out, 0, shm_pa)?;
    put_u32(out, 8, pte_count)?;
    put_u64(out, 16, cmdq_off)?;
    put_u64(out, 24, statq_off)?;
    Some(())
}

/// One LibOS init entry (`LibosMemoryRegionInitArgument`).
pub fn write_libos_entry(
    out: &mut [u8],
    idx: usize,
    name: &[u8],
    pa: u64,
    size: u64,
) -> Option<()> {
    let o = idx * LIBOS_ENTRY_BYTES;
    let e = out.get_mut(o..o + LIBOS_ENTRY_BYTES)?;
    e.fill(0);
    let mut id = 0u64;
    for &c in name {
        id = (id << 8) | u64::from(c);
    }
    e[0..8].copy_from_slice(&id.to_le_bytes());
    e[8..16].copy_from_slice(&pa.to_le_bytes());
    e[16..24].copy_from_slice(&size.to_le_bytes());
    e[24] = LIBOS_KIND_CONTIGUOUS;
    e[25] = LIBOS_LOC_SYSMEM;
    Some(())
}

/// LibOS log buffer: u64 put pointer then a PTE array of the buffer's own pages (`create_pte_array`).
pub fn init_log_buffer(buf: &mut [u8], pa: u64) {
    let pages = buf.len() / PAGE;
    for i in 0..pages {
        let o = 8 + i * 8;
        if o + 8 <= buf.len() {
            if put_u64(buf, o, pa.wrapping_add((i * PAGE) as u64)).is_none() {
                return;
            }
        }
    }
}

/// Minimal r570 `GspSystemInfo` (928 B); only the fields nouveau fills.
pub struct SysInfo {
    pub bar0: u64,
    pub bar1: u64,
    pub bar2: u64,
    pub bus_dev_func: u64,
    pub max_user_va: u64,
    pub cfg_mirror_base: u32,
    pub cfg_mirror_size: u32,
    /// `(device << 16) | vendor`, i.e. PCI config dword 0 (nouveau `PCIDeviceID`).
    pub pci_device_id: u32,
    /// `(subsystem_device << 16) | subsystem_vendor`, i.e. PCI config dword 0x2c.
    pub pci_sub_device_id: u32,
    pub pci_revision_id: u32,
}

pub fn encode_system_info(out: &mut [u8], s: &SysInfo) -> Option<usize> {
    if out.len() < SYSTEM_INFO_BYTES {
        return None;
    }
    out.get_mut(..SYSTEM_INFO_BYTES)?.fill(0);
    put_u64(out, 0, s.bar0)?;
    put_u64(out, 8, s.bar1)?;
    put_u64(out, 16, s.bar2)?;
    put_u64(out, 32, s.bus_dev_func)?;
    put_u64(out, 72, s.max_user_va)?;
    put_u32(out, 80, s.cfg_mirror_base)?;
    put_u32(out, 84, s.cfg_mirror_size)?;
    put_u32(out, 88, s.pci_device_id)?;
    put_u32(out, 92, s.pci_sub_device_id)?;
    put_u32(out, 96, s.pci_revision_id)?;
    Some(SYSTEM_INFO_BYTES)
}

/// Builds one command-queue element in `out` (zeroed first), returns its length (multiple of 4 KiB).
pub fn encode_cmd_element(
    out: &mut [u8],
    seq: u32,
    function: u32,
    payload: &[u8],
) -> Option<usize> {
    let rpc_len = RPC_HDR_BYTES.checked_add(payload.len())?;
    let gsp_rpc_len = rpc_len.div_ceil(8) * 8;
    let len = (ELEM_HDR_BYTES + gsp_rpc_len).div_ceil(PAGE) * PAGE;
    if out.len() < len {
        return None;
    }
    out.get_mut(..len)?.fill(0);
    put_u32(out, 0x24, seq)?;
    put_u32(out, 0x28, (len / PAGE) as u32)?;
    let r = ELEM_HDR_BYTES;
    put_u32(out, r, RPC_VERSION)?;
    put_u32(out, r + 4, RPC_SIGNATURE)?;
    put_u32(out, r + 8, rpc_len as u32)?;
    put_u32(out, r + 12, function)?;
    put_u32(out, r + 16, 0xffff_ffff)?;
    put_u32(out, r + 20, 0xffff_ffff)?;
    let body = r + RPC_HDR_BYTES;
    out.get_mut(body..body.checked_add(payload.len())?)?
        .copy_from_slice(payload); // panic-audit: guarded(range is body to body plus payload len so lengths match)
    let mut csum = 0u64;
    let mut o = 0usize;
    while o < len {
        csum ^= u64::from_le_bytes(out.get(o..o + 8)?.try_into().ok()?);
        o += 8;
    }
    put_u32(out, 0x20, ((csum >> 32) as u32) ^ (csum as u32))?;
    Some(len)
}

/// Header of one received element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecvHeader {
    pub elem_count: u32,
    pub function: u32,
    pub rpc_result: u32,
    pub rpc_len: u32,
}

pub fn parse_msg_element(buf: &[u8]) -> Option<RecvHeader> {
    let r = ELEM_HDR_BYTES;
    if get_u32(buf, r)? != RPC_VERSION || get_u32(buf, r + 4)? != RPC_SIGNATURE {
        return None;
    }
    Some(RecvHeader {
        elem_count: get_u32(buf, 0x28)?,
        function: get_u32(buf, r + 12)?,
        rpc_result: get_u32(buf, r + 16)?,
        rpc_len: get_u32(buf, r + 8)?,
    })
}

/// Registry keys nouveau always sends (`r535_registry_entries`): all DWORD = 1.
pub const REGISTRY_KEYS: [&[u8]; 3] = [
    b"RMSecBusResetEnable",
    b"RMForcePcieConfigSave",
    b"RMDevidCheckIgnore",
];

/// `PACKED_REGISTRY_TABLE` as built by nouveau `build_registry`: `{size, numEntries}` then 16-byte entries
/// `{nameOffset u32, type u8 (1 = DWORD), pad, data u32, length u32 (4)}` then the NUL-terminated key names.
pub fn nouveau_registry(out: &mut [u8]) -> Option<usize> {
    let n = REGISTRY_KEYS.len();
    let mut name_off = 8 + 16 * n;
    let total = name_off + REGISTRY_KEYS.iter().map(|k| k.len() + 1).sum::<usize>();
    if out.len() < total {
        return None;
    }
    out.get_mut(..total)?.fill(0);
    put_u32(out, 0, total as u32)?;
    put_u32(out, 4, n as u32)?;
    for (i, k) in REGISTRY_KEYS.iter().enumerate() {
        let e = 8 + 16 * i;
        put_u32(out, e, name_off as u32)?;
        *out.get_mut(e + 4)? = 1;
        put_u32(out, e + 8, 1)?;
        put_u32(out, e + 12, 4)?;
        out.get_mut(name_off..name_off + k.len())?
            .copy_from_slice(k); // panic-audit: guarded(range is name off to name off plus key len so lengths match)
        name_off += k.len() + 1;
    }
    Some(total)
}

/// `PACKED_REGISTRY_TABLE` with no entries (`size`, `numEntries`).
pub fn empty_registry(out: &mut [u8]) -> Option<usize> {
    if out.len() < 8 {
        return None;
    }
    put_u32(out, 0, 8)?;
    put_u32(out, 4, 0)?;
    Some(8)
}

#[cfg(test)]
mod tests {
    extern crate alloc;
    use super::*;
    use alloc::vec;

    #[test]
    fn short_buffers_and_offset_overflow_fail_closed() {
        // [V] Every writer returns None (never panics) when its target range
        // is short or the offset arithmetic would overflow.
        let mut tiny = [0u8; 7];
        assert_eq!(put_u32(&mut tiny, 5, 1), None);
        assert_eq!(put_u64(&mut tiny, 0, 1), None);
        assert_eq!(put_u32(&mut [0u8; 8], 4, 1), Some(()));
        assert_eq!(put_u64(&mut [0u8; 8], usize::MAX, 1), None);
        assert_eq!(put_u32(&mut [0u8; 8], usize::MAX - 3, 1), None);
        let info = SysInfo {
            bar0: 1,
            bar1: 2,
            bar2: 3,
            bus_dev_func: 4,
            max_user_va: 5,
            cfg_mirror_base: 6,
            cfg_mirror_size: 7,
            pci_device_id: 8,
            pci_sub_device_id: 9,
            pci_revision_id: 10,
        };
        assert_eq!(init_shm(&mut [0u8; PAGE], 0, 0x40000), None);
        assert_eq!(write_rmargs(&mut [0u8; RMARGS_BYTES - 1], 0, 1, 2, 3), None);
        assert_eq!(
            encode_system_info(&mut [0u8; SYSTEM_INFO_BYTES - 1], &info),
            None
        );
        assert_eq!(
            encode_cmd_element(&mut [0u8; PAGE], 1, FN_GSP_SET_SYSTEM_INFO, &[0; PAGE]),
            None
        );
        assert_eq!(nouveau_registry(&mut [0u8; 8]), None);
        assert_eq!(empty_registry(&mut [0u8; 7]), None);
    }

    #[test]
    fn registry_matches_nouveau_layout() {
        let mut b = vec![0u8; 256];
        let n = nouveau_registry(&mut b).unwrap();
        assert_eq!(n, 8 + 48 + 20 + 22 + 19);
        assert_eq!(u32::from_le_bytes(b[0..4].try_into().unwrap()) as usize, n);
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 3);
        assert_eq!(&b[56..75], b"RMSecBusResetEnable");
        assert_eq!(u32::from_le_bytes(b[8..12].try_into().unwrap()), 56);
        assert_eq!(b[12], 1);
        assert_eq!(u32::from_le_bytes(b[16..20].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(b[20..24].try_into().unwrap()), 4);
    }

    #[test]
    fn shm_geometry_matches_nouveau() {
        assert_eq!(shm_ptes(0x40000), (129, 0x1000));
        let mut shm = vec![0u8; 0x1000 + 2 * 0x40000];
        let (c, m, n) = init_shm(&mut shm, 0x1_0000_0000, 0x40000).unwrap();
        assert_eq!((c, m, n), (0x1000, 0x41000, 129));
        assert_eq!(
            u32::from_le_bytes(shm[c + 12..c + 16].try_into().unwrap()),
            63
        );
        assert_eq!(
            u64::from_le_bytes(shm[8..16].try_into().unwrap()),
            0x1_0000_1000
        );
    }

    #[test]
    fn element_roundtrip_and_checksum() {
        let mut b = vec![0u8; 0x1000];
        let n = encode_cmd_element(&mut b, 3, FN_GSP_SET_SYSTEM_INFO, &[1, 2, 3, 4]).unwrap();
        assert_eq!(n, 0x1000);
        let h = parse_msg_element(&b).unwrap();
        assert_eq!((h.function, h.elem_count, h.rpc_len), (72, 1, 36));
        let mut x = 0u64;
        for o in (0..n).step_by(8) {
            x ^= u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        }
        assert_eq!(
            ((x >> 32) as u32) ^ (x as u32),
            0,
            "checksum folds to zero over the element"
        );
    }

    #[test]
    fn sysinfo_and_rmargs_offsets() {
        let mut s = vec![0u8; SYSTEM_INFO_BYTES];
        encode_system_info(
            &mut s,
            &SysInfo {
                bar0: 1,
                bar1: 2,
                bar2: 3,
                bus_dev_func: 4,
                max_user_va: 5,
                cfg_mirror_base: 6,
                cfg_mirror_size: 7,
                pci_device_id: 8,
                pci_sub_device_id: 9,
                pci_revision_id: 10,
            },
        )
        .unwrap();
        assert_eq!(s[32], 4);
        assert_eq!(s[72], 5);
        assert_eq!(s[80], 6);
        assert_eq!(s[84], 7);
        assert_eq!((s[88], s[92], s[96]), (8, 9, 10));
        let mut a = vec![0u8; RMARGS_BYTES];
        write_rmargs(&mut a, 0x10, 129, 0x1000, 0x41000).unwrap();
        assert_eq!(u32::from_le_bytes(a[8..12].try_into().unwrap()), 129);
        assert_eq!(u64::from_le_bytes(a[24..32].try_into().unwrap()), 0x41000);
    }

    #[test]
    fn libos_entry_layout() {
        let mut t = vec![0u8; 4 * LIBOS_ENTRY_BYTES];
        write_libos_entry(&mut t, 0, b"LOGINIT", 0x1000, 0x10000).unwrap();
        assert_eq!(
            u64::from_le_bytes(t[0..8].try_into().unwrap()),
            0x4c4f47494e4954
        );
        assert_eq!((t[24], t[25]), (1, 1));
    }
}
