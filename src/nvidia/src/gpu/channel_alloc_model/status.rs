// ---------------------------------------------------------------------------
// Errors & Decoded RM Status
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAllocError {
    BufferTooSmall,
    InvalidInput,
    InvalidCapacity,
    InvalidEngineMask,
    InvalidPageSize,
    ZeroVram,
    HandleExhausted,
    VaRangeOverflow,
    StepOutOfRange,
    UnsupportedArch,
    BadReplyCount,
    MissingReplyData,
    ScheduleValidation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RmStatusKind {
    Ok,
    Generic,
    InvalidArgument,
    InvalidObjectHandle,
    InvalidChannel,
    InvalidState,
    InvalidParamStruct,
    NotSupported,
    InsufficientResources,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodedRmStatus {
    pub raw: u32,
    pub kind: RmStatusKind,
}

impl DecodedRmStatus {
    pub const fn is_ok(self) -> bool {
        self.raw == 0
    }
}

/// Decodes raw 32-bit `NV_STATUS` (`nvstatuscodes.h` common values).
pub const fn decode_rm_status(raw: u32) -> DecodedRmStatus {
    let kind = match raw {
        0x0000_0000 => RmStatusKind::Ok,
        0x0000_0001 => RmStatusKind::Generic,
        0x0000_0019 => RmStatusKind::InsufficientResources,
        0x0000_001f => RmStatusKind::InvalidArgument,
        0x0000_0020 => RmStatusKind::InvalidChannel,
        0x0000_002d => RmStatusKind::InvalidObjectHandle,
        0x0000_0038 => RmStatusKind::InvalidState,
        0x0000_0056 => RmStatusKind::NotSupported,
        0x0000_0065 => RmStatusKind::InvalidParamStruct,
        _ => RmStatusKind::Other,
    };
    DecodedRmStatus { raw, kind }
}
