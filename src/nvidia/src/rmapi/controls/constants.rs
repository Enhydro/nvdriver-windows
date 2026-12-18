/// Unlocked capability bits advertised in `NV0000_CTRL_CMD_SYSTEM_GET_P2P_CAPS*`.
pub const P2P_CAPS_UNLOCKED_MASK: u32 = (1 << 0) // READ
    | (1 << 1) // WRITE
    | (1 << 4) // BAR1_P2P
    | (1 << 5); // ATOMICS_CAPABLE

/// Unlocked system feature mask (`NV0000_CTRL_CMD_SYSTEM_GET_FEATURES`).
pub const SYSTEM_FEATURES_UNLOCKED_MASK: u32 = (1 << 0) // Resizable BAR
    | (1 << 1) // Dynamic BAR1 P2P
    | (1 << 2) // Unprivileged profiling
    | (1 << 3); // Unrestricted NVENC sessions

/// Unrestricted concurrent NVENC sessions reported by `nvdriver-windows`.
pub const NVENC_SESSIONS_UNLIMITED: u32 = 0xFFFF;
