//! Clean-room Windows WDDM DDI constants and REA-verified NVIDIA Windows escape envelopes.
//!
//! Provenance `[A]`:
//! - `DXGKDDI_INTERFACE_VERSION_*` whitelist and `IOCTL_DXGK_INITIALIZE_{V1,V2}` verified
//!   from `621.47` `nvlddmkm.sys` `displib!DxgkInitialize` (`0x1400e2b1c`) & `DriverEntry` (`0x1461f00b0`).
//! - `NvlEscapeHeader` (`0x30` bytes) and `NvAdminIoctlHeader` (`0x0c` bytes, `0x08DE0008`)
//!   verified from `621.47` `nvlddmkm.sys` (`0x140e4d0f0`) and `nvcuda64.dll` (`0x180283f40`, `0x18028511b`, `0x18041260c`).

mod wire_helpers;

mod versions;
pub use versions::*;

mod escape_envelope;
pub use escape_envelope::{esc_id, *};

mod escape_admin;
pub use escape_admin::*;

mod escape_memory;
pub use escape_memory::*;

mod query_codecs;
pub use query_codecs::*;

mod nvml_codecs;
pub use nvml_codecs::*;

#[cfg(test)]
use crate::Wire;

#[cfg(test)]
mod tests;
