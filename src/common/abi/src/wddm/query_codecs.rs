use super::wire_helpers::{put_bytes, put_u32};
use crate::{check, checked_read, le, Wire, WireError};

/// User-mode driver client family tagging `CreateAllocation` / `CreateContext` private driver data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum UmdClientKind {
    Direct3D9 = 1,
    Direct3D11 = 2,
    Direct3D12 = 3,
    Vulkan = 4,
    OpenGl = 5,
    Cuda = 6,
    Nvenc = 7,
}

/// Clean-room UMD `CreateAllocation` private driver data codec (`0x28` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdPrivateAllocData {
    pub magic: u32,
    pub umd_kind: u32,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub format: u32,
    pub flags: u32,
    pub prefer_vram: u32,
}

impl Wire for UmdPrivateAllocData {
    const SIZE: usize = 0x28;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            magic: rd(0x00)?,
            umd_kind: rd(0x04)?,
            size_bytes: checked_read(le::u64_at(bytes, 0x08), bytes, Self::SIZE)?,
            width: rd(0x10)?,
            height: rd(0x14)?,
            pitch: rd(0x18)?,
            format: rd(0x1c)?,
            flags: rd(0x20)?,
            prefer_vram: rd(0x24)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.magic.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.umd_kind.to_le_bytes());
        bytes[0x08..0x10].copy_from_slice(&self.size_bytes.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.width.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self.height.to_le_bytes());
        bytes[0x18..0x1c].copy_from_slice(&self.pitch.to_le_bytes());
        bytes[0x1c..0x20].copy_from_slice(&self.format.to_le_bytes());
        bytes[0x20..0x24].copy_from_slice(&self.flags.to_le_bytes());
        bytes[0x24..0x28].copy_from_slice(&self.prefer_vram.to_le_bytes());
        Ok(())
    }
}

/// Exact WDK `DXGK_GPUMMUCAPS` (`DXGKQAITYPE_GPUMMUCAPS = 13`, `0x18` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct QueryGpuMmuCaps {
    /// `+0x00`: `ReadOnlyMemorySupported (0x1) | CacheCoherentMemorySupported (0x10)`
    pub flags: u32,
    /// `+0x04`: `DXGK_PAGETABLEUPDATEMODE` (`0` = `CPU_VIRTUAL`)
    pub page_table_update_mode: u32,
    /// `+0x08`: `VirtualAddressBitCount` (`48` for 4-level 4 KiB paging)
    pub va_bit_count: u32,
    /// `+0x0c`: `LeafPageTableSizeFor64KPagesInBytes` (`0x1000`)
    pub leaf_page_table_size_64k: u32,
    /// `+0x10`: `PageTableLevelCount` (`4`)
    pub page_table_level_count: u32,
    /// `+0x14`: `LegacyBehaviors`
    pub legacy_behaviors: u32,
}

impl Wire for QueryGpuMmuCaps {
    const SIZE: usize = 0x18;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            flags: rd(0x00)?,
            page_table_update_mode: rd(0x04)?,
            va_bit_count: rd(0x08)?,
            leaf_page_table_size_64k: rd(0x0c)?,
            page_table_level_count: rd(0x10)?,
            legacy_behaviors: rd(0x14)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        let vals = [
            self.flags,
            self.page_table_update_mode,
            self.va_bit_count,
            self.leaf_page_table_size_64k,
            self.page_table_level_count,
            self.legacy_behaviors,
        ];
        for (i, v) in vals.iter().enumerate() {
            put_u32(bytes, i * 4, *v, Self::SIZE)?;
        }
        Ok(())
    }
}

/// Historical driver-version payload shape retained for source compatibility.
/// The `KMD_GET_DRIVER_VERSION` alias dispatches to the VRAM handler today.
/// Use `KmdAdapterInfo` to obtain the version and branch from the current driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdDriverVersion {
    pub branch_major: u32,
    pub branch_minor: u32,
    pub wddm_version: u32,
    pub flags: u32,
    pub driver_string: [u8; 20],
}

impl Wire for KmdDriverVersion {
    const SIZE: usize = 0x24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            branch_major: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            branch_minor: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            wddm_version: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            driver_string: checked_read(le::bytes_at::<20>(bytes, 0x10), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.branch_major.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.branch_minor.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.wddm_version.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.flags.to_le_bytes());
        put_bytes(bytes, 0x10, &self.driver_string, Self::SIZE)?;
        Ok(())
    }
}

/// `0x0100002b` (`KMD_GET_PCI_LOCATION`, `0x54` total = `0x30` header + `0x24` payload).
/// The RM handler writes domain/bus/device at payload offsets `0x0c/0x10/0x14`; other bytes
/// remain raw because their meanings are not established by the handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdPciLocation {
    pub reserved_before_location: [u8; 0x0c],
    pub domain: u32,
    pub bus: u32,
    pub device: u32,
    pub reserved_after_location: [u8; 0x0c],
}

impl Wire for KmdPciLocation {
    const SIZE: usize = 0x24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            reserved_before_location: checked_read(
                le::bytes_at::<12>(bytes, 0),
                bytes,
                Self::SIZE,
            )?,
            domain: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            bus: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            device: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
            reserved_after_location: checked_read(
                le::bytes_at::<12>(bytes, 0x18),
                bytes,
                Self::SIZE,
            )?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_bytes(bytes, 0, &self.reserved_before_location, Self::SIZE)?;
        bytes[0x0c..0x10].copy_from_slice(&self.domain.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.bus.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self.device.to_le_bytes());
        put_bytes(bytes, 0x18, &self.reserved_after_location, Self::SIZE)?;
        Ok(())
    }
}

/// `0x01000080` (`KMD_QUERY_REBAR_STATE`, `0x34` total = `0x30` header + `0x04` payload).
/// `state` preserves the raw handler value; the meaning of values beyond the observed `1` is unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdRebarState {
    pub state: u32,
}

/// `0x01000046` (`KMD_QUERY_FEATURE_MASK`, 0x3c-byte escape payload is 0x0c bytes).
/// The RM handler reads/writes only the first dword as a feature mask; remaining bytes are raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdFeatureMask {
    pub mask: u32,
    pub reserved: [u32; 2],
}

impl Wire for KmdFeatureMask {
    const SIZE: usize = 0x0c;
    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            mask: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            reserved: [
                checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            ],
        })
    }
    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0..4].copy_from_slice(&self.mask.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.reserved[0].to_le_bytes());
        bytes[8..12].copy_from_slice(&self.reserved[1].to_le_bytes());
        Ok(())
    }
}

macro_rules! one_dword_query_wire {
    ($name:ident, $field:ident, $escape:literal) => {
        #[doc = concat!("`", $escape, "` one-dword query result payload; remaining escape behavior is documented at the handler.")]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(C)]
        pub struct $name { pub $field: u32 }
        impl Wire for $name {
            const SIZE: usize = 4;
            fn decode(bytes: &[u8]) -> Result<Self, WireError> {
                check(bytes, Self::SIZE)?;
                Ok(Self { $field: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)? })
            }
            fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
                check(bytes, Self::SIZE)?;
                bytes[..4].copy_from_slice(&self.$field.to_le_bytes());
                Ok(())
            }
        }
    };
}

one_dword_query_wire!(KmdWddmCaps, caps_mask, "KMD_QUERY_WDDM_CAPS");
one_dword_query_wire!(KmdCudaApiVersion, api_version, "KMD_CUDA_GET_API_VERSION");

/// Reply for `KMD_CUDA_QUERY_UVA_RANGE`. The handler returns a 21-byte payload
/// for the 0x45-byte packet, zeroing the four reserved bytes. It consumes no
/// payload fields as input. The endpoints are raw driver-reported GPU VAs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdCudaUvaRange {
    pub valid: u8,
    pub(super) reserved: [u8; 4],
    pub(super) va_start_le: [u8; 8],
    pub(super) va_end_le: [u8; 8],
}

impl KmdCudaUvaRange {
    pub const fn va_start(&self) -> u64 {
        u64::from_le_bytes(self.va_start_le)
    }

    pub const fn va_end(&self) -> u64 {
        u64::from_le_bytes(self.va_end_le)
    }
}

impl Wire for KmdCudaUvaRange {
    const SIZE: usize = 0x15;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            valid: checked_read(le::u8_at(bytes, 0), bytes, Self::SIZE)?,
            reserved: checked_read(le::bytes_at::<4>(bytes, 1), bytes, Self::SIZE)?,
            va_start_le: checked_read(le::bytes_at::<8>(bytes, 5), bytes, Self::SIZE)?,
            va_end_le: checked_read(le::bytes_at::<8>(bytes, 13), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0] = self.valid;
        put_bytes(bytes, 1, &self.reserved, Self::SIZE)?;
        put_bytes(bytes, 5, &self.va_start_le, Self::SIZE)?;
        put_bytes(bytes, 13, &self.va_end_le, Self::SIZE)?;
        Ok(())
    }
}

impl Wire for KmdRebarState {
    const SIZE: usize = 0x04;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            state: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[..4].copy_from_slice(&self.state.to_le_bytes());
        Ok(())
    }
}
