//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GA10x GSP-RM channel object
//! hierarchy allocation/control model, byte-exact parameter encoders,
//! deterministic bringup/teardown/rollback planning, bounds-checked reply
//! decoders, and `submit_model::RingConfig` integration seam.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header provenance (`~/nvdriver-ref/open-gpu-kernel-modules`):
//! - `src/common/sdk/nvidia/inc/class/cl0000.h` (`NV01_ROOT = 0x0`, `NV0000_ALLOC_PARAMETERS`, lines 42-52)
//! - `src/common/sdk/nvidia/inc/nvos.h` (`NV01_ROOT_CLIENT = 0x41` line 186, `NVOS02_FLAGS_*` lines 192-287,
//!   `NVOS32_TYPE_*` lines 892-900, `NVOS32_ATTR_*` lines 1075-1119, `NVOS32_ALLOC_FLAGS_*` lines 1469-1479,
//!   `NV_MEMORY_ALLOCATION_PARAMS` lines 1625-1659, `NV_GR_ALLOCATION_PARAMETERS` lines 2737-2742,
//!   `NV_CHANNEL_GROUP_ALLOCATION_PARAMETERS` lines 2913-2923, `NV_VASPACE_ALLOCATION_PARAMETERS` lines 3162-3172)
//! - `src/common/sdk/nvidia/inc/class/cl003e.h` (`NV01_MEMORY_SYSTEM = 0x3e`, line 33)
//! - `src/common/sdk/nvidia/inc/class/cl0040.h` (`NV01_MEMORY_LOCAL_USER = 0x40`, line 34)
//! - `src/common/sdk/nvidia/inc/class/cl0070.h` (`NV01_MEMORY_VIRTUAL = 0x70`, line 32)
//! - `src/common/sdk/nvidia/inc/class/cl0080.h` (`NV01_DEVICE_0 = 0x80` line 36, `NV0080_ALLOC_PARAMETERS` lines 54-64)
//! - `src/common/sdk/nvidia/inc/class/cl2080.h` (`NV20_SUBDEVICE_0 = 0x2080` line 36, `NV2080_ALLOC_PARAMETERS` lines 43-45)
//! - `src/common/sdk/nvidia/inc/class/cl2080_notification.h` (`NV2080_ENGINE_TYPE_*` lines 287-379)
//! - `src/common/sdk/nvidia/inc/class/cl90f1.h` (`FERMI_VASPACE_A = 0x90f1`, line 33)
//! - `src/common/sdk/nvidia/inc/class/cla06c.h` (`KEPLER_CHANNEL_GROUP_A = 0xa06c`, line 33)
//! - `src/common/sdk/nvidia/inc/class/clc56f.h` (`AMPERE_CHANNEL_GPFIFO_A = 0xc56f`, line 43)
//! - `src/common/sdk/nvidia/inc/class/clc6b5.h` (`AMPERE_DMA_COPY_A = 0xc6b5`, line 33)
//! - `src/common/sdk/nvidia/inc/class/clc6b5sw.h` (`NVC6B5_ALLOCATION_PARAMETERS`, lines 46-53)
//! - `src/common/sdk/nvidia/inc/class/clc6c0.h` (`AMPERE_COMPUTE_A = 0xc6c0`, line 32)
//! - `src/common/sdk/nvidia/inc/class/clc697.h` (`AMPERE_A = 0xc697`, line 32)
//! - `src/common/sdk/nvidia/inc/alloc/alloc_channel.h` (`NV_MEMORY_DESC_PARAMS` lines 37-42,
//!   `NVOS04_FLAGS_*` lines 201-250, `NV_CHANNEL_ALLOC_PARAMS` lines 296-349)
//! - `src/common/sdk/nvidia/inc/nvlimits.h` (`NV_MAX_SUBDEVICES = 8` line 42, `NV_PROC_NAME_MAX_LENGTH = 100` line 47)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrla06c.h` (`NVA06C_CTRL_CMD_GPFIFO_SCHEDULE = 0xa06c0101`, lines 97-101)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrla06f/ctrla06fgpfifo.h` (`NVA06F_CTRL_CMD_GPFIFO_SCHEDULE = 0xa06f0103`, lines 66-73)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrlc36f.h` (`NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN = 0xc36f0108`, lines 79-85)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080gpu.h` (`NV2080_CTRL_CMD_GPU_GET_ENGINES*` lines 750-769,
//!   `NV2080_CTRL_GPU_PROMOTE_CTX*` lines 874-953)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fifo.h` (`NV2080_CTRL_CMD_FIFO_GET_*` lines 85-331, 515-556)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080internal.h` (`NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO` lines 537-558)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080gr.h` (`NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND = 0x20801208`, lines 610-619)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080fb.h` (`ADDR_SYSMEM = 1`, `ADDR_FBMEM = 2`, lines 171-172)
//! - `src/nvidia/inc/kernel/os/nv_memory_type.h` (`NV_MEMORY_CACHED = 0`, `NV_MEMORY_UNCACHED = 1`, `NV_MEMORY_WRITECOMBINED = 2`, lines 30-32)

#[cfg(test)]
mod tests;

mod constants;
pub use constants::*;

mod wire_layouts;

mod status;
pub use status::*;

mod buffers;

mod params_alloc;
pub use params_alloc::*;

mod params_controls;
pub use params_controls::*;

mod model_types;
pub use model_types::*;

mod bringup_plan;

mod bringup_steps;

mod reply_decoders;
pub use reply_decoders::*;

#[cfg(test)]
use crate::gpu::submit_model::FenceWidth;
#[cfg(test)]
use wire_layouts::{
    WireNv0000AllocParams, WireNv0080AllocParams, WireNv2080AllocParams, WireNv2080FifoDeviceEntry,
    WireNv2080FifoGetChannelMemInfoParams, WireNv2080FifoGetInfoParams,
    WireNv2080GpuPromoteCtxParams, WireNv2080GrCtxswZcullBindParams, WireNvChannelAllocParams,
    WireNvChannelGroupAllocParams, WireNvMemoryAllocParams, WireNvVaSpaceAllocParams,
};
