//! Pure read-only PCIe ASPM and AER configuration-word decoders.
//!
//! Evidence `[A]`: field positions follow public Microsoft Learn WDK
//! register pages (cited in each submodule) and the public PCI Express
//! specification encodings. Decoders consume caller-provided config
//! words/bytes and return plain values for diagnostic logging only:
//! no configuration-space access, no MMIO, and no write path. Link
//! Control and ASPM remain owned by firmware/`pci.sys`
//! (docs/POWER_AER_MULTIGPU_SPEC.md §3).

pub mod aer;
pub mod aspm;

pub use aer::{
    decode_aer_capability, decode_aer_config_bytes, decode_aer_status, AerCapability,
    AerErrorClass, AerStatus, DecodeError, AER_MIN_BYTES, AER_MIN_WORDS,
};
pub use aspm::{
    decode_aspm, decode_aspm_control, decode_aspm_support, AspmDecode, AspmLevel, AspmSupport,
    LINK_CAP_ASPM_SUPPORT_MASK, LINK_CAP_ASPM_SUPPORT_SHIFT, LINK_CAP_CLOCK_POWER_MANAGEMENT,
    LINK_CAP_L0S_EXIT_LATENCY_MASK, LINK_CAP_L0S_EXIT_LATENCY_SHIFT, LINK_CAP_L1_EXIT_LATENCY_MASK,
    LINK_CAP_L1_EXIT_LATENCY_SHIFT, LINK_CTL_ASPM_CONTROL_MASK, LINK_CTL_ASPM_CONTROL_SHIFT,
};
