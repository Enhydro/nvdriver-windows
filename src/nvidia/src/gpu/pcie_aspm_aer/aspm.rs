//! Read-only PCIe Active State Power Management (ASPM) register decoders.
//!
//! Sources: public Microsoft Learn WDK pages
//! `PCI_EXPRESS_LINK_CAPABILITIES_REGISTER` and
//! `_PCI_EXPRESS_LINK_CONTROL_REGISTER`, plus the public PCI Express base
//! specification encodings. These decoders only read caller-provided words;
//! they never write Link Control or ASPM state.

/// Link Capabilities `ActiveStatePMSupport` field shift (bits 11:10).
pub const LINK_CAP_ASPM_SUPPORT_SHIFT: u32 = 10;
/// Link Capabilities `ActiveStatePMSupport` field mask.
pub const LINK_CAP_ASPM_SUPPORT_MASK: u32 = 0x0000_0c00;
/// Link Capabilities `L0sExitLatency` field shift (bits 14:12).
pub const LINK_CAP_L0S_EXIT_LATENCY_SHIFT: u32 = 12;
/// Link Capabilities `L0sExitLatency` field mask.
pub const LINK_CAP_L0S_EXIT_LATENCY_MASK: u32 = 0x0000_7000;
/// Link Capabilities `L1ExitLatency` field shift (bits 17:15).
pub const LINK_CAP_L1_EXIT_LATENCY_SHIFT: u32 = 15;
/// Link Capabilities `L1ExitLatency` field mask.
pub const LINK_CAP_L1_EXIT_LATENCY_MASK: u32 = 0x0003_8000;
/// Link Capabilities `ClockPowerManagement` bit (bit 18).
pub const LINK_CAP_CLOCK_POWER_MANAGEMENT: u32 = 1 << 18;
/// Link Control `ActiveStatePMControl` field shift (bits 1:0).
pub const LINK_CTL_ASPM_CONTROL_SHIFT: u16 = 0;
/// Link Control `ActiveStatePMControl` field mask.
pub const LINK_CTL_ASPM_CONTROL_MASK: u16 = 0x0003;

/// Advertised ASPM support from Link Capabilities bits 11:10.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspmSupport {
    /// `00b`: no ASPM support advertised.
    NotSupported,
    /// `01b`: L0s entry support.
    L0sOnly,
    /// `10b`: reserved encoding; kept distinct so logs do not invent support.
    Reserved,
    /// `11b`: L0s and L1 entry support.
    L0sAndL1,
}

/// Active State Power Management level selected/enabled by Link Control
/// bits 1:0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspmLevel {
    /// `00b`: L0s and L1 disabled.
    Disabled,
    /// `01b`: L0s enabled.
    L0s,
    /// `10b`: L1 enabled.
    L1,
    /// `11b`: L0s and L1 enabled.
    L0sAndL1,
}

/// Decoded ASPM capability/control pair for a read-only diagnostic log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AspmDecode {
    /// Advertised support from Link Capabilities.
    pub support: AspmSupport,
    /// Raw enabled level from Link Control.
    pub enabled: AspmLevel,
    /// Effective level: enabled level intersected with advertised support.
    /// Reserved support fails closed to `Disabled` instead of guessing.
    pub negotiated: AspmLevel,
    /// 3-bit L0s exit latency code (Link Capabilities bits 14:12).
    pub l0s_exit_latency: u8,
    /// 3-bit L1 exit latency code (Link Capabilities bits 17:15).
    pub l1_exit_latency: u8,
    /// ClockPowerManagement capability bit (Link Capabilities bit 18).
    pub clock_power_management: bool,
}

/// Decode Link Capabilities `ActiveStatePMSupport` (bits 11:10).
pub const fn decode_aspm_support(link_capabilities: u32) -> AspmSupport {
    match (link_capabilities & LINK_CAP_ASPM_SUPPORT_MASK) >> LINK_CAP_ASPM_SUPPORT_SHIFT {
        0 => AspmSupport::NotSupported,
        1 => AspmSupport::L0sOnly,
        2 => AspmSupport::Reserved,
        _ => AspmSupport::L0sAndL1,
    }
}

/// Decode Link Control `ActiveStatePMControl` (bits 1:0).
pub const fn decode_aspm_control(link_control: u16) -> AspmLevel {
    match (link_control & LINK_CTL_ASPM_CONTROL_MASK) >> LINK_CTL_ASPM_CONTROL_SHIFT {
        0 => AspmLevel::Disabled,
        1 => AspmLevel::L0s,
        2 => AspmLevel::L1,
        _ => AspmLevel::L0sAndL1,
    }
}

/// Map advertised support to the two L0s/L1 capability bits.
const fn support_bits(support: AspmSupport) -> u8 {
    match support {
        AspmSupport::NotSupported | AspmSupport::Reserved => 0,
        AspmSupport::L0sOnly => 1,
        AspmSupport::L0sAndL1 => 3,
    }
}

/// Map a decoded control level to the two L0s/L1 enable bits.
const fn level_bits(level: AspmLevel) -> u8 {
    match level {
        AspmLevel::Disabled => 0,
        AspmLevel::L0s => 1,
        AspmLevel::L1 => 2,
        AspmLevel::L0sAndL1 => 3,
    }
}

/// Map two L0s/L1 enable bits back to a decoded ASPM level.
const fn level_from_bits(bits: u8) -> AspmLevel {
    match bits & 0x3 {
        0 => AspmLevel::Disabled,
        1 => AspmLevel::L0s,
        2 => AspmLevel::L1,
        _ => AspmLevel::L0sAndL1,
    }
}

/// Decode a Link Capabilities word and Link Control word into one
/// read-only ASPM record. The capability/control words are never modified.
pub const fn decode_aspm(link_capabilities: u32, link_control: u16) -> AspmDecode {
    let support = decode_aspm_support(link_capabilities);
    let enabled = decode_aspm_control(link_control);
    let negotiated = level_from_bits(level_bits(enabled) & support_bits(support));
    AspmDecode {
        support,
        enabled,
        negotiated,
        l0s_exit_latency: ((link_capabilities & LINK_CAP_L0S_EXIT_LATENCY_MASK)
            >> LINK_CAP_L0S_EXIT_LATENCY_SHIFT) as u8,
        l1_exit_latency: ((link_capabilities & LINK_CAP_L1_EXIT_LATENCY_MASK)
            >> LINK_CAP_L1_EXIT_LATENCY_SHIFT) as u8,
        clock_power_management: (link_capabilities & LINK_CAP_CLOCK_POWER_MANAGEMENT) != 0,
    }
}

#[cfg(test)]
#[path = "aspm/tests.rs"]
mod tests;
