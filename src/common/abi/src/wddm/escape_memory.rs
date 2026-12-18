use crate::{check, checked_read, le, Wire, WireError};

/// 56-byte `NVOS33_PARAMETERS` (`RM_MAP_MEMORY = 0x05000018`, total `0x68` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmMapMemory {
    pub h_client: u32,
    pub h_device: u32,
    pub h_memory: u32,
    pub h_memory_ctx: u32,
    pub offset: u64,
    pub length: u64,
    pub linear_address: u64,
    pub flags: u32,
    pub reserved: u32,
    pub status: u32,
    pub _pad: u32,
}

impl Wire for RmMapMemory {
    const SIZE: usize = 56;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_device: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_memory: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_memory_ctx: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            offset: checked_read(le::u64_at(bytes, 0x10), bytes, Self::SIZE)?,
            length: checked_read(le::u64_at(bytes, 0x18), bytes, Self::SIZE)?,
            linear_address: checked_read(le::u64_at(bytes, 0x20), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x28), bytes, Self::SIZE)?,
            reserved: checked_read(le::u32_at(bytes, 0x2c), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x30), bytes, Self::SIZE)?,
            _pad: checked_read(le::u32_at(bytes, 0x34), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_device.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_memory.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_memory_ctx.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&self.offset.to_le_bytes());
        bytes[0x18..0x20].copy_from_slice(&self.length.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&self.linear_address.to_le_bytes());
        bytes[0x28..0x2c].copy_from_slice(&self.flags.to_le_bytes());
        bytes[0x2c..0x30].copy_from_slice(&self.reserved.to_le_bytes());
        bytes[0x30..0x34].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x34..0x38].copy_from_slice(&self._pad.to_le_bytes());
        Ok(())
    }
}

/// 48-byte `NVOS46_PARAMETERS` (`RM_MAP_MEMORY_DMA = 0x0500001B`, total `0x60` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmMapMemoryDma {
    pub h_client: u32,
    pub h_device: u32,
    pub h_dma: u32,
    pub h_memory: u32,
    pub offset: u64,
    pub length: u64,
    pub dma_offset: u64,
    pub status: u32,
    pub flags: u32,
}

impl Wire for RmMapMemoryDma {
    const SIZE: usize = 48;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_device: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_dma: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_memory: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            offset: checked_read(le::u64_at(bytes, 0x10), bytes, Self::SIZE)?,
            length: checked_read(le::u64_at(bytes, 0x18), bytes, Self::SIZE)?,
            dma_offset: checked_read(le::u64_at(bytes, 0x20), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x28), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x2c), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_device.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_dma.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_memory.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&self.offset.to_le_bytes());
        bytes[0x18..0x20].copy_from_slice(&self.length.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&self.dma_offset.to_le_bytes());
        bytes[0x28..0x2c].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x2c..0x30].copy_from_slice(&self.flags.to_le_bytes());
        Ok(())
    }
}

/// 32-byte `NVOS47_PARAMETERS` (`RM_UNMAP_MEMORY_DMA = 0x0500001C`, total `0x50` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmUnmapMemoryDma {
    pub h_client: u32,
    pub h_device: u32,
    pub h_dma: u32,
    pub h_memory: u32,
    pub dma_offset: u64,
    pub status: u32,
    pub flags: u32,
}

impl Wire for RmUnmapMemoryDma {
    const SIZE: usize = 32;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_device: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_dma: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_memory: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            dma_offset: checked_read(le::u64_at(bytes, 0x10), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x18), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x1c), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_device.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_dma.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_memory.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&self.dma_offset.to_le_bytes());
        bytes[0x18..0x1c].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x1c..0x20].copy_from_slice(&self.flags.to_le_bytes());
        Ok(())
    }
}

/// 56-byte `NVOS39_PARAMETERS` (`RM_ALLOC_CONTEXT_DMA2 = 0x0500001D`, total `0x68` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmAllocContextDma2 {
    pub h_object_parent: u32,
    pub h_sub_device: u32,
    pub h_object_new: u32,
    pub h_class: u32,
    pub flags: u32,
    pub selector: u32,
    pub h_memory: u32,
    pub _pad0: u32,
    pub offset: u64,
    pub limit: u64,
    pub status: u32,
    pub _pad1: u32,
}

impl Wire for RmAllocContextDma2 {
    const SIZE: usize = 56;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_object_parent: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_sub_device: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_object_new: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_class: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            selector: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
            h_memory: checked_read(le::u32_at(bytes, 0x18), bytes, Self::SIZE)?,
            _pad0: checked_read(le::u32_at(bytes, 0x1c), bytes, Self::SIZE)?,
            offset: checked_read(le::u64_at(bytes, 0x20), bytes, Self::SIZE)?,
            limit: checked_read(le::u64_at(bytes, 0x28), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x30), bytes, Self::SIZE)?,
            _pad1: checked_read(le::u32_at(bytes, 0x34), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_object_parent.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_sub_device.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_object_new.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_class.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.flags.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self.selector.to_le_bytes());
        bytes[0x18..0x1c].copy_from_slice(&self.h_memory.to_le_bytes());
        bytes[0x1c..0x20].copy_from_slice(&self._pad0.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&self.offset.to_le_bytes());
        bytes[0x28..0x30].copy_from_slice(&self.limit.to_le_bytes());
        bytes[0x30..0x34].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x34..0x38].copy_from_slice(&self._pad1.to_le_bytes());
        Ok(())
    }
}

/// 16-byte `NVOS49_PARAMETERS` (`RM_BIND_CONTEXT_DMA = 0x0500001E`, total `0x40` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmBindContextDma {
    pub h_client: u32,
    pub h_channel: u32,
    pub h_ctx_dma: u32,
    pub status: u32,
}

impl Wire for RmBindContextDma {
    const SIZE: usize = 16;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_channel: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_ctx_dma: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_channel.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_ctx_dma.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// 64-byte `NVOS02_PARAMETERS` (`RM_ALLOC_MEMORY64 = 0x05000020`, total `0x70` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmAllocMemory64 {
    pub h_root: u32,
    pub h_object_parent: u32,
    pub h_object_new: u32,
    pub h_class: u32,
    pub flags: u32,
    pub _pad0: u32,
    pub p_memory: u64,
    pub limit: u64,
    pub reserved0: u64,
    pub reserved1: u64,
    pub status: u32,
    pub _pad1: u32,
}

impl Wire for RmAllocMemory64 {
    const SIZE: usize = 64;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_object_parent: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_object_new: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            h_class: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            _pad0: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
            p_memory: checked_read(le::u64_at(bytes, 0x18), bytes, Self::SIZE)?,
            limit: checked_read(le::u64_at(bytes, 0x20), bytes, Self::SIZE)?,
            reserved0: checked_read(le::u64_at(bytes, 0x28), bytes, Self::SIZE)?,
            reserved1: checked_read(le::u64_at(bytes, 0x30), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x38), bytes, Self::SIZE)?,
            _pad1: checked_read(le::u32_at(bytes, 0x3c), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_root.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_object_parent.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_object_new.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.h_class.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.flags.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self._pad0.to_le_bytes());
        bytes[0x18..0x20].copy_from_slice(&self.p_memory.to_le_bytes());
        bytes[0x20..0x28].copy_from_slice(&self.limit.to_le_bytes());
        bytes[0x28..0x30].copy_from_slice(&self.reserved0.to_le_bytes());
        bytes[0x30..0x38].copy_from_slice(&self.reserved1.to_le_bytes());
        bytes[0x38..0x3c].copy_from_slice(&self.status.to_le_bytes());
        bytes[0x3c..0x40].copy_from_slice(&self._pad1.to_le_bytes());
        Ok(())
    }
}

/// 24-byte (`0x18`) fixed header for `RM_ALLOC_INLINE` (`0x0500002A`, followed by `params_size` inline bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmAllocInlineHeader {
    pub h_root: u32,
    pub h_parent: u32,
    pub h_new: u32,
    pub class: u32,
    pub params_size: u32,
    pub status: u32,
}

impl Wire for RmAllocInlineHeader {
    const SIZE: usize = 24;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_root: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_parent: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            h_new: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            class: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            params_size: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_root.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_parent.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.h_new.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.class.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.params_size.to_le_bytes());
        bytes[0x14..0x18].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}

/// 20-byte (`0x14`) fixed header for `RM_CONTROL_INLINE` (`0x0500002B`, followed by `params_size` inline bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct RmControlInlineHeader {
    pub h_client: u32,
    pub h_object: u32,
    pub cmd: u32,
    pub params_size: u32,
    pub status: u32,
}

impl Wire for RmControlInlineHeader {
    const SIZE: usize = 20;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            h_client: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            h_object: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            cmd: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            params_size: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.h_client.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.h_object.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.cmd.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.params_size.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}
