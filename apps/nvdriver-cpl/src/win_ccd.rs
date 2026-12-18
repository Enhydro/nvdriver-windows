//! Read-only Windows CCD queries. The FFI layouts below mirror the public
//! DISPLAYCONFIG structures; decoding and formatting stay platform-neutral.

mod snapshots;
#[cfg(windows)]
mod win32;

pub use snapshots::{
    decode_pixel_format, group_scanout_paths, topology_from_snapshots, AdvancedColorState,
    CcdPathSnapshot, CcdSourceMode, CcdTargetMode, ScanoutPath, ScanoutPaths,
};
#[cfg(windows)]
pub use snapshots::{query_scanout_paths, query_topology, WinCcdApplier};

#[cfg(test)]
mod tests;
