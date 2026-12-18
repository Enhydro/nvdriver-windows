use super::wire_helpers::{put_bytes, put_u32};
use crate::{check, checked_read, le, Wire, WireError};

/// `0x0100010e` (`KMD_QUERY_NVENC_CAPS`, `0x34` total = `0x30` header + `0x04` payload).
/// The RM handler returns its raw NVENC session-limit value in the first dword.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdNvencCaps {
    pub sessions_max: u32,
}

impl Wire for KmdNvencCaps {
    const SIZE: usize = 0x04;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            sessions_max: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[..4].copy_from_slice(&self.sessions_max.to_le_bytes());
        Ok(())
    }
}

/// `0x01000140` (`KMD_QUERY_TCC_MODE`, `0x36` total = `0x30` header + `0x06` payload).
/// Only byte 0 is interpreted by the RM handler; the remaining five bytes are preserved raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdTccMode {
    pub mode_state: u8,
    pub reserved: [u8; 5],
}

/// `0x01000176` (`KMD_NVML_QUERY_POWER_STATE`, `0x36` total = `0x30` header + `0x06` payload).
/// Only byte 0 is interpreted by the RM handler; the remaining five bytes are preserved raw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdNvmlPowerState {
    pub power_state: u8,
    pub reserved: [u8; 5],
}

macro_rules! impl_one_byte_state_wire {
    ($type:ty, $field:ident) => {
        impl Wire for $type {
            const SIZE: usize = 0x06;

            fn decode(bytes: &[u8]) -> Result<Self, WireError> {
                check(bytes, Self::SIZE)?;
                Ok(Self {
                    $field: checked_read(le::u8_at(bytes, 0), bytes, Self::SIZE)?,
                    reserved: checked_read(le::bytes_at::<5>(bytes, 1), bytes, Self::SIZE)?,
                })
            }

            fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
                check(bytes, Self::SIZE)?;
                bytes[0] = self.$field;
                put_bytes(bytes, 1, &self.reserved, Self::SIZE)?;
                Ok(())
            }
        }
    };
}

impl_one_byte_state_wire!(KmdTccMode, mode_state);
impl_one_byte_state_wire!(KmdNvmlPowerState, power_state);

/// `0x01000146` (`KMD_CUDA_ALLOC_SYNC_OBJ`, `0x48` total = `0x30` hdr + `0x18` payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdCudaSyncObj {
    pub sync_handle: u32,
    pub flags: u32,
    pub fence_gpu_va: u64,
    pub initial_value: u64,
}

impl Wire for KmdCudaSyncObj {
    const SIZE: usize = 0x18;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            sync_handle: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            fence_gpu_va: checked_read(le::u64_at(bytes, 0x08), bytes, Self::SIZE)?,
            initial_value: checked_read(le::u64_at(bytes, 0x10), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.sync_handle.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.flags.to_le_bytes());
        bytes[0x08..0x10].copy_from_slice(&self.fence_gpu_va.to_le_bytes());
        bytes[0x10..0x18].copy_from_slice(&self.initial_value.to_le_bytes());
        Ok(())
    }
}

/// `0x0100016b` (`KMD_CUDA_GET_P2P_CAPS`, `0x38` total = `0x30` hdr + `0x08` payload).
/// Request dword at `+0x00` is passed through as `peer_gpu_id`; response dword at `+0x04`
/// contains the returned capability mask. The peer-ID interpretation remains unverified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdCudaP2pCaps {
    pub peer_gpu_id: u32,
    pub p2p_caps_mask: u32,
}

impl Wire for KmdCudaP2pCaps {
    const SIZE: usize = 0x08;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            peer_gpu_id: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            p2p_caps_mask: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.peer_gpu_id.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.p2p_caps_mask.to_le_bytes());
        Ok(())
    }
}

/// `0x01000177` (`KMD_NVML_GET_TELEMETRY`, `0x78` total = `0x30` hdr + `0x48` payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdNvmlTelemetry {
    pub temp_c: u32,
    pub power_mw: u32,
    pub fan_pct: u32,
    pub sm_clock_mhz: u32,
    pub mem_clock_mhz: u32,
    pub power_limit_mw: u32,
    pub pcie_gen: u32,
    pub pcie_width: u32,
    pub vram_used_mb: u32,
    pub vram_total_mb: u32,
    pub pstate: u32,
    pub ecc_errors: u32,
    pub reserved: [u32; 6],
}

impl Wire for KmdNvmlTelemetry {
    const SIZE: usize = 0x48;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            temp_c: rd(0x00)?,
            power_mw: rd(0x04)?,
            fan_pct: rd(0x08)?,
            sm_clock_mhz: rd(0x0c)?,
            mem_clock_mhz: rd(0x10)?,
            power_limit_mw: rd(0x14)?,
            pcie_gen: rd(0x18)?,
            pcie_width: rd(0x1c)?,
            vram_used_mb: rd(0x20)?,
            vram_total_mb: rd(0x24)?,
            pstate: rd(0x28)?,
            ecc_errors: rd(0x2c)?,
            reserved: [
                rd(0x30)?,
                rd(0x34)?,
                rd(0x38)?,
                rd(0x3c)?,
                rd(0x40)?,
                rd(0x44)?,
            ],
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        let vals = [
            self.temp_c,
            self.power_mw,
            self.fan_pct,
            self.sm_clock_mhz,
            self.mem_clock_mhz,
            self.power_limit_mw,
            self.pcie_gen,
            self.pcie_width,
            self.vram_used_mb,
            self.vram_total_mb,
            self.pstate,
            self.ecc_errors,
            self.reserved[0],
            self.reserved[1],
            self.reserved[2],
            self.reserved[3],
            self.reserved[4],
            self.reserved[5],
        ];
        for (i, v) in vals.iter().enumerate() {
            put_u32(bytes, i * 4, *v, Self::SIZE)?;
        }
        Ok(())
    }
}

/// `0x0100017b` (`KMD_NVML_GET_UTILIZATION`, `0x50` total = `0x30` hdr + `0x20` payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct KmdNvmlUtilization {
    pub gpu_pct: u32,
    pub mem_pct: u32,
    pub enc_pct: u32,
    pub dec_pct: u32,
    pub nvenc_sessions_max: u32,
    pub status: u32,
    pub reserved: [u32; 2],
}

impl Wire for KmdNvmlUtilization {
    const SIZE: usize = 0x20;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            gpu_pct: rd(0x00)?,
            mem_pct: rd(0x04)?,
            enc_pct: rd(0x08)?,
            dec_pct: rd(0x0c)?,
            nvenc_sessions_max: rd(0x10)?,
            status: rd(0x14)?,
            reserved: [rd(0x18)?, rd(0x1c)?],
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        let vals = [
            self.gpu_pct,
            self.mem_pct,
            self.enc_pct,
            self.dec_pct,
            self.nvenc_sessions_max,
            self.status,
            self.reserved[0],
            self.reserved[1],
        ];
        for (i, v) in vals.iter().enumerate() {
            put_u32(bytes, i * 4, *v, Self::SIZE)?;
        }
        Ok(())
    }
}

/// `0x02000026` (`COMMON_GET_PROCESS_ADAPTER_INFO`, `0xdc` total = `0x30` hdr + `0xac` payload).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct CommonProcessAdapterInfo {
    pub adapter_id: u32,
    pub gpu_id: u32,
    pub chip_id: u32,
    pub wddm_version: u32,
    pub flags: u32,
    pub reserved: [u32; 38],
}

impl Wire for CommonProcessAdapterInfo {
    const SIZE: usize = 0xac;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        let mut reserved = [0u32; 38];
        for (i, slot) in reserved.iter_mut().enumerate() {
            *slot = rd(0x14 + i * 4)?;
        }
        Ok(Self {
            adapter_id: rd(0x00)?,
            gpu_id: rd(0x04)?,
            chip_id: rd(0x08)?,
            wddm_version: rd(0x0c)?,
            flags: rd(0x10)?,
            reserved,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes[0x00..0x04].copy_from_slice(&self.adapter_id.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.gpu_id.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.chip_id.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.wddm_version.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.flags.to_le_bytes());
        for (i, v) in self.reserved.iter().enumerate() {
            put_u32(bytes, 0x14 + i * 4, *v, Self::SIZE)?;
        }
        Ok(())
    }
}
