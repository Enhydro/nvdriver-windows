//! Read-only PCIe Advanced Error Reporting (AER) capability decoders.
//!
//! Sources: public Microsoft Learn WDK pages
//! `PCI_EXPRESS_AER_CAPABILITY`,
//! `PCI_EXPRESS_UNCORRECTABLE_ERROR_STATUS`,
//! `PCI_EXPRESS_UNCORRECTABLE_ERROR_SEVERITY`, and
//! `PCI_EXPRESS_CORRECTABLE_ERROR_STATUS`, plus the public PCI Express base
//! specification encodings. Classification is for diagnostic logging only:
//! no register writes, no recovery claim.
//!
//! Endpoint capability word layout (enhanced capability header first,
//! 32-bit little-endian dwords): `[0]` header, `[1]` uncorrectable error
//! status, `[2]` uncorrectable error mask, `[3]` uncorrectable error
//! severity, `[4]` correctable error status, `[5]` correctable error mask,
//! `[6]` AER capabilities and control. Only status/severity fields are
//! classified; masks and header log are not interpreted here.

/// Minimum endpoint AER capability words needed for status classification.
pub const AER_MIN_WORDS: usize = 7;
/// Minimum endpoint AER capability bytes needed for status classification.
pub const AER_MIN_BYTES: usize = AER_MIN_WORDS * 4;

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
    /// Uncorrectable error status register.
    pub uncorrectable_status: u32,
    /// Uncorrectable error mask register.
    pub uncorrectable_mask: u32,
    /// Uncorrectable error severity register (severity 1 = fatal).
    pub uncorrectable_severity: u32,
    /// Correctable error status register.
    pub correctable_status: u32,
    /// Correctable error mask register.
    pub correctable_mask: u32,
    /// AER capabilities and control register.
    pub capabilities_and_control: u32,
    /// Classification derived from the status/severity words.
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

fn truncated(got_words: usize) -> DecodeError {
    DecodeError::TruncatedWords {
        need_words: AER_MIN_WORDS,
        got_words,
    }
}

fn copy_words(words: &[u32]) -> Option<[u32; AER_MIN_WORDS]> {
    let mut fields = [0u32; AER_MIN_WORDS];
    let mut index = 0usize;
    while index < AER_MIN_WORDS {
        let word = words.get(index).copied()?;
        if let Some(slot) = fields.get_mut(index) {
            *slot = word;
        }
        index += 1;
    }
    Some(fields)
}

fn capability_from_words(fields: [u32; AER_MIN_WORDS]) -> AerCapability {
    let [header, uncorrectable_status, uncorrectable_mask, uncorrectable_severity, correctable_status, correctable_mask, capabilities_and_control] =
        fields;
    let status = decode_aer_status(
        uncorrectable_status,
        uncorrectable_severity,
        correctable_status,
    );
    AerCapability {
        header,
        uncorrectable_status,
        uncorrectable_mask,
        uncorrectable_severity,
        correctable_status,
        correctable_mask,
        capabilities_and_control,
        status,
    }
}

/// Decode endpoint AER capability dwords (header first) into raw fields and
/// a status classification. Trailing words beyond the minimum are ignored;
/// fewer than `AER_MIN_WORDS` fail closed.
pub fn decode_aer_capability(words: &[u32]) -> Result<AerCapability, DecodeError> {
    let fields = copy_words(words).ok_or_else(|| truncated(words.len()))?;
    Ok(capability_from_words(fields))
}

fn le_dword(bytes: &[u8], word_index: usize) -> Option<u32> {
    let offset = word_index.checked_mul(4)?;
    let end = offset.checked_add(4)?;
    let chunk = bytes.get(offset..end)?;
    let array: [u8; 4] = chunk.try_into().ok()?;
    Some(u32::from_le_bytes(array))
}

fn le_words(bytes: &[u8]) -> Option<[u32; AER_MIN_WORDS]> {
    let mut words = [0u32; AER_MIN_WORDS];
    let mut index = 0usize;
    while index < AER_MIN_WORDS {
        let word = le_dword(bytes, index)?;
        if let Some(slot) = words.get_mut(index) {
            *slot = word;
        }
        index += 1;
    }
    Some(words)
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
        return Err(truncated(bytes.len() / 4));
    }
    let fields = le_words(bytes).ok_or_else(|| truncated(bytes.len() / 4))?;
    Ok(capability_from_words(fields))
}

#[cfg(test)]
#[path = "aer/tests.rs"]
mod tests;
