use crate::{check, checked_read, le, Wire, WireError};

/// REA-verified `DXGKDDI_INTERFACE_VERSION_*` constants accepted by `displib!DxgkInitialize`.
pub const DXGKDDI_INTERFACE_VERSION_WDDM2_0: u32 = 0x5023;
pub const DXGKDDI_INTERFACE_VERSION_WDDM2_4: u32 = 0x9006;
pub const DXGKDDI_INTERFACE_VERSION_WDDM2_5: u32 = 0xA00B;
pub const DXGKDDI_INTERFACE_VERSION_WDDM2_6: u32 = 0xB004;
pub const DXGKDDI_INTERFACE_VERSION_WDDM2_7: u32 = 0xB004;
pub const DXGKDDI_INTERFACE_VERSION_WDDM3_0: u32 = 0xE003;
pub const DXGKDDI_INTERFACE_VERSION_WDDM3_1: u32 = 0xF003;
pub const DXGKDDI_INTERFACE_VERSION_WDDM3_2: u32 = 0x10004;
pub const DXGKDDI_INTERFACE_VERSION_WDDM3_3: u32 = 0x11007;

/// Exact `sizeof(DRIVER_INITIALIZATION_DATA)` zeroed and passed by `621.47` `nvlddmkm.sys`.
pub const DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_3: usize = 0x608;

/// Internal IOCTLs sent to `\Device\DxgKrnl` by `displib!DxgkInitialize` (`0x1400e285c`/`0x1400e2c5e`)
/// to retrieve the 8-byte `pfnDxgkInitialize` kernel function pointer.
pub const IOCTL_DXGK_INITIALIZE_V1: u32 = 0x0023_003F;
pub const IOCTL_DXGK_INITIALIZE_V2: u32 = 0x0023_0047;

/// Checks `version` against the exact whitelist verified in `displib!DxgkInitialize` (`0x1400e2b6c..0x1400e2c14`).
pub const fn is_supported_dxgk_interface_version(version: u32) -> bool {
    matches!(
        version,
        0x1052
            | 0x1053
            | 0x2005
            | 0x300E
            | 0x4002
            | 0x4003
            | 0x5023
            | 0x6003
            | 0x6010
            | 0x6011
            | 0x700A
            | 0x8001
            | 0x9006
            | 0xA00B
            | 0xB004
            | 0xC004
            | 0xD001
            | 0xE003
            | 0xF003
            | 0x10004
    ) || version >= 0x11007
}

/// Documented kernel-mode `DXGK_QUERYADAPTERINFOTYPE` values (`d3dkmddi.h`) passed to
/// `DxgkDdiQueryAdapterInfo` (`DXGKARG_QUERYADAPTERINFO.Type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum QueryAdapterInfoType {
    UmDriverPrivate = 0,
    DriverCaps = 1,
    QuerySegment = 2,
    QuerySegment2 = 4,
    QuerySegment3 = 5,
    NumPowerComponents = 6,
    QuerySegment4 = 11,
    SegmentMemoryState = 12,
    GpuMmuCaps = 13,
    PageTableLevelDesc = 14,
    PhysicalAdapterCaps = 15,
    DisplayDriverCapsExt = 16,
    QueryColorimetryOverrides = 19,
    NodePerfData = 24,
    AdapterPerfData = 25,
    AdapterPerfDataCaps = 26,
    GpuVersion = 27,
    DeviceTypeCaps = 28,
    WddmDeviceCaps = 29,
}

impl QueryAdapterInfoType {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::UmDriverPrivate),
            1 => Some(Self::DriverCaps),
            2 => Some(Self::QuerySegment),
            4 => Some(Self::QuerySegment2),
            5 => Some(Self::QuerySegment3),
            6 => Some(Self::NumPowerComponents),
            11 => Some(Self::QuerySegment4),
            12 => Some(Self::SegmentMemoryState),
            13 => Some(Self::GpuMmuCaps),
            14 => Some(Self::PageTableLevelDesc),
            15 => Some(Self::PhysicalAdapterCaps),
            16 => Some(Self::DisplayDriverCapsExt),
            19 => Some(Self::QueryColorimetryOverrides),
            24 => Some(Self::NodePerfData),
            25 => Some(Self::AdapterPerfData),
            26 => Some(Self::AdapterPerfDataCaps),
            27 => Some(Self::GpuVersion),
            28 => Some(Self::DeviceTypeCaps),
            29 => Some(Self::WddmDeviceCaps),
            _ => None,
        }
    }
}

/// Translated PCI memory/register BAR descriptor handed from WDDM `DxgkDdiStartDevice`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(C)]
pub struct PciResourceBar {
    pub bar_index: u32,
    pub flags: u32,
    pub physical_address: u64,
    pub size: u64,
}

impl Wire for PciResourceBar {
    const SIZE: usize = 24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            bar_index: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            physical_address: checked_read(le::u64_at(bytes, 8), bytes, Self::SIZE)?,
            size: checked_read(le::u64_at(bytes, 16), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.bar_index.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.flags.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.physical_address.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.size.to_le_bytes());
        Ok(())
    }
}
