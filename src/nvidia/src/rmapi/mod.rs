//! Clean-room RM server, `NvlEscapeHeader` dispatcher, `\\.\NvAdminDevice` unwrap,
//! core `NV0000`/`NV0080`/`NV2080` RM controls, and `KMTQAITYPE_UMDRIVERPRIVATE` serializer.
//! Mirrors `nvdriver/src/nvidia/src/rmapi/` with zero unsafe code.

pub mod controls;
pub use controls::fill_gr_info_entries;

/// Standard NVIDIA RM root/device/subdevice class IDs.
pub mod rm_class {
    pub const NV01_ROOT: u32 = 0x0000_0000;
    pub const NV01_ROOT_NON_PRIV: u32 = 0x0000_0001;
    pub const NV01_ROOT_CLIENT: u32 = 0x0000_0041;
    pub const NV01_DEVICE_0: u32 = 0x0000_0080;
    pub const NV20_SUBDEVICE_0: u32 = 0x0000_2080;
}

mod bounds;

mod identity;
pub use identity::*;

mod server;
pub use server::*;

mod server_objects;

mod server_controls;

mod server_escape;

mod server_admin;

mod escape_dispatch;
pub use escape_dispatch::*;

mod umdriver_private;
pub use umdriver_private::*;

mod gpu_mmu;
pub use gpu_mmu::*;

mod driver_caps;
pub use driver_caps::*;

mod segments;
pub use segments::*;

#[cfg(test)]
use bounds::read_u32_le;

#[cfg(test)]
use bounds::read_u64_le;

#[cfg(test)]
use server::GPU_VA_BASE;

#[cfg(test)]
use crate::gpu::gsp_rpc::func as gsp_func;

#[cfg(test)]
use crate::gpu::gsp_rpc::MSG_PAGE_BYTES;

#[cfg(test)]
use crate::gpu::gsp_transport::GspBootHost;

#[cfg(test)]
use crate::gpu::gsp_transport::RingIndices;

#[cfg(test)]
use crate::gpu::ProbedIdentity;

#[cfg(test)]
use nv_win_abi::wddm::esc_id;

#[cfg(test)]
use nv_win_abi::wddm::CommonProcessAdapterInfo;

#[cfg(test)]
use nv_win_abi::wddm::KmdAdapterInfo;

#[cfg(test)]
use nv_win_abi::wddm::KmdCudaP2pCaps;

#[cfg(test)]
use nv_win_abi::wddm::KmdCudaSyncObj;

#[cfg(test)]
use nv_win_abi::wddm::KmdVramMemoryInfo;

#[cfg(test)]
use nv_win_abi::wddm::NvAdminEnumAdapters;

#[cfg(test)]
use nv_win_abi::wddm::NvAdminIoctlHeader;

#[cfg(test)]
use nv_win_abi::wddm::NvlEscapeHeader;

#[cfg(test)]
use nv_win_abi::wddm::QueryGpuMmuCaps;

#[cfg(test)]
use nv_win_abi::wddm::RmAlloc21;

#[cfg(test)]
use nv_win_abi::wddm::RmAllocContextDma2;

#[cfg(test)]
use nv_win_abi::wddm::RmAllocInlineHeader;

#[cfg(test)]
use nv_win_abi::wddm::RmAllocMemory64;

#[cfg(test)]
use nv_win_abi::wddm::RmBindContextDma;

#[cfg(test)]
use nv_win_abi::wddm::RmConfigGet;

#[cfg(test)]
use nv_win_abi::wddm::RmControlInlineHeader;

#[cfg(test)]
use nv_win_abi::wddm::RmMapMemoryDma;

#[cfg(test)]
use nv_win_abi::wddm::RmShare;

#[cfg(test)]
use nv_win_abi::wddm::RmUnmapMemoryDma;

#[cfg(test)]
use nv_win_abi::wddm::RmVidHeapControl;

#[cfg(test)]
use nv_win_abi::wddm::NVL_ESC_CLIENT_SIGNATURE;

#[cfg(test)]
use nv_win_abi::wddm::NVL_ESC_HEADER_BYTES;

#[cfg(test)]
use nv_win_abi::wddm::NVL_ESC_KMD_SIGNATURE;

#[cfg(test)]
use nv_win_abi::wddm::NVL_ESC_SIGNATURE;

#[cfg(test)]
use nv_win_abi::wddm::NVL_ESC_STATUS_SUCCESS;

#[cfg(test)]
use nv_win_abi::wddm::UMDRIVERPRIVATE_COMPACT_SIZE;

#[cfg(test)]
use nv_win_abi::wddm::UMDRIVERPRIVATE_SIZE_582;

#[cfg(test)]
use nv_win_abi::wddm::UMDRIVERPRIVATE_SIZE_621;

#[cfg(test)]
use nv_win_abi::NvStatus;

#[cfg(test)]
use nv_win_abi::RmAlloc;

#[cfg(test)]
use nv_win_abi::RmFree;

#[cfg(test)]
use nv_win_abi::Wire;

#[cfg(test)]
mod tests;
