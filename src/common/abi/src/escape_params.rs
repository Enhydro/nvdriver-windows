//! Pure `\\.\NvAdminDevice` escape/ioctl parameter decoders and routing
//! decisions extracted from the kernel admin dispatcher (P-Muse-16).
//!
//! Every function here is total and panic-free on arbitrary bytes:
//! reads go through [`crate::le`] bounds-checked helpers and length
//! gates fail closed. The kernel keeps only the FFI/copy/marshal shell
//! (pool allocation, `MmCopyVirtualMemory`, GSP forwarding, klog) and
//! calls these with byte slices. Success-path bytes are identical to
//! the former inline kernel implementations; equivalence is pinned by
//! differential tests against transcriptions of the old inline logic
//! (`tests/escape_diff.rs`).

use crate::le::{u32_at, u64_at};
use crate::wddm::{NvAdminIoctlHeader, NvlEscapeHeader, NVL_ESC_HEADER_BYTES};
use crate::{NvStatus, RmControl, Wire};

/// `IOCTL_NV_ADMIN_READ_KLOG` (`0x08DE_00F0`); mirrors the kernel's
/// `klog` module constant of the same name/value.
pub const IOCTL_NV_ADMIN_READ_KLOG: u32 = 0x08DE_00F0;
/// `IOCTL_NV_ADMIN_CLEAR_KLOG` (`0x08DE_00F4`); mirrors the kernel's
/// `klog` module constant of the same name/value.
pub const IOCTL_NV_ADMIN_CLEAR_KLOG: u32 = 0x08DE_00F4;

/// Supported admin ioctls (METHOD_BUFFERED, low two bits clear).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminIoctlKind {
    Escape,
    EnumAdapters,
    ReadKlog,
    ClearKlog,
}

/// Classify an admin `DeviceIoControl` code. Returns `None` for any
/// code outside the supported set (including non-METHOD_BUFFERED
/// codes); the kernel completes those with `INVALID_DEVICE_REQUEST`.
pub const fn classify_admin_ioctl(ioctl: u32) -> Option<AdminIoctlKind> {
    match ioctl {
        crate::wddm::IOCTL_NV_ADMIN_ESCAPE => Some(AdminIoctlKind::Escape),
        crate::wddm::IOCTL_NV_ADMIN_ENUM_ADAPTERS => Some(AdminIoctlKind::EnumAdapters),
        IOCTL_NV_ADMIN_READ_KLOG => Some(AdminIoctlKind::ReadKlog),
        IOCTL_NV_ADMIN_CLEAR_KLOG => Some(AdminIoctlKind::ClearKlog),
        _ => None,
    }
}

/// Extract `(escape_id, sub_dispatch)` from an
/// `IOCTL_NV_ADMIN_ESCAPE` system buffer using the dispatch offsets:
/// escape id at `+0x1c`; the sub-dispatch word depends on the id
/// (`RM_CONTROL`/`RM_CONTROL_INLINE` read `+0x44` when the buffer is
/// at least `0x48` bytes; three other ids read `+0x48` when at least
/// `0x4c` bytes; everything else reads the signature word at `+0x0c`).
/// Buffers shorter than `0x3c` yield `(0, 0)`.
pub fn parse_admin_escape_id_sub(buf: &[u8]) -> (u32, u32) {
    if buf.len() < 0x3c {
        return (0, 0);
    }
    let eid = u32_at(buf, 0x1c).unwrap_or(0);
    let sub = match eid {
        0x0500_002b | 0x0500_0024 if buf.len() >= 0x48 => u32_at(buf, 0x44).unwrap_or(0),
        0x0500_0003 | 0x0500_0021 | 0x0500_002a if buf.len() >= 0x4c => {
            u32_at(buf, 0x48).unwrap_or(0)
        }
        _ => u32_at(buf, 0x0c).unwrap_or(0),
    };
    (eid, sub)
}

/// A validated `NVOS54` (RM_CONTROL escape) request:
/// `NvAdminIoctlHeader` prefix + `NvlEscapeHeader` + `RmControl`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvos54Request {
    /// Total validated buffer length (`SIZE + escape_size`).
    pub total: usize,
    /// Decoded `NvlEscapeHeader` (signature already verified).
    pub hdr: NvlEscapeHeader,
    /// Decoded `RmControl` payload header.
    pub req: RmControl,
}

impl Nvos54Request {
    /// Offset of the `RmControl` payload inside the escape buffer.
    pub const fn payload_off(self) -> usize {
        NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES
    }
}

/// Validate and decode an `NVOS54` escape buffer. Fails closed with
/// [`NvStatus::INVALID_ARGUMENT`] on any short buffer, undersized or
/// overlong `escape_size`, bad decode, or invalid escape signature.
/// Panic-free on arbitrary input (unlike the former inline kernel
/// slicing, which required a pre-validated minimum length).
pub fn parse_nvos54_request(buf: &[u8]) -> Result<Nvos54Request, NvStatus> {
    let invalid = || NvStatus::INVALID_ARGUMENT;
    let prefix_bytes = buf.get(..NvAdminIoctlHeader::SIZE).ok_or_else(invalid)?;
    let prefix = NvAdminIoctlHeader::decode(prefix_bytes).map_err(|_| invalid())?;
    let esc_len = prefix.escape_size as usize;
    let total = NvAdminIoctlHeader::SIZE
        .checked_add(esc_len)
        .ok_or_else(invalid)?;
    if esc_len < NVL_ESC_HEADER_BYTES + RmControl::SIZE || total > buf.len() {
        return Err(invalid());
    }
    let hdr_bytes = buf
        .get(NvAdminIoctlHeader::SIZE..NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES)
        .ok_or_else(invalid)?;
    let hdr = NvlEscapeHeader::decode(hdr_bytes).map_err(|_| invalid())?;
    if !hdr.is_valid_signature() {
        return Err(invalid());
    }
    let payload_off = NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES;
    let req_bytes = buf
        .get(payload_off..payload_off + RmControl::SIZE)
        .ok_or_else(invalid)?;
    let req = RmControl::decode(req_bytes).map_err(|_| invalid())?;
    Ok(Nvos54Request { total, hdr, req })
}

/// A user-pointer list header (`count` + `NvP64` pointer) carried by
/// the pointer-bearing get-info controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct PointerListParams {
    pub count: usize,
    pub ptr: u64,
}

fn pointer_list(count: u32, ptr: u64, max_count: usize) -> Option<PointerListParams> {
    let count = count as usize;
    if count > 0 && count <= max_count && ptr != 0 {
        Some(PointerListParams { count, ptr })
    } else {
        None
    }
}

/// `NV2080_CTRL_CMD_GR_GET_INFO` params: `+0x00 count`, `+0x08 ptr`,
/// at most 64 entries.
pub fn parse_gr_get_info_params(params: &[u8]) -> Option<PointerListParams> {
    pointer_list(
        u32_at(params, 0x00).unwrap_or(0),
        u64_at(params, 0x08).unwrap_or(0),
        64,
    )
}

/// `NV2080_CTRL_CMD_BUS_GET_INFO` params: `+0x00 count`, `+0x08 ptr`,
/// at most 52 entries.
pub fn parse_bus_get_info_params(params: &[u8]) -> Option<PointerListParams> {
    pointer_list(
        u32_at(params, 0x00).unwrap_or(0),
        u64_at(params, 0x08).unwrap_or(0),
        52,
    )
}

/// `NV2080_CTRL_CMD_CLK_GET_INFO` params: `+0x04 count`, `+0x08 ptr`,
/// at most 32 entries.
pub fn parse_clk_get_info_params(params: &[u8]) -> Option<PointerListParams> {
    pointer_list(
        u32_at(params, 0x04).unwrap_or(0),
        u64_at(params, 0x08).unwrap_or(0),
        32,
    )
}

/// `NV2080_CTRL_CMD_CLK_GET_INFO` (`0x2080_1002`).
pub const CMD_CLK_GET_INFO: u32 = 0x2080_1002;

/// Returns true when `buf` is an NVIDIA `NvlEscapeHeader` packet carrying
/// `NV2080_CTRL_CMD_CLK_GET_INFO` under `RM_CONTROL` (`0x0500_0024`) or
/// `RM_CONTROL_INLINE` (`0x0500_002b`).
///
/// The pointer-bearing CLK reply has no validated live-forward shape yet,
/// so the KMD escape DDI uses this read-only predicate to refuse the
/// control fail-closed before any marshaling or write (caller buffer
/// untouched, telemetry spec §6/T4). Total on arbitrary bytes.
pub fn is_clk_get_info_escape(buf: &[u8]) -> bool {
    if buf.len() < 0x3c || u32_at(buf, 0).unwrap_or(0) != crate::wddm::NVL_ESC_SIGNATURE {
        return false;
    }
    let eid = u32_at(buf, 0x10).unwrap_or(0);
    let cmd = u32_at(buf, 0x38).unwrap_or(0);
    matches!(
        eid,
        crate::wddm::esc_id::RM_CONTROL | crate::wddm::esc_id::RM_CONTROL_INLINE
    ) && cmd == CMD_CLK_GET_INFO
}

/// `NV2080_CTRL_BUS_GET_INFO_V2_PARAMS` size: 4-byte list size plus
/// 52 8-byte `(index, value)` entries = 420 bytes (`0x1a4`).
pub const BUS_GET_INFO_V2_SIZE: usize = 4 + 52 * 8;

/// Zero `buf` and write the entry count at `+0x00`. Returns `false`
/// without touching `buf` when `buf` cannot hold the count field.
pub fn build_bus_get_info_v2(buf: &mut [u8], count: u32) -> bool {
    if buf.len() < 4 {
        return false;
    }
    buf.fill(0);
    if let Some(slot) = buf.get_mut(0..4) {
        slot.copy_from_slice(&count.to_le_bytes());
        true
    } else {
        false
    }
}

/// Patch zero-valued bus-info entries in a V2 reply buffer in place:
/// index `0x0d` becomes `0x0001_0000` (link width class) and index
/// `0x0f` becomes `pci_bus`. Entries are `(u32 index, u32 value)`
/// pairs starting at `+0x04`, bounded by the buffer length and the
/// count field at `+0x00`. Total on any buffer length.
pub fn patch_bus_get_info_v2(buf: &mut [u8], pci_bus: u32) {
    if buf.len() < 4 {
        return;
    }
    let cnt = u32_at(buf, 0).unwrap_or(0) as usize;
    let max_items = (buf.len() - 4) / 8;
    let mut i = 0usize;
    while i < cnt.min(max_items) {
        let base = 4 + i * 8;
        let (idx, val) = match (u32_at(buf, base), u32_at(buf, base + 4)) {
            (Some(idx), Some(val)) => (idx, val),
            _ => {
                i += 1;
                continue;
            }
        };
        let patched = if idx == 0x0d && val == 0 {
            Some(0x0001_0000u32)
        } else if idx == 0x0f && val == 0 {
            Some(pci_bus)
        } else {
            None
        };
        if let Some(value) = patched {
            if let Some(slot) = buf.get_mut(base + 4..base + 8) {
                slot.copy_from_slice(&value.to_le_bytes());
            }
        }
        i += 1;
    }
}

/// Pointers inside `NV0000_CTRL_CMD_*` string-reply params
/// (`NV0000_CTRL_CMD_SYSTEM_GET_DRIVER_VERSION`-family layout:
/// driver/version/title user buffers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Nv0000StringPtrs {
    pub driver: u64,
    pub version: u64,
    pub title: u64,
}

/// Read the three string destination pointers at `+0x08/+0x10/+0x18`
/// (missing bytes read as 0, which the caller treats as "skip").
pub fn parse_nv0000_string_ptrs(params: &[u8]) -> Nv0000StringPtrs {
    Nv0000StringPtrs {
        driver: u64_at(params, 0x08).unwrap_or(0),
        version: u64_at(params, 0x10).unwrap_or(0),
        title: u64_at(params, 0x18).unwrap_or(0),
    }
}

/// Read the product-name destination pointer at `+0x10`
/// (`NV0000_CTRL_CMD_GPU_GET_LAPTOP_APERTURE_SIZE`-family/error-string
/// layout used by the admin handler).
pub fn parse_nv0000_name_ptr(params: &[u8]) -> u64 {
    u64_at(params, 0x10).unwrap_or(0)
}

/// Model clock (kHz) reported for a `NV2080_CTRL_CLK_INFO` domain:
/// memory domains report GDDR7 MCLK, GPC/SYS domains the fabric
/// clock, everything else the default engine clock.
pub const fn clk_freq_khz_for_domain(domain: u32) -> u32 {
    match domain {
        0x0000_0020 | 0x0000_0040 => 14_000_000,
        0x0000_0001 | 0x0000_0080 | 0x0001_0000 => 2_407_000,
        _ => 1_500_000,
    }
}

/// Write the actual/target frequencies (`+0x08` and `+0x0c`) of one
/// 28-byte `NV2080_CTRL_CLK_INFO` entry. No-op when `entry` is too
/// short to hold both fields.
pub fn write_clk_entry_freqs(entry: &mut [u8], freq_khz: u32) {
    if let Some(slot) = entry.get_mut(0x08..0x0c) {
        slot.copy_from_slice(&freq_khz.to_le_bytes());
    }
    if let Some(slot) = entry.get_mut(0x0c..0x10) {
        slot.copy_from_slice(&freq_khz.to_le_bytes());
    }
}

/// Pointer-based root-allocation reply targets
/// (`RM_ALLOC_NVOS21`/`RM_ALLOC_WITH_RIGHTS` escapes): the class id,
/// the new handle slot, and the user `pAllocParms` pointer the
/// allocated `h_client` is written back through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct AllocReplyTargets {
    /// Class id at `+0x48`.
    pub class_id: u32,
    /// New-handle field at `+0x44`.
    pub h_new: u32,
    /// User pointer at `+0x4c` (receives `h_new` on success).
    pub p_alloc: u64,
}

/// Read the alloc-reply target fields (missing bytes read as 0,
/// which the caller treats as "do not write back").
pub fn parse_alloc_reply_targets(buf: &[u8]) -> AllocReplyTargets {
    AllocReplyTargets {
        class_id: u32_at(buf, 0x48).unwrap_or(0),
        h_new: u32_at(buf, 0x44).unwrap_or(0),
        p_alloc: u64_at(buf, 0x4c).unwrap_or(0),
    }
}

/// Controls the admin handler always answers locally (CPU-side
/// semantics), never forwarding to live GSP-RM: timer correlation,
/// virtualization mode, and GPU ID.
pub const fn is_local_first_cmd(cmd: u32) -> bool {
    matches!(cmd, 0x2080_0406 | 0x0080_0289 | 0x2080_0142)
}

/// Whether `cmd` belongs to a family the admin handler may forward
/// to live GSP-RM (`NV0080`/`NV2080` control families).
pub const fn cmd_family_gsp_eligible(cmd: u32) -> bool {
    matches!(cmd >> 16, 0x0080 | 0x2080)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn layout_constants() {
        assert_eq!(size_of::<PointerListParams>(), 16);
        assert_eq!(offset_of!(PointerListParams, count), 0);
        assert_eq!(offset_of!(PointerListParams, ptr), 8);
        assert_eq!(size_of::<Nv0000StringPtrs>(), 24);
        assert_eq!(offset_of!(Nv0000StringPtrs, driver), 0);
        assert_eq!(offset_of!(Nv0000StringPtrs, version), 8);
        assert_eq!(offset_of!(Nv0000StringPtrs, title), 16);
        assert_eq!(size_of::<AllocReplyTargets>(), 16);
        assert_eq!(offset_of!(AllocReplyTargets, class_id), 0);
        assert_eq!(offset_of!(AllocReplyTargets, h_new), 4);
        assert_eq!(offset_of!(AllocReplyTargets, p_alloc), 8);
        assert_eq!(BUS_GET_INFO_V2_SIZE, 420);
        assert_eq!(BUS_GET_INFO_V2_SIZE, 0x1a4);
    }

    #[test]
    fn ioctl_classification_exact() {
        assert_eq!(
            classify_admin_ioctl(0x08DE_0008),
            Some(AdminIoctlKind::Escape)
        );
        assert_eq!(
            classify_admin_ioctl(0x08DE_0004),
            Some(AdminIoctlKind::EnumAdapters)
        );
        assert_eq!(
            classify_admin_ioctl(0x08DE_00F0),
            Some(AdminIoctlKind::ReadKlog)
        );
        assert_eq!(
            classify_admin_ioctl(0x08DE_00F4),
            Some(AdminIoctlKind::ClearKlog)
        );
        assert_eq!(classify_admin_ioctl(0x08DE_0009), None);
        assert_eq!(classify_admin_ioctl(0), None);
        assert_eq!(classify_admin_ioctl(u32::MAX), None);
    }

    #[test]
    fn clk_domain_mapping() {
        assert_eq!(clk_freq_khz_for_domain(0x20), 14_000_000);
        assert_eq!(clk_freq_khz_for_domain(0x40), 14_000_000);
        assert_eq!(clk_freq_khz_for_domain(0x01), 2_407_000);
        assert_eq!(clk_freq_khz_for_domain(0x80), 2_407_000);
        assert_eq!(clk_freq_khz_for_domain(0x1_0000), 2_407_000);
        assert_eq!(clk_freq_khz_for_domain(0), 1_500_000);
        assert_eq!(clk_freq_khz_for_domain(u32::MAX), 1_500_000);
    }

    #[test]
    fn routing_predicates() {
        assert!(is_local_first_cmd(0x2080_0406));
        assert!(is_local_first_cmd(0x0080_0289));
        assert!(is_local_first_cmd(0x2080_0142));
        assert!(!is_local_first_cmd(0x2080_0407));
        assert!(cmd_family_gsp_eligible(0x0080_0000));
        assert!(cmd_family_gsp_eligible(0x2080_FFFF));
        assert!(!cmd_family_gsp_eligible(0x0000_0101));
        assert!(!cmd_family_gsp_eligible(0x2081_0000));
    }
}
