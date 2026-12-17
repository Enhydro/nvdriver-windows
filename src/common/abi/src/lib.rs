//! Clean-room Windows WDDM and NVIDIA RM wire layouts (`nv-win-abi`).
//! Mirrors `nvdriver/src/common/abi` (`nv-rs-abi`): `#![no_std]`, `#![forbid(unsafe_code)]`.
//! Pointer-shaped fields are opaque integers; codecs never dereference caller addresses.
#![no_std]
#![forbid(unsafe_code)]

pub mod escape_params;
pub mod le;
pub mod rm_display_ctrl;
pub mod rm_intr_table;
pub mod rpc_reply;
pub mod umd_submit;
pub mod user_range;
pub mod wddm;
pub mod wddm_args;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Length { expected: usize, actual: usize },
}

pub trait Wire: Sized {
    const SIZE: usize;
    fn decode(bytes: &[u8]) -> Result<Self, WireError>;
    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError>;
}

pub(crate) fn check(bytes: &[u8], expected: usize) -> Result<(), WireError> {
    if bytes.len() == expected {
        Ok(())
    } else {
        Err(WireError::Length {
            expected,
            actual: bytes.len(),
        })
    }
}

/// Map a bounds-checked [`le`] read miss to the decoder's length error.
///
/// Decoders call [`check`] first, so a miss is an internal invariant break;
/// it reports the same `WireError::Length` payload as a size mismatch and
/// never panics (`panic = "abort"` in the kernel).
pub(crate) fn checked_read<T>(
    value: Option<T>,
    bytes: &[u8],
    expected: usize,
) -> Result<T, WireError> {
    value.ok_or(WireError::Length {
        expected,
        actual: bytes.len(),
    })
}

/// NVIDIA RM status codes (aligned 1:1 with `nv-rs-abi::NvStatus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct NvStatus(pub u32);

impl NvStatus {
    pub const OK: Self = Self(0);
    pub const INSUFFICIENT_RESOURCES: Self = Self(0x1a);
    pub const INVALID_CLIENT: Self = Self(0x1d);
    pub const INVALID_ARGUMENT: Self = Self(0x1f);
    pub const INVALID_CLASS: Self = Self(0x22);
    pub const INVALID_DATA: Self = Self(0x25);
    pub const INVALID_LOCK_STATE: Self = Self(0x2f);
    pub const INVALID_OBJECT_HANDLE: Self = Self(0x33);
    pub const OBJECT_NOT_FOUND: Self = Self(0x39);
    pub const NOT_SUPPORTED: Self = Self(0x56);
    pub const STATE_IN_USE: Self = Self(0x63);
    pub const TIMEOUT: Self = Self(0x65);
}

/// Windows NT kernel `NTSTATUS` values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct NtStatus(pub i32);

impl NtStatus {
    pub const SUCCESS: Self = Self(0x0000_0000_u32 as i32);
    pub const PENDING: Self = Self(0x0000_0103_u32 as i32);
    pub const UNSUCCESSFUL: Self = Self(0xC000_0001_u32 as i32);
    pub const NOT_IMPLEMENTED: Self = Self(0xC000_0002_u32 as i32);
    /// `STATUS_INVALID_HANDLE` (0xC0000008). Numeric pinned by Microsoft
    /// Learn MS-ERREF "NTSTATUS Values" (CC BY 4.0):
    /// <https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-erref/596a1078-e883-4972-9bbc-49e60bebca55>
    /// Returned for an unresolved DXGK handle per the public
    /// `DXGKCB_GETHANDLEDATA` contract (NULL callback return: dxgkrnl
    /// could not resolve the caller handle). DDI contract: a NULL return
    /// from `DxgkCbGetHandleData`, `DxgkCbGetHandleParent`, or an
    /// unexpected NULL from `DxgkCbEnumHandleChildren` requires the
    /// current DDI to fail with `STATUS_INVALID_HANDLE`.
    pub const INVALID_HANDLE: Self = Self(0xC000_0008_u32 as i32);
    pub const INVALID_PARAMETER: Self = Self(0xC000_000D_u32 as i32);
    pub const NO_SUCH_DEVICE: Self = Self(0xC000_000E_u32 as i32);
    pub const INVALID_DEVICE_REQUEST: Self = Self(0xC000_0010_u32 as i32);
    pub const BUFFER_TOO_SMALL: Self = Self(0xC000_0023_u32 as i32);
    pub const REVISION_MISMATCH: Self = Self(0xC000_0059_u32 as i32);
    pub const INSUFFICIENT_RESOURCES: Self = Self(0xC000_009A_u32 as i32);
    pub const NOT_SUPPORTED: Self = Self(0xC000_00BB_u32 as i32);
    pub const DEVICE_REMOVED: Self = Self(0xC000_02B6_u32 as i32);
    /// `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` (Monitor facility):
    /// no descriptor data at the specified (offset, size) [D].
    /// Numeric pinned by MS-ERREF (0xC01D0008) and the WinSDK
    /// generated ntstatus.h (microsoft/win32metadata), accessed
    /// 2026-12-12. The previous in-repo value 0xC0262507 is
    /// ERROR_GRAPHICS_PVP_DISPLAY_DEVICE_NOT_ATTACHED_TO_DESKTOP
    /// (Win32), not this NTSTATUS — G5-7 F1.
    pub const MONITOR_NO_MORE_DESCRIPTOR_DATA: Self = Self(0xC01D_0008_u32 as i32);

    pub const fn is_success(self) -> bool {
        self.0 >= 0
    }

    pub const fn raw(self) -> i32 {
        self.0
    }

    pub const fn from_nv_status(status: NvStatus) -> Self {
        match status {
            NvStatus::OK => Self::SUCCESS,
            NvStatus::INSUFFICIENT_RESOURCES => Self::INSUFFICIENT_RESOURCES,
            NvStatus::INVALID_ARGUMENT
            | NvStatus::INVALID_CLASS
            | NvStatus::INVALID_CLIENT
            | NvStatus::INVALID_OBJECT_HANDLE => Self::INVALID_PARAMETER,
            NvStatus::NOT_SUPPORTED => Self::NOT_SUPPORTED,
            _ => Self::UNSUCCESSFUL,
        }
    }
}

/// Windows target driver version string (aligned with 621.47 R620 primary baseline).
pub const DRIVER_VERSION: &[u8] = b"621.47";

/// PCI location and device identity (layout-compatible with `nv-rs-abi::PciInfo`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct PciInfo {
    pub domain: u32,
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub vendor_id: u16,
    pub device_id: u16,
}

impl Wire for PciInfo {
    const SIZE: usize = 12;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            domain: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            bus: checked_read(le::u8_at(bytes, 4), bytes, Self::SIZE)?,
            slot: checked_read(le::u8_at(bytes, 5), bytes, Self::SIZE)?,
            function: checked_read(le::u8_at(bytes, 6), bytes, Self::SIZE)?,
            vendor_id: checked_read(le::u16_at(bytes, 8), bytes, Self::SIZE)?,
            device_id: checked_read(le::u16_at(bytes, 10), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.domain.to_le_bytes());
        bytes[4] = self.bus;
        bytes[5] = self.slot;
        bytes[6] = self.function;
        bytes[8..10].copy_from_slice(&self.vendor_id.to_le_bytes());
        bytes[10..12].copy_from_slice(&self.device_id.to_le_bytes());
        Ok(())
    }
}

/// RM control parameter block (32 bytes, layout-compatible with `nv-rs-abi::RmControl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmControl {
    pub h_client: u32,
    pub h_object: u32,
    pub cmd: u32,
    pub flags: u32,
    pub params: u64,
    pub params_size: u32,
    pub status: u32,
}

impl Wire for RmControl {
    const SIZE: usize = 32;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_object: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            cmd: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
            params: checked_read(le::u64_at(bytes, 16), bytes, Self::SIZE)?,
            params_size: checked_read(le::u32_at(bytes, 24), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 28), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_object.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.cmd.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.flags.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.params.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.params_size.to_le_bytes());
        bytes[28..32].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// RM allocation parameter block (48 bytes, layout-compatible with `nv-rs-abi::RmAlloc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmAlloc {
    pub h_root: u32,
    pub h_parent: u32,
    pub h_new: u32,
    pub class: u32,
    pub params: u64,
    pub rights: u64,
    pub params_size: u32,
    pub flags: u32,
    pub status: u32,
}

impl Wire for RmAlloc {
    const SIZE: usize = 48;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_parent: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            h_new: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            class: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
            params: checked_read(le::u64_at(bytes, 16), bytes, Self::SIZE)?,
            rights: checked_read(le::u64_at(bytes, 24), bytes, Self::SIZE)?,
            params_size: checked_read(le::u32_at(bytes, 32), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 36), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 40), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.h_root.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_parent.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.h_new.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.class.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.params.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.rights.to_le_bytes());
        bytes[32..36].copy_from_slice(&self.params_size.to_le_bytes());
        bytes[36..40].copy_from_slice(&self.flags.to_le_bytes());
        bytes[40..44].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// RM free parameter block (16 bytes, layout-compatible with `nv-rs-abi::RmFree`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmFree {
    pub h_root: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub status: u32,
}

impl Wire for RmFree {
    const SIZE: usize = 16;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_parent: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            h_object: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.h_root.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_parent.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.h_object.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    #[test]
    fn monitor_no_more_descriptor_data_numeric_pinned() {
        // [V] G5-7 F1: MS-ERREF 2.3.1 + WinSDK ntstatus.h both pin
        // 0xC01D0008 (accessed 2026-12-12).
        assert_eq!(
            NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.raw(),
            0xC01D_0008_u32 as i32
        );
        assert!(!NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.is_success());
    }

    #[test]
    fn rm_wire_layouts_match_nvdriver() {
        assert_eq!(size_of::<PciInfo>(), 12);
        assert_eq!(align_of::<PciInfo>(), 4);
        assert_eq!(offset_of!(PciInfo, domain), 0);
        assert_eq!(offset_of!(PciInfo, bus), 4);
        assert_eq!(offset_of!(PciInfo, slot), 5);
        assert_eq!(offset_of!(PciInfo, function), 6);
        assert_eq!(offset_of!(PciInfo, vendor_id), 8);
        assert_eq!(offset_of!(PciInfo, device_id), 10);

        assert_eq!(size_of::<RmControl>(), 32);
        assert_eq!(align_of::<RmControl>(), 8);
        assert_eq!(offset_of!(RmControl, h_client), 0);
        assert_eq!(offset_of!(RmControl, h_object), 4);
        assert_eq!(offset_of!(RmControl, cmd), 8);
        assert_eq!(offset_of!(RmControl, flags), 12);
        assert_eq!(offset_of!(RmControl, params), 16);
        assert_eq!(offset_of!(RmControl, params_size), 24);
        assert_eq!(offset_of!(RmControl, status), 28);

        assert_eq!(size_of::<RmAlloc>(), 48);
        assert_eq!(align_of::<RmAlloc>(), 8);
        assert_eq!(offset_of!(RmAlloc, h_root), 0);
        assert_eq!(offset_of!(RmAlloc, h_parent), 4);
        assert_eq!(offset_of!(RmAlloc, h_new), 8);
        assert_eq!(offset_of!(RmAlloc, class), 12);
        assert_eq!(offset_of!(RmAlloc, params), 16);
        assert_eq!(offset_of!(RmAlloc, rights), 24);
        assert_eq!(offset_of!(RmAlloc, params_size), 32);
        assert_eq!(offset_of!(RmAlloc, flags), 36);
        assert_eq!(offset_of!(RmAlloc, status), 40);

        assert_eq!(size_of::<RmFree>(), 16);
        assert_eq!(align_of::<RmFree>(), 4);
        assert_eq!(offset_of!(RmFree, h_root), 0);
        assert_eq!(offset_of!(RmFree, h_parent), 4);
        assert_eq!(offset_of!(RmFree, h_object), 8);
        assert_eq!(offset_of!(RmFree, status), 12);
    }

    #[test]
    fn roundtrip_and_status_mapping() {
        assert!(NtStatus::SUCCESS.is_success());
        assert!(!NtStatus::INVALID_PARAMETER.is_success());
        assert!(!NtStatus::INVALID_HANDLE.is_success());
        assert_eq!(NtStatus::INVALID_HANDLE.raw(), 0xC000_0008_u32 as i32);
        assert_eq!(NtStatus::from_nv_status(NvStatus::OK), NtStatus::SUCCESS);
        assert_eq!(
            NtStatus::from_nv_status(NvStatus::NOT_SUPPORTED),
            NtStatus::NOT_SUPPORTED
        );

        assert!(PciInfo::decode(&[0; 11]).is_err());
        let pci = PciInfo {
            domain: 0,
            bus: 1,
            slot: 0,
            function: 0,
            vendor_id: 0x10de,
            device_id: 0x2b85,
        };
        let mut buf = [0u8; PciInfo::SIZE];
        pci.encode(&mut buf).unwrap();
        assert_eq!(PciInfo::decode(&buf).unwrap(), pci);

        let mut cbuf = [0u8; RmControl::SIZE];
        let ctrl = RmControl::decode(&[0x5a; RmControl::SIZE]).unwrap();
        ctrl.encode(&mut cbuf).unwrap();
        assert_eq!(RmControl::decode(&cbuf).unwrap(), ctrl);
    }
}
