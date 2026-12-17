//! Pure read-only PCIe ASPM and AER configuration-word decoders.
//!
//! Evidence `[A]`: field positions follow the public Microsoft Learn WDK
//! register pages (`PCI_EXPRESS_LINK_CAPABILITIES_REGISTER`,
//! `_PCI_EXPRESS_LINK_CONTROL_REGISTER`, `PCI_EXPRESS_AER_CAPABILITY`,
//! `PCI_EXPRESS_UNCORRECTABLE_ERROR_STATUS`,
//! `PCI_EXPRESS_UNCORRECTABLE_ERROR_SEVERITY`, and
//! `PCI_EXPRESS_CORRECTABLE_ERROR_STATUS`) and the public PCI Express
//! specification field encodings. These functions are pure: they consume
//! caller-provided configuration words/bytes and return plain values for
//! diagnostic logging only. There is no configuration-space access, no
//! MMIO, and no write path; Link Control and ASPM remain owned by
//! firmware/`pci.sys` (docs/POWER_AER_MULTIGPU_SPEC.md §3).
//!
//! AER endpoint capability word layout (enhanced capability header first,
//! 32-bit little-endian dwords): `[0]` header, `[1]` uncorrectable error
//! status, `[2]` uncorrectable error mask, `[3]` uncorrectable error
//! severity, `[4]` correctable error status, `[5]` correctable error mask,
//! `[6]` AER capabilities and control. Only the status/severity fields are
//! classified; masks and header log are not interpreted here.

/// Link Capabilities `ActiveStatePMSupport` field (bits 11:10).
pub const LINK_CAP_ASPM_SUPPORT_SHIFT: u32 = 10;
pub const LINK_CAP_ASPM_SUPPORT_MASK: u32 = 0x0000_0c00;
/// Link Capabilities `L0sExitLatency` field (bits 14:12).
pub const LINK_CAP_L0S_EXIT_LATENCY_SHIFT: u32 = 12;
pub const LINK_CAP_L0S_EXIT_LATENCY_MASK: u32 = 0x0000_7000;
/// Link Capabilities `L1ExitLatency` field (bits 17:15).
pub const LINK_CAP_L1_EXIT_LATENCY_SHIFT: u32 = 15;
pub const LINK_CAP_L1_EXIT_LATENCY_MASK: u32 = 0x0003_8000;
/// Link Capabilities `ClockPowerManagement` bit (bit 18).
pub const LINK_CAP_CLOCK_POWER_MANAGEMENT: u32 = 1 << 18;

/// Link Control `ActiveStatePMControl` field (bits 1:0).
pub const LINK_CTL_ASPM_CONTROL_SHIFT: u16 = 0;
pub const LINK_CTL_ASPM_CONTROL_MASK: u16 = 0x0003;

/// Minimum endpoint AER capability words needed for status classification.
pub const AER_MIN_WORDS: usize = 7;
/// Minimum endpoint AER capability bytes needed for status classification.
pub const AER_MIN_BYTES: usize = AER_MIN_WORDS * 4;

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

const fn support_bits(support: AspmSupport) -> u8 {
    match support {
        AspmSupport::NotSupported | AspmSupport::Reserved => 0,
        AspmSupport::L0sOnly => 1,
        AspmSupport::L0sAndL1 => 3,
    }
}

const fn level_bits(level: AspmLevel) -> u8 {
    match level {
        AspmLevel::Disabled => 0,
        AspmLevel::L0s => 1,
        AspmLevel::L1 => 2,
        AspmLevel::L0sAndL1 => 3,
    }
}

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

/// AER severity classification for logging only. Uncorrectable takes
/// precedence over correctable; inside uncorrectable, fatal takes
/// precedence over nonfatal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AerErrorClass {
    /// No correctable or uncorrectable status bit set.
    None,
    /// Correctable status bits only.
    Correctable,
    /// Uncorrectable status bits with severity bit clear, no fatal bits.
    NonFatal,
    /// At least one uncorrectable status bit with its severity bit set.
    Fatal,
}

/// Classification of the three AER status/severity words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AerStatus {
    /// Overall class; never claims recovery or reset.
    pub class: AerErrorClass,
    /// `uncorrectable_status & uncorrectable_severity` (severity 1 = fatal).
    pub fatal_bits: u32,
    /// `uncorrectable_status & !uncorrectable_severity`.
    pub nonfatal_bits: u32,
    /// Correctable status bits (all observed bits, no mask filtering).
    pub correctable_bits: u32,
}

/// Decode AER uncorrectable status/severity and correctable status into a
/// classification. Per the WDK severity page, a set severity bit marks
/// that reported uncorrectable error as fatal.
pub const fn decode_aer_status(
    uncorrectable_status: u32,
    uncorrectable_severity: u32,
    correctable_status: u32,
) -> AerStatus {
    let fatal_bits = uncorrectable_status & uncorrectable_severity;
    let nonfatal_bits = uncorrectable_status & !uncorrectable_severity;
    let class = if fatal_bits != 0 {
        AerErrorClass::Fatal
    } else if nonfatal_bits != 0 {
        AerErrorClass::NonFatal
    } else if correctable_status != 0 {
        AerErrorClass::Correctable
    } else {
        AerErrorClass::None
    };
    AerStatus {
        class,
        fatal_bits,
        nonfatal_bits,
        correctable_bits: correctable_status,
    }
}

/// Decoded endpoint AER capability words used for diagnostic logging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AerCapability {
    /// Enhanced capability header word (not interpreted here).
    pub header: u32,
    pub uncorrectable_status: u32,
    pub uncorrectable_mask: u32,
    pub uncorrectable_severity: u32,
    pub correctable_status: u32,
    pub correctable_mask: u32,
    pub capabilities_and_control: u32,
    pub status: AerStatus,
}

/// Errors from malformed/truncated read-only config input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Fewer dwords than the endpoint AER capability minimum.
    TruncatedWords { need_words: usize, got_words: usize },
    /// Byte input is not a whole number of little-endian dwords.
    MisalignedBytes { len_bytes: usize },
}

/// Decode endpoint AER capability dwords (header first) into raw fields and
/// a status classification. Trailing words beyond the minimum are ignored;
/// fewer than `AER_MIN_WORDS` fail closed.
pub fn decode_aer_capability(words: &[u32]) -> Result<AerCapability, DecodeError> {
    if words.len() < AER_MIN_WORDS {
        return Err(DecodeError::TruncatedWords {
            need_words: AER_MIN_WORDS,
            got_words: words.len(),
        });
    }
    let (header, uncorrectable_status, uncorrectable_mask, uncorrectable_severity) = match (
        words.first().copied(),
        words.get(1).copied(),
        words.get(2).copied(),
        words.get(3).copied(),
    ) {
        (Some(h), Some(us), Some(um), Some(sev)) => (h, us, um, sev),
        _ => {
            return Err(DecodeError::TruncatedWords {
                need_words: AER_MIN_WORDS,
                got_words: words.len(),
            });
        }
    };
    let (correctable_status, correctable_mask, capabilities_and_control) = match (
        words.get(4).copied(),
        words.get(5).copied(),
        words.get(6).copied(),
    ) {
        (Some(cs), Some(cm), Some(cc)) => (cs, cm, cc),
        _ => {
            return Err(DecodeError::TruncatedWords {
                need_words: AER_MIN_WORDS,
                got_words: words.len(),
            });
        }
    };
    let status = decode_aer_status(
        uncorrectable_status,
        uncorrectable_severity,
        correctable_status,
    );
    Ok(AerCapability {
        header,
        uncorrectable_status,
        uncorrectable_mask,
        uncorrectable_severity,
        correctable_status,
        correctable_mask,
        capabilities_and_control,
        status,
    })
}

fn le_dword(bytes: &[u8], word_index: usize) -> Option<u32> {
    let offset = word_index.checked_mul(4)?;
    let end = offset.checked_add(4)?;
    let chunk = bytes.get(offset..end)?;
    let array: [u8; 4] = chunk.try_into().ok()?;
    Some(u32::from_le_bytes(array))
}

/// Decode little-endian config bytes starting at the AER enhanced
/// capability header. Length must be a whole number of dwords and at least
/// `AER_MIN_BYTES`; malformed lengths fail closed without reading past the
/// supplied slice.
pub fn decode_aer_config_bytes(bytes: &[u8]) -> Result<AerCapability, DecodeError> {
    if !bytes.len().is_multiple_of(4) {
        return Err(DecodeError::MisalignedBytes {
            len_bytes: bytes.len(),
        });
    }
    if bytes.len() < AER_MIN_BYTES {
        return Err(DecodeError::TruncatedWords {
            need_words: AER_MIN_WORDS,
            got_words: bytes.len() / 4,
        });
    }
    let mut words = [0u32; AER_MIN_WORDS];
    let mut index = 0usize;
    while index < AER_MIN_WORDS {
        let word = match le_dword(bytes, index) {
            Some(value) => value,
            None => {
                return Err(DecodeError::TruncatedWords {
                    need_words: AER_MIN_WORDS,
                    got_words: bytes.len() / 4,
                });
            }
        };
        if let Some(slot) = words.get_mut(index) {
            *slot = word;
        }
        index += 1;
    }
    decode_aer_capability(&words)
}

#[cfg(test)]
#[path = "pcie_aspm_aer/tests.rs"]
mod tests;
