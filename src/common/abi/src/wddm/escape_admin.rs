use super::wire_helpers::{put_bytes, put_u32};
use crate::{check, checked_read, le, Wire, WireError};

/// 32-byte `NVOS21_PARAMETERS` (`RM_ALLOC_NVOS21 = 0x05000003`) payload at `+0x30`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmAlloc21 {
    pub h_root: u32,
    pub h_parent: u32,
    pub h_new: u32,
    pub class: u32,
    pub params: u64,
    pub status: u32,
    pub _pad: u32,
}

impl Wire for RmAlloc21 {
    const SIZE: usize = 32;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_parent: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            h_new: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            class: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
            params: checked_read(le::u64_at(bytes, 16), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 24), bytes, Self::SIZE)?,
            _pad: checked_read(le::u32_at(bytes, 28), bytes, Self::SIZE)?,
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
        bytes[24..28].copy_from_slice(&self.status.to_le_bytes());
        bytes[28..32].copy_from_slice(&self._pad.to_le_bytes());
        Ok(())
    }
}

/// 28-byte `NVOS55_PARAMETERS` (`RM_DUP_OBJECT = 0x05000026`) payload at `+0x30`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmDupObject {
    pub h_client: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub h_client_src: u32,
    pub h_object_src: u32,
    pub flags: u32,
    pub status: u32,
}

impl Wire for RmDupObject {
    const SIZE: usize = 28;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_parent: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            h_object: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            h_client_src: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
            h_object_src: checked_read(le::u32_at(bytes, 16), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 20), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 24), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_parent.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.h_object.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.h_client_src.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.h_object_src.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.flags.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// 24-byte `NVOS57_PARAMETERS` (`RM_SHARE = 0x0500002C`) payload at `+0x30`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmShare {
    pub h_client: u32,
    pub h_object: u32,
    pub share_policy: u64,
    pub status: u32,
    pub _pad: u32,
}

impl Wire for RmShare {
    const SIZE: usize = 24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_object: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            share_policy: checked_read(le::u64_at(bytes, 8), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 16), bytes, Self::SIZE)?,
            _pad: checked_read(le::u32_at(bytes, 20), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_object.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.share_policy.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.status.to_le_bytes());
        bytes[20..24].copy_from_slice(&self._pad.to_le_bytes());
        Ok(())
    }
}

/// Live-verified `[O]` 144-byte (`0x90` B) `KMD_ADAPTER_INFO` (`0x01000001`, total `0xc0` B)
/// payload layout observed on RTX 5090 stock `621.01`:
/// - `+0x00`: decimal driver version (`62101` = `621.01 * 100`)
/// - `+0x10`: 64-byte ASCII branch string (e.g. `"r620_97-3\0"`)
/// - `+0x50`: 64-byte ASCII adapter product name (e.g. `"NVIDIA GeForce RTX 5090\0"`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdAdapterInfo {
    pub driver_version_num: u32,
    pub reserved0: [u32; 3],
    pub branch_name: [u8; 64],
    pub adapter_name: [u8; 64],
}

impl Wire for KmdAdapterInfo {
    const SIZE: usize = 0x90;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            driver_version_num: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            reserved0: [
                checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            ],
            branch_name: checked_read(le::bytes_at::<64>(bytes, 0x10), bytes, Self::SIZE)?,
            adapter_name: checked_read(le::bytes_at::<64>(bytes, 0x50), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0x00..0x04].copy_from_slice(&self.driver_version_num.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.reserved0[0].to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.reserved0[1].to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.reserved0[2].to_le_bytes());
        put_bytes(bytes, 0x10, &self.branch_name, Self::SIZE)?;
        put_bytes(bytes, 0x50, &self.adapter_name, Self::SIZE)?;
        Ok(())
    }
}

/// Live-verified `[O]` 36-byte (`0x24` B) `KMD_GET_VRAM_MEMORY_INFO` (`0x01000012`, total `0x54` B)
/// payload layout observed on RTX 5090 stock `621.01`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdVramMemoryInfo {
    /// `+0x00`: Total framebuffer VRAM in KiB (e.g. `33_389_568` = `32,607` MiB on RTX 5090).
    pub total_vram_kb: u32,
    /// `+0x04`: Usable framebuffer VRAM in KiB (total minus reserved).
    pub usable_vram_kb: u32,
    /// `+0x08`: Currently free framebuffer VRAM in KiB.
    pub free_vram_kb: u32,
    /// `+0x0c`: Reserved / eviction count.
    pub reserved0: u32,
    /// `+0x10`: Shared system memory limit in KiB.
    pub shared_sysmem_kb: u32,
    /// `+0x14..+0x24`: Trailing reserved dwords.
    pub reserved1: [u32; 4],
}

impl Wire for KmdVramMemoryInfo {
    const SIZE: usize = 0x24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            total_vram_kb: rd(0x00)?,
            usable_vram_kb: rd(0x04)?,
            free_vram_kb: rd(0x08)?,
            reserved0: rd(0x0c)?,
            shared_sysmem_kb: rd(0x10)?,
            reserved1: [rd(0x14)?, rd(0x18)?, rd(0x1c)?, rd(0x20)?],
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0x00..0x04].copy_from_slice(&self.total_vram_kb.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.usable_vram_kb.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.free_vram_kb.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.reserved0.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.shared_sysmem_kb.to_le_bytes());
        for (i, &v) in self.reserved1.iter().enumerate() {
            put_u32(bytes, 0x14 + i * 4, v, Self::SIZE)?;
        }
        Ok(())
    }
}

/// Live-verified `[O]` 136-byte (`0x88` B) `\\.\NvAdminDevice` `IOCTL_NV_ADMIN_ENUM_ADAPTERS`
/// (`0x08DE0004`) buffer layout observed on RTX 5090 stock `621.01`:
/// - `+0x00`: `mode` (`1` = WDDM, `2` = TCC)
/// - `+0x04`: `adapter_count`
/// - `+0x08..+0x88`: `adapter_ids[32]` (e.g. `adapter_ids[0] = 0x0600`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct NvAdminEnumAdapters {
    pub mode: u32,
    pub adapter_count: u32,
    pub adapter_ids: [u32; 32],
}

impl Wire for NvAdminEnumAdapters {
    const SIZE: usize = 0x88;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        let mut adapter_ids = [0u32; 32];
        for (i, slot) in adapter_ids.iter_mut().enumerate() {
            *slot = rd(0x08 + i * 4)?;
        }
        Ok(Self {
            mode: rd(0x00)?,
            adapter_count: rd(0x04)?,
            adapter_ids,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0x00..0x04].copy_from_slice(&self.mode.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.adapter_count.to_le_bytes());
        for (i, &id) in self.adapter_ids.iter().enumerate() {
            put_u32(bytes, 0x08 + i * 4, id, Self::SIZE)?;
        }
        Ok(())
    }
}

/// 20-byte `NVOS13_PARAMETERS` (`RM_CONFIG_GET = 0x0500000B`, total `0x44` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmConfigGet {
    pub h_client: u32,
    pub h_device: u32,
    pub index: u32,
    pub value: u32,
    pub status: u32,
}

impl Wire for RmConfigGet {
    const SIZE: usize = 20;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            h_device: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            index: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            value: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 16), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0..4].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.h_device.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.index.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.value.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// 184-byte (`0xb8`) `NVOS32_PARAMETERS` (`RM_VID_HEAP_CONTROL = 0x05000010`, total `0xe8` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmVidHeapControl {
    pub h_root: u32,
    pub h_object_parent: u32,
    pub function: u32,
    pub h_vaspace: u32,
    pub ivc_heap_number: u16,
    pub _pad0: u16,
    pub status: u32,
    pub total: u64,
    pub free: u64,
    pub data: [u8; 144],
}

impl Wire for RmVidHeapControl {
    const SIZE: usize = 0xb8;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_object_parent: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            function: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_vaspace: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            ivc_heap_number: checked_read(le::u16_at(bytes, 0x10), bytes, Self::SIZE)?,
            _pad0: checked_read(le::u16_at(bytes, 0x12), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
            total: checked_read(le::u64_at(bytes, 0x18), bytes, Self::SIZE)?,
            free: checked_read(le::u64_at(bytes, 0x20), bytes, Self::SIZE)?,
            data: checked_read(le::bytes_at::<144>(bytes, 0x28), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_root.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_object_parent.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.function.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_vaspace.to_le_bytes());
        bytes[0x10..0x12].copy_from_slice(&self.ivc_heap_number.to_le_bytes());
        bytes[0x12..0x14].copy_from_slice(&self._pad0.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x18..0x20].copy_from_slice(&self.total.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&self.free.to_le_bytes());
        put_bytes(bytes, 0x28, &self.data, Self::SIZE)?;
        Ok(())
    }
}

/// 32-byte `NVOS_I2C_ACCESS_PARAMS` (`RM_I2C_ACCESS = 0x05000016`, total `0x50` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmI2cAccess {
    pub h_client: u32,
    pub h_device: u32,
    pub param_size: u32,
    pub _pad0: u32,
    pub param_struct_ptr: u64,
    pub status: u32,
    pub _pad1: u32,
}

impl Wire for RmI2cAccess {
    const SIZE: usize = 32;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_device: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            param_size: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            _pad0: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            param_struct_ptr: checked_read(le::u64_at(bytes, 0x10), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x18), bytes, Self::SIZE)?,
            _pad1: checked_read(le::u32_at(bytes, 0x1c), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_device.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.param_size.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self._pad0.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&self.param_struct_ptr.to_le_bytes());
        bytes[0x18..0x1c].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x1c..0x20].copy_from_slice(&self._pad1.to_le_bytes());
        Ok(())
    }
}
