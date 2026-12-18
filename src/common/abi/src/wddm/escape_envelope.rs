use super::wire_helpers::put_u32;
use crate::{check, checked_read, le, Wire, WireError};

// ---------------------------------------------------------------------------
// REA-verified NVIDIA Windows Escape & NvAdminDevice Wire Envelopes (621.47)
// ---------------------------------------------------------------------------

/// Primary signature at `+0x00` of NVIDIA Windows private escape packets (`"NVDA"`).
pub const NVL_ESC_SIGNATURE: u32 = 0x4E56_4441;
/// Header version at `+0x04` observed across all 128 escape builders in `621.47` `nvcuda64.dll`.
pub const NVL_ESC_VERSION_1_2: u32 = 0x0001_0002;
/// Client signature at `+0x0c` (`"NV**"`) checked by `nvlddmkm.sys` `0x140e4d178`.
pub const NVL_ESC_CLIENT_SIGNATURE: u32 = 0x4E56_2A2A;
/// KMD reply signature written at `+0x0c` (`"NVKM"`) in `UMDRIVERPRIVATE` responses
/// (live-verified `[O]` on RTX 5090 stock `621.01`).
pub const NVL_ESC_KMD_SIGNATURE: u32 = 0x4E56_4B4D;
/// Minimum `D3DKMTEscape` private data size (`0x30` = 48 bytes) checked by `nvlddmkm.sys` `0x140e4d16c`.
pub const NVL_ESC_HEADER_BYTES: usize = 0x30;
/// Completion status written into `NvlEscapeHeader.reserved1[2]` (`+0x2c`) on success
/// (verified checked as `>= 1` in `621.47` `nvcuda64.dll` `0x1802857af`, `0x1802862ce` and live `[O]` `621.01`).
pub const NVL_ESC_STATUS_SUCCESS: u32 = 1;

/// `DeviceIoControl` code sent by `nvcuda64.dll` (`0x1802830da`, live `[O]` `621.01`) to
/// `\\.\NvAdminDevice` to enumerate WDDM (`mode=1`) / TCC (`mode=2`) adapter IDs (`0x88` B).
pub const IOCTL_NV_ADMIN_ENUM_ADAPTERS: u32 = 0x08DE_0004;
/// `DeviceIoControl` code sent by `nvcuda64.dll` (`0x18028517b`, live `[O]` `621.01`) to `\\.\NvAdminDevice`.
pub const IOCTL_NV_ADMIN_ESCAPE: u32 = 0x08DE_0008;

/// REA + live-verified `[O]` `KMTQAITYPE_UMDRIVERPRIVATE` (`Type = 0`) layout constants (`621.01`/`621.47` R620 & `582.78` R580).
pub const UMDRIVERPRIVATE_SIZE_621: usize = 0xCDF8;
pub const UMDRIVERPRIVATE_SIZE_582: usize = 0xC115;
pub const UMDRIVERPRIVATE_COMPACT_SIZE: usize = 0x040D;
pub const UMDRIVERPRIVATE_VERSION_1_4: u32 = 0x0001_0004;
pub const UMDRIVERPRIVATE_OFF_STATUS: usize = 0x0010;
pub const UMDRIVERPRIVATE_OFF_ADAPTER_ID: usize = 0x001C;
pub const UMDRIVERPRIVATE_OFF_PCI_DEV_ID: usize = 0x0030;
pub const UMDRIVERPRIVATE_OFF_PCI_SUBSYS_ID: usize = 0x0034;
pub const UMDRIVERPRIVATE_OFF_PCI_REV_ID: usize = 0x0038;
pub const UMDRIVERPRIVATE_OFF_PCI_VEN_DEV_ID: usize = 0x003C;
pub const UMDRIVERPRIVATE_OFF_ARCH_ID: usize = 0x00EC;
pub const UMDRIVERPRIVATE_OFF_GPU_COUNT: usize = 0x3DF8;
pub const UMDRIVERPRIVATE_OFF_GPU_COUNT_621: usize = 0x3DFC;
pub const UMDRIVERPRIVATE_OFF_GPU_IDS: usize = 0x3E04;
pub const UMDRIVERPRIVATE_OFF_BOARD_ID_A: usize = 0x3E24;
pub const UMDRIVERPRIVATE_OFF_BOARD_ID_B: usize = 0x3E44;
pub const UMDRIVERPRIVATE_OFF_DRV_VER_621: usize = 0xBCC0;

/// REA-verified `escape_id` constants observed in `621.47` `nvcuda64.dll`, `nvml.dll`, `nvapi64_impl.dll`.
pub mod esc_id {
    /// KMD adapter info escape (`0xc0` bytes, live `[O]` `621.01`: version num + branch + adapter name).
    pub const KMD_ADAPTER_INFO: u32 = 0x0100_0001;
    /// KMD registry / setting query escape (`>= 0x140` bytes, `0x240` B in `nvoglv64.dll`).
    pub const KMD_QUERY_REGISTRY: u32 = 0x0100_0003;
    /// KMD VRAM memory info escape (`0x54` bytes, live `[O]` `621.01`: total/usable/free VRAM & shared sysmem in KiB).
    pub const KMD_GET_VRAM_MEMORY_INFO: u32 = 0x0100_0012;
    /// Compatibility alias for the VRAM query. This ID does not return a driver version.
    pub const KMD_GET_DRIVER_VERSION: u32 = KMD_GET_VRAM_MEMORY_INFO;
    /// KMD PCI location / bus topology query (`0x54` bytes, `nvcuda64.dll` `0x180493640`).
    pub const KMD_GET_PCI_LOCATION: u32 = 0x0100_002b;
    /// KMD feature mask query (`0x3c` bytes, `nvapi64_impl.dll` `0x180041c50`).
    pub const KMD_QUERY_FEATURE_MASK: u32 = 0x0100_0046;
    /// KMD OpenGL/Vulkan device context cookie query (`0x38` bytes, `nvoglv64.dll` `0x180a6755f`).
    pub const KMD_GET_DEVICE_CONTEXT_HANDLE: u32 = 0x0100_0057;
    /// KMD Vulkan/OpenGL adapter capability query (`0x40` bytes, `nvoglv64.dll`).
    pub const KMD_QUERY_CAPS_69: u32 = 0x0100_0069;
    pub const KMD_QUERY_GL_CAPS_A7: u32 = 0x0100_00a7;
    pub const KMD_QUERY_GL_CAPS_124: u32 = 0x0100_0124;
    /// KMD OpenGL/Vulkan feature flag query (`0xa8` bytes, `"NVGL"`, `nvoglv64.dll` `0x180a6a8c3`).
    pub const KMD_QUERY_GL_FEATURE: u32 = 0x0100_0107;
    /// KMD registry / feature dword query (`0x3c` bytes, `nvcuda64.dll` `0x1804c11b3`).
    pub const KMD_GET_REGISTRY_DWORD: u32 = 0x0100_0077;
    /// KMD Resizable BAR state query (`0x34` bytes, `nvapi64_impl.dll` `0x180041e98`).
    pub const KMD_QUERY_REBAR_STATE: u32 = 0x0100_0080;
    /// KMD D3D12 context/channel property escape (0x3c bytes, nvwgf2umx+0x1ed277).
    pub const KMD_D3D_SET_CTX_PROP: u32 = 0x0100_0090;
    /// KMD D3D12 adapter feature query escape (0x3e bytes, nvwgf2umx).
    pub const KMD_D3D_QUERY_152: u32 = 0x0100_0152;
    /// KMD D3D12 process feature query escape (0x268 bytes, nvwgf2umx+0x271180).
    pub const KMD_D3D_QUERY_06B: u32 = 0x0100_006b;
    /// KMD NVENC session caps (`0x34` bytes, `nvapi64_impl.dll` `0x18004c217`).
    pub const KMD_QUERY_NVENC_CAPS: u32 = 0x0100_010e;
    /// CUDA KMD unified virtual address (UVA) range query (`0x45` bytes, `nvcuda64.dll` `0x1804c5b75`).
    pub const KMD_CUDA_QUERY_UVA_RANGE: u32 = 0x0100_0113;
    /// KMD WDDM caps query (`0x34` bytes, `nvcuda64.dll` `0x1804c74bf`).
    pub const KMD_QUERY_WDDM_CAPS: u32 = 0x0100_013e;
    /// KMD TCC mode query (`0x36` bytes, `nvcuda64.dll` `0x1804c730b`).
    pub const KMD_QUERY_TCC_MODE: u32 = 0x0100_0140;
    /// CUDA KMD adapter init (`0x3c` bytes, `nvcuda64.dll` `0x1803f357e`).
    pub const KMD_CUDA_INIT_ADAPTER: u32 = 0x0100_0144;
    /// CUDA KMD GPU VA caps (`0x38` bytes, `nvcuda64.dll` `0x1803f379b`).
    pub const KMD_CUDA_QUERY_GPU_VA_CAPS: u32 = 0x0100_0145;
    /// CUDA KMD sync object alloc (`0x48` bytes, `nvcuda64.dll` `0x1803f3b57`).
    pub const KMD_CUDA_ALLOC_SYNC_OBJ: u32 = 0x0100_0146;
    /// CUDA KMD sync object free (`0x38` bytes, `nvcuda64.dll` `0x1803f3d9b`).
    pub const KMD_CUDA_FREE_SYNC_OBJ: u32 = 0x0100_0147;
    /// CUDA KMD set context attr (`0x38` bytes, `nvcuda64.dll` `0x1803f4063`).
    pub const KMD_CUDA_SET_CONTEXT_ATTR: u32 = 0x0100_0149;
    /// CUDA KMD query engine caps (`0xcc8` bytes, `nvcuda64.dll` `0x1803f41b7`).
    pub const KMD_CUDA_QUERY_ENGINE_CAPS: u32 = 0x0100_014a;
    /// CUDA KMD reserve VA (`0x3c` bytes, `nvcuda64.dll` `0x1803f4c8a`).
    pub const KMD_CUDA_RESERVE_VA: u32 = 0x0100_014d;
    /// CUDA KMD batch map op (`0x1308` bytes, `nvcuda64.dll` `0x1803f4e7c`).
    pub const KMD_CUDA_BATCH_MAP_OP: u32 = 0x0100_014e;
    /// CUDA KMD API version (`0x34` bytes, `nvcuda64.dll` `0x1803f32f3`).
    pub const KMD_CUDA_GET_API_VERSION: u32 = 0x0100_0150;
    /// CUDA KMD GPU VA query / reservation (`0x50` bytes, `nvcuda64.dll` `0x1804c70a3`).
    pub const KMD_CUDA_QUERY_VA_162: u32 = 0x0100_0162;
    /// CUDA KMD static topology (`0x404d` bytes, `nvcuda64.dll` `0x1803f54d7`).
    pub const KMD_CUDA_GET_STATIC_TOPOLOGY: u32 = 0x0100_0164;
    /// CUDA KMD register resource (`0x44` bytes, `nvcuda64.dll` `0x1804c1ef3`).
    pub const KMD_CUDA_REGISTER_RESOURCE: u32 = 0x0100_0165;
    /// CUDA KMD unregister resource (`0x44` bytes, `nvcuda64.dll` `0x1804c2039`).
    pub const KMD_CUDA_UNREGISTER_RESOURCE: u32 = 0x0100_0166;
    /// CUDA KMD P2P caps (`0x38` bytes, `nvcuda64.dll` `0x1804c1b2f`).
    pub const KMD_CUDA_GET_P2P_CAPS: u32 = 0x0100_016b;
    /// CUDA KMD acquire context (`0x38` bytes, `nvcuda64.dll` `0x1804c18af`).
    pub const KMD_CUDA_ACQUIRE_CONTEXT: u32 = 0x0100_016c;
    /// CUDA KMD release context (`0x38` bytes, `nvcuda64.dll` `0x1804c19ef`).
    pub const KMD_CUDA_RELEASE_CONTEXT: u32 = 0x0100_016d;
    /// CUDA KMD query context ID (`0x34` bytes, `nvcuda64.dll` `0x1804c6e05`).
    pub const KMD_CUDA_QUERY_CTX_ID: u32 = 0x0100_0170;
    /// CUDA KMD set context param (`0x34` bytes, `nvcuda64.dll` `0x1804c6f7b`).
    pub const KMD_CUDA_SET_CTX_PARAM: u32 = 0x0100_0171;
    /// NVML KMD query power state (`0x36` bytes, `nvml.dll` `0x18016d046`).
    pub const KMD_NVML_QUERY_POWER_STATE: u32 = 0x0100_0176;
    /// NVML KMD telemetry snapshot (`0x78` bytes, `nvml.dll` `0x18016ce0e`).
    pub const KMD_NVML_GET_TELEMETRY: u32 = 0x0100_0177;
    /// NVML KMD utilization snapshot (`0x50` bytes, `nvml.dll` `0x18016cf56`).
    pub const KMD_NVML_GET_UTILIZATION: u32 = 0x0100_017b;
    /// Common context channel / GP-FIFO info query (`0x7d` bytes, `nvdxgdmal64.dll` `0x18000acdf`).
    pub const COMMON_QUERY_CONTEXT_CHANNEL: u32 = 0x0200_0002;
    /// Common DRS / profile setting query (`0xac` bytes, `"NVDX"`, `nvoglv64.dll`).
    pub const COMMON_DRS_QUERY: u32 = 0x0200_000c;
    /// Common query event state (`0x0200_001e`, `nvcuda64.dll`).
    pub const COMMON_QUERY_EVENT_STATE: u32 = 0x0200_001e;
    /// Common process/adapter identity (`0xdc` bytes, `nvcuda64.dll` `0x1804c6505`).
    pub const COMMON_GET_PROCESS_ADAPTER_INFO: u32 = 0x0200_0026;
    /// `NVOS21_PARAMETERS` `NvRmAlloc` (`0x50` bytes = `0x30` hdr + 32B payload, `0x1804136e1`).
    pub const RM_ALLOC_NVOS21: u32 = 0x0500_0003;
    /// `NvRmConfigGet` / 20B payload (`0x44` bytes, `0x1804132f9`).
    pub const RM_CONFIG_GET: u32 = 0x0500_000B;
    /// `NVOS00_PARAMETERS` `NvRmFree` (`0x40` bytes = `0x30` hdr + 16B payload, `0x1802853a9`).
    pub const RM_FREE: u32 = 0x0500_000C;
    /// `NvRmVidHeapControl` (`0xe8` bytes, `0x180413876`).
    pub const RM_VID_HEAP_CONTROL: u32 = 0x0500_0010;
    /// `NvRmI2cAccess` (`0x50` bytes = `0x30` hdr + 32B payload, `0x180413c2b`).
    pub const RM_I2C_ACCESS: u32 = 0x0500_0016;
    /// `NvRmMapMemory` (`0x68` bytes = `0x30` hdr + 56B payload, `0x180413dc8`).
    pub const RM_MAP_MEMORY: u32 = 0x0500_0018;
    /// `NvRmMapMemoryDma` (`0x60` bytes = `0x30` hdr + 48B payload, `0x180413f56`).
    pub const RM_MAP_MEMORY_DMA: u32 = 0x0500_001B;
    /// `NvRmUnmapMemoryDma` (`0x50` bytes = `0x30` hdr + 32B payload, `0x1804140ae`).
    pub const RM_UNMAP_MEMORY_DMA: u32 = 0x0500_001C;
    /// `NvRmAllocContextDma2` (`0x68` bytes = `0x30` hdr + 56B payload, `0x180414223`).
    pub const RM_ALLOC_CONTEXT_DMA2: u32 = 0x0500_001D;
    /// `NvRmBindContextDma` (`0x40` bytes = `0x30` hdr + 16B payload, `0x180414355`).
    pub const RM_BIND_CONTEXT_DMA: u32 = 0x0500_001E;
    /// `NvRmAllocMemory64` (`0x70` bytes = `0x30` hdr + 64B payload, `0x18041448d`).
    pub const RM_ALLOC_MEMORY64: u32 = 0x0500_0020;
    /// `NVOS64_PARAMETERS` `NvRmAllocWithRights` (`0x60` bytes = `0x30` hdr + 48B `RmAlloc`, `0x1804146d9`).
    pub const RM_ALLOC_WITH_RIGHTS: u32 = 0x0500_0021;
    /// `NVOS54_PARAMETERS` `NvRmControl` (`0x50` bytes = `0x30` hdr + 32B `RmControl`, `0x180413abe`).
    pub const RM_CONTROL: u32 = 0x0500_0024;
    /// `NVOS55_PARAMETERS` `NvRmDupObject` (`0x4c` bytes = `0x30` hdr + 28B `RmDupObject`, `0x180414979`).
    pub const RM_DUP_OBJECT: u32 = 0x0500_0026;
    /// Inline-parameter `NvRmAlloc` over `D3DKMTEscape` (`0x48 + params_size`, `0x18028576d`).
    pub const RM_ALLOC_INLINE: u32 = 0x0500_002A;
    /// Inline-parameter `NvRmControl` over `D3DKMTEscape` (`0x44 + params_size`, `0x18028623c`).
    pub const RM_CONTROL_INLINE: u32 = 0x0500_002B;
    /// `NVOS57_PARAMETERS` `NvRmShare` (`0x48` bytes = `0x30` hdr + 24B `RmShare`, `0x180414b80`).
    pub const RM_SHARE: u32 = 0x0500_002C;
}

/// High-byte escape namespace categories observed across 57 opcodes in `621.47` `nvcuda64.dll`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeCategory {
    /// `0x0100_xxxx` ?????????????????? KMD / WDDM adapter & allocation escapes (37 opcodes in `nvcuda64.dll`).
    Kmd,
    /// `0x0200_xxxx` ?????????????????? Common shared escapes (2 opcodes in `nvcuda64.dll`).
    Common,
    /// `0x0500_xxxx` ?????????????????? RM API escapes (18 opcodes in `nvcuda64.dll`).
    Rm,
    /// Unrecognized category.
    Unknown(u8),
}

impl EscapeCategory {
    pub const fn from_escape_id(escape_id: u32) -> Self {
        match (escape_id >> 24) as u8 {
            0x01 => Self::Kmd,
            0x02 => Self::Common,
            0x05 => Self::Rm,
            other => Self::Unknown(other),
        }
    }
}

/// REA-verified 48-byte (`0x30`) NVIDIA Windows private escape header shared by
/// WDDM `D3DKMTEscape` and `\\.\NvAdminDevice` `DeviceIoControl(0x08DE0008)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct NvlEscapeHeader {
    /// `+0x00`: `NVL_ESC_SIGNATURE` (`0x4E564441`)
    pub signature: u32,
    /// `+0x04`: `NVL_ESC_VERSION_1_2` (`0x00010002`)
    pub version: u32,
    /// `+0x08`: Total escape packet size in bytes (`>= 0x30`)
    pub size: u32,
    /// `+0x0c`: `NVL_ESC_CLIENT_SIGNATURE` (`0x4E562A2A`)
    pub client_signature: u32,
    /// `+0x10`: Escape opcode (`0x0100xxxx` / `0x0200xxxx` / `0x0500xxxx`)
    pub escape_id: u32,
    /// `+0x14..+0x1f`: Reserved/header metadata
    pub reserved0: [u32; 3],
    /// `+0x20`: Preserved context/GPU selector (`nvcuda64.dll` `0x180283f74`)
    pub context_id: u32,
    /// `+0x24..+0x2f`: Reserved/status tail
    pub reserved1: [u32; 3],
}

impl NvlEscapeHeader {
    pub const fn is_valid_signature(&self) -> bool {
        // Real nvlddmkm.sys accepts "NVDA" + any "NV__" client signature ("NV**", "NVDX", "NVGL", "NVKM").
        self.signature == NVL_ESC_SIGNATURE && (self.client_signature >> 16) == 0x4E56
    }

    pub const fn category(&self) -> EscapeCategory {
        EscapeCategory::from_escape_id(self.escape_id)
    }
}

impl Wire for NvlEscapeHeader {
    const SIZE: usize = NVL_ESC_HEADER_BYTES;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            signature: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            version: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            size: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            client_signature: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            escape_id: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            reserved0: [
                checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x18), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x1c), bytes, Self::SIZE)?,
            ],
            context_id: checked_read(le::u32_at(bytes, 0x20), bytes, Self::SIZE)?,
            reserved1: [
                checked_read(le::u32_at(bytes, 0x24), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x28), bytes, Self::SIZE)?,
                checked_read(le::u32_at(bytes, 0x2c), bytes, Self::SIZE)?,
            ],
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0x00..0x04].copy_from_slice(&self.signature.to_le_bytes());
        bytes[0x04..0x08].copy_from_slice(&self.version.to_le_bytes());
        bytes[0x08..0x0c].copy_from_slice(&self.size.to_le_bytes());
        bytes[0x0c..0x10].copy_from_slice(&self.client_signature.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(&self.escape_id.to_le_bytes());
        for (i, v) in self.reserved0.iter().enumerate() {
            put_u32(bytes, 0x14 + i * 4, *v, Self::SIZE)?;
        }
        bytes[0x20..0x24].copy_from_slice(&self.context_id.to_le_bytes());
        for (i, v) in self.reserved1.iter().enumerate() {
            put_u32(bytes, 0x24 + i * 4, *v, Self::SIZE)?;
        }
        Ok(())
    }
}

/// REA-verified 12-byte prefix wrapping `NvlEscapeHeader` on `\\.\NvAdminDevice`
/// `DeviceIoControl(IOCTL_NV_ADMIN_ESCAPE = 0x08DE0008)` (`nvcuda64.dll` `0x180285161..0x1802851cb`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct NvAdminIoctlHeader {
    pub adapter_id: u32,
    pub flags: u32,
    pub escape_size: u32,
}

impl Wire for NvAdminIoctlHeader {
    const SIZE: usize = 12;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            adapter_id: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            escape_size: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.adapter_id.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.flags.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.escape_size.to_le_bytes());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Internal clean-room diagnostic escape header (`NVWN`)
// ---------------------------------------------------------------------------

pub const NVWIN_ESCAPE_MAGIC: u32 = u32::from_le_bytes(*b"NVWN");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum NativeEscapeOp {
    QueryVersion = 1,
    QueryChipIdentity = 2,
    RmAlloc = 3,
    RmControl = 4,
    RmFree = 5,
}

impl NativeEscapeOp {
    pub const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            1 => Some(Self::QueryVersion),
            2 => Some(Self::QueryChipIdentity),
            3 => Some(Self::RmAlloc),
            4 => Some(Self::RmControl),
            5 => Some(Self::RmFree),
            _ => None,
        }
    }
}

/// 16-byte wire header for `nvdriver-windows` internal diagnostic escapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct EscapeHeader {
    pub magic: u32,
    pub op: u32,
    pub payload_size: u32,
    pub status: u32,
}

impl Wire for EscapeHeader {
    const SIZE: usize = 16;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            magic: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            op: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
            payload_size: checked_read(le::u32_at(bytes, 8), bytes, Self::SIZE)?,
            status: checked_read(le::u32_at(bytes, 12), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        bytes.fill(0);
        bytes[0..4].copy_from_slice(&self.magic.to_le_bytes());
        bytes[4..8].copy_from_slice(&self.op.to_le_bytes());
        bytes[8..12].copy_from_slice(&self.payload_size.to_le_bytes());
        bytes[12..16].copy_from_slice(&self.status.to_le_bytes());
        Ok(())
    }
}
