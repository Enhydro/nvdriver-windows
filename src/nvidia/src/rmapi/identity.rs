use crate::gpu::ProbedIdentity;

/// NUL-terminated product name reported for the probed GPU (`KMD_ADAPTER_INFO`, `NV0000` GPU name).
///
/// `[A]` Ampere GA104 (`boot_id.implementation == 4`) is the GeForce RTX 3070 (`10de:2484`, the only GA104 SKU in
/// the VFIO bring-up rig); other Ampere parts report the GA102 representative. `ProbedIdentity` carries no PCI
/// device id yet, so other GA104 SKUs (3070 Ti, 3060 Ti, A4000) are reported as the 3070.
pub fn adapter_product_name(identity: Option<ProbedIdentity>) -> &'static [u8] {
    use crate::gpu::chip_arch::ArchFamily;
    match identity {
        Some(id) => match id.arch_family {
            ArchFamily::Volta => b"NVIDIA Tesla V100-SXM2-32GB\0",
            ArchFamily::Hopper => b"NVIDIA H100\0",
            ArchFamily::Ada => b"NVIDIA GeForce RTX 4090\0",
            ArchFamily::Ampere if id.boot_id.implementation == 4 => b"NVIDIA GeForce RTX 3070\0",
            ArchFamily::Ampere => b"NVIDIA GeForce RTX 3090\0",
            _ => b"NVIDIA GeForce RTX 5090\0",
        },
        None => b"NVIDIA GeForce RTX 5090\0",
    }
}

/// Default local VRAM bytes for architectures whose BAR0 probe is unavailable: `Some(8 GiB)` for GA104 (RTX 3070).
pub fn default_probed_vram_bytes(identity: Option<ProbedIdentity>) -> Option<u64> {
    match identity {
        Some(id)
            if id.arch_family == crate::gpu::chip_arch::ArchFamily::Ampere
                && id.boot_id.implementation == 4 =>
        {
            Some(8u64 << 30)
        }
        _ => None,
    }
}

/// `[A]` nouveau `ga102_fb_vidmem_size`: BAR0 `0x1183a4` holds the FB size in MiB on the GA102 family (incl. GA104).
pub const GA102_FB_SIZE_MIB_REG: u32 = 0x0011_83a4;

/// Converts the raw `GA102_FB_SIZE_MIB_REG` value to bytes, rejecting dead/garbage reads (`0`, `0xffff_ffff`,
/// `0xbadf....`, anything above 256 GiB).
pub fn ga102_fb_size_bytes(raw_mib: u32) -> Option<u64> {
    if raw_mib == 0 || raw_mib > 262_144 {
        None
    } else {
        Some(u64::from(raw_mib) << 20)
    }
}
