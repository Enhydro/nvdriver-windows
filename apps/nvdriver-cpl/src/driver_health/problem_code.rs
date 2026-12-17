//! Public SetupAPI problem-code (`CM_PROB_*`) constants and classification.
//! Values/names: public Windows `cfg.h` and Device Manager error-code table.

pub const CM_PROB_NONE: u32 = 0x0000_0000;
pub const CM_PROB_NOT_CONFIGURED: u32 = 0x0000_0001;
pub const CM_PROB_DEVLOADER_FAILED: u32 = 0x0000_0002;
pub const CM_PROB_OUT_OF_MEMORY: u32 = 0x0000_0003;
pub const CM_PROB_ENTRY_IS_WRONG_TYPE: u32 = 0x0000_0004;
pub const CM_PROB_LACKED_ARBITRATOR: u32 = 0x0000_0005;
pub const CM_PROB_BOOT_CONFIG_CONFLICT: u32 = 0x0000_0006;
pub const CM_PROB_FAILED_FILTER: u32 = 0x0000_0007;
pub const CM_PROB_DEVLOADER_NOT_FOUND: u32 = 0x0000_0008;
pub const CM_PROB_INVALID_DATA: u32 = 0x0000_0009;
pub const CM_PROB_FAILED_START: u32 = 0x0000_000A;
pub const CM_PROB_LIAR: u32 = 0x0000_000B;
pub const CM_PROB_NORMAL_CONFLICT: u32 = 0x0000_000C;
pub const CM_PROB_NOT_VERIFIED: u32 = 0x0000_000D;
pub const CM_PROB_NEED_RESTART: u32 = 0x0000_000E;
pub const CM_PROB_REENUMERATION: u32 = 0x0000_000F;
pub const CM_PROB_PARTIAL_LOG_CONF: u32 = 0x0000_0010;
pub const CM_PROB_UNKNOWN_RESOURCE: u32 = 0x0000_0011;
pub const CM_PROB_REINSTALL: u32 = 0x0000_0012;
pub const CM_PROB_REGISTRY: u32 = 0x0000_0013;
pub const CM_PROB_VXDLDR: u32 = 0x0000_0014;
pub const CM_PROB_WILL_BE_REMOVED: u32 = 0x0000_0015;
pub const CM_PROB_DISABLED: u32 = 0x0000_0016;
pub const CM_PROB_DEVLOADER_NOT_READY: u32 = 0x0000_0017;
pub const CM_PROB_DEVICE_NOT_THERE: u32 = 0x0000_0018;
pub const CM_PROB_MOVED: u32 = 0x0000_0019;
pub const CM_PROB_TOO_EARLY: u32 = 0x0000_001A;
pub const CM_PROB_NO_VALID_LOG_CONF: u32 = 0x0000_001B;
pub const CM_PROB_FAILED_INSTALL: u32 = 0x0000_001C;
pub const CM_PROB_HARDWARE_DISABLED: u32 = 0x0000_001D;
pub const CM_PROB_CANT_SHARE_IRQ: u32 = 0x0000_001E;
pub const CM_PROB_FAILED_ADD: u32 = 0x0000_001F;
pub const CM_PROB_DISABLED_SERVICE: u32 = 0x0000_0020;
pub const CM_PROB_TRANSLATION_FAILED: u32 = 0x0000_0021;
pub const CM_PROB_NO_SOFTCONFIG: u32 = 0x0000_0022;
pub const CM_PROB_BIOS_TABLE: u32 = 0x0000_0023;
pub const CM_PROB_IRQ_TRANSLATION_FAILED: u32 = 0x0000_0024;
pub const CM_PROB_FAILED_DRIVER_ENTRY: u32 = 0x0000_0025;
pub const CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD: u32 = 0x0000_0026;
pub const CM_PROB_DRIVER_FAILED_LOAD: u32 = 0x0000_0027;
pub const CM_PROB_DRIVER_SERVICE_KEY_INVALID: u32 = 0x0000_0028;
pub const CM_PROB_LEGACY_SERVICE_NO_DEVICES: u32 = 0x0000_0029;
pub const CM_PROB_DUPLICATE_DEVICE: u32 = 0x0000_002A;
pub const CM_PROB_FAILED_POST_START: u32 = 0x0000_002B;
pub const CM_PROB_HALTED: u32 = 0x0000_002C;
pub const CM_PROB_PHANTOM: u32 = 0x0000_002D;
pub const CM_PROB_SYSTEM_SHUTDOWN: u32 = 0x0000_002E;
pub const CM_PROB_HELD_FOR_EJECT: u32 = 0x0000_002F;
pub const CM_PROB_DRIVER_BLOCKED: u32 = 0x0000_0030;
pub const CM_PROB_REGISTRY_TOO_LARGE: u32 = 0x0000_0031;
pub const CM_PROB_SETPROPERTIES_FAILED: u32 = 0x0000_0032;
pub const CM_PROB_WAITING_ON_DEPENDENCY: u32 = 0x0000_0033;
pub const CM_PROB_UNSIGNED_DRIVER: u32 = 0x0000_0034;
pub const CM_PROB_USED_BY_DEBUGGER: u32 = 0x0000_0035;
pub const CM_PROB_DEVICE_RESET: u32 = 0x0000_0036;
pub const CM_PROB_CONSOLE_LOCKED: u32 = 0x0000_0037;
pub const CM_PROB_NEED_CLASS_CONFIG: u32 = 0x0000_0038;
pub const CM_PROB_GUEST_ASSIGNMENT_FAILED: u32 = 0x0000_0039;

/// Classification of a `CM_PROB_*` problem code for safe guidance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemClass {
    None,
    Disabled,
    RebootRequired,
    StartFailed,
    LoadBlocked,
    ReinstallRequired,
    NotPresent,
    ResourceConflict,
    PendingOrTransient,
    InvalidOrRegistry,
    OtherKnown,
    Unknown,
}

impl ProblemClass {
    pub const fn label(self) -> &'static str {
        match self {
            ProblemClass::None => "none",
            ProblemClass::Disabled => "disabled",
            ProblemClass::RebootRequired => "reboot_required",
            ProblemClass::StartFailed => "start_failed",
            ProblemClass::LoadBlocked => "load_blocked",
            ProblemClass::ReinstallRequired => "reinstall_required",
            ProblemClass::NotPresent => "not_present",
            ProblemClass::ResourceConflict => "resource_conflict",
            ProblemClass::PendingOrTransient => "pending_or_transient",
            ProblemClass::InvalidOrRegistry => "invalid_or_registry",
            ProblemClass::OtherKnown => "other_known",
            ProblemClass::Unknown => "unknown",
        }
    }
}

/// Return the public `CM_PROB_*` symbolic name, or `None` for an unknown code.
pub fn problem_code_name(code: u32) -> Option<&'static str> {
    Some(match code {
        CM_PROB_NONE => "CM_PROB_NONE",
        CM_PROB_NOT_CONFIGURED => "CM_PROB_NOT_CONFIGURED",
        CM_PROB_DEVLOADER_FAILED => "CM_PROB_DEVLOADER_FAILED",
        CM_PROB_OUT_OF_MEMORY => "CM_PROB_OUT_OF_MEMORY",
        CM_PROB_ENTRY_IS_WRONG_TYPE => "CM_PROB_ENTRY_IS_WRONG_TYPE",
        CM_PROB_LACKED_ARBITRATOR => "CM_PROB_LACKED_ARBITRATOR",
        CM_PROB_BOOT_CONFIG_CONFLICT => "CM_PROB_BOOT_CONFIG_CONFLICT",
        CM_PROB_FAILED_FILTER => "CM_PROB_FAILED_FILTER",
        CM_PROB_DEVLOADER_NOT_FOUND => "CM_PROB_DEVLOADER_NOT_FOUND",
        CM_PROB_INVALID_DATA => "CM_PROB_INVALID_DATA",
        CM_PROB_FAILED_START => "CM_PROB_FAILED_START",
        CM_PROB_LIAR => "CM_PROB_LIAR",
        CM_PROB_NORMAL_CONFLICT => "CM_PROB_NORMAL_CONFLICT",
        CM_PROB_NOT_VERIFIED => "CM_PROB_NOT_VERIFIED",
        CM_PROB_NEED_RESTART => "CM_PROB_NEED_RESTART",
        CM_PROB_REENUMERATION => "CM_PROB_REENUMERATION",
        CM_PROB_PARTIAL_LOG_CONF => "CM_PROB_PARTIAL_LOG_CONF",
        CM_PROB_UNKNOWN_RESOURCE => "CM_PROB_UNKNOWN_RESOURCE",
        CM_PROB_REINSTALL => "CM_PROB_REINSTALL",
        CM_PROB_REGISTRY => "CM_PROB_REGISTRY",
        CM_PROB_VXDLDR => "CM_PROB_VXDLDR",
        CM_PROB_WILL_BE_REMOVED => "CM_PROB_WILL_BE_REMOVED",
        CM_PROB_DISABLED => "CM_PROB_DISABLED",
        CM_PROB_DEVLOADER_NOT_READY => "CM_PROB_DEVLOADER_NOT_READY",
        CM_PROB_DEVICE_NOT_THERE => "CM_PROB_DEVICE_NOT_THERE",
        CM_PROB_MOVED => "CM_PROB_MOVED",
        CM_PROB_TOO_EARLY => "CM_PROB_TOO_EARLY",
        CM_PROB_NO_VALID_LOG_CONF => "CM_PROB_NO_VALID_LOG_CONF",
        CM_PROB_FAILED_INSTALL => "CM_PROB_FAILED_INSTALL",
        CM_PROB_HARDWARE_DISABLED => "CM_PROB_HARDWARE_DISABLED",
        CM_PROB_CANT_SHARE_IRQ => "CM_PROB_CANT_SHARE_IRQ",
        CM_PROB_FAILED_ADD => "CM_PROB_FAILED_ADD",
        CM_PROB_DISABLED_SERVICE => "CM_PROB_DISABLED_SERVICE",
        CM_PROB_TRANSLATION_FAILED => "CM_PROB_TRANSLATION_FAILED",
        CM_PROB_NO_SOFTCONFIG => "CM_PROB_NO_SOFTCONFIG",
        CM_PROB_BIOS_TABLE => "CM_PROB_BIOS_TABLE",
        CM_PROB_IRQ_TRANSLATION_FAILED => "CM_PROB_IRQ_TRANSLATION_FAILED",
        CM_PROB_FAILED_DRIVER_ENTRY => "CM_PROB_FAILED_DRIVER_ENTRY",
        CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD => "CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD",
        CM_PROB_DRIVER_FAILED_LOAD => "CM_PROB_DRIVER_FAILED_LOAD",
        CM_PROB_DRIVER_SERVICE_KEY_INVALID => "CM_PROB_DRIVER_SERVICE_KEY_INVALID",
        CM_PROB_LEGACY_SERVICE_NO_DEVICES => "CM_PROB_LEGACY_SERVICE_NO_DEVICES",
        CM_PROB_DUPLICATE_DEVICE => "CM_PROB_DUPLICATE_DEVICE",
        CM_PROB_FAILED_POST_START => "CM_PROB_FAILED_POST_START",
        CM_PROB_HALTED => "CM_PROB_HALTED",
        CM_PROB_PHANTOM => "CM_PROB_PHANTOM",
        CM_PROB_SYSTEM_SHUTDOWN => "CM_PROB_SYSTEM_SHUTDOWN",
        CM_PROB_HELD_FOR_EJECT => "CM_PROB_HELD_FOR_EJECT",
        CM_PROB_DRIVER_BLOCKED => "CM_PROB_DRIVER_BLOCKED",
        CM_PROB_REGISTRY_TOO_LARGE => "CM_PROB_REGISTRY_TOO_LARGE",
        CM_PROB_SETPROPERTIES_FAILED => "CM_PROB_SETPROPERTIES_FAILED",
        CM_PROB_WAITING_ON_DEPENDENCY => "CM_PROB_WAITING_ON_DEPENDENCY",
        CM_PROB_UNSIGNED_DRIVER => "CM_PROB_UNSIGNED_DRIVER",
        CM_PROB_USED_BY_DEBUGGER => "CM_PROB_USED_BY_DEBUGGER",
        CM_PROB_DEVICE_RESET => "CM_PROB_DEVICE_RESET",
        CM_PROB_CONSOLE_LOCKED => "CM_PROB_CONSOLE_LOCKED",
        CM_PROB_NEED_CLASS_CONFIG => "CM_PROB_NEED_CLASS_CONFIG",
        CM_PROB_GUEST_ASSIGNMENT_FAILED => "CM_PROB_GUEST_ASSIGNMENT_FAILED",
        _ => return None,
    })
}

/// Parse a decimal, `0x`-hex, or `CM_PROB_*` symbolic problem code.
pub fn parse_problem_code(raw: &str) -> Result<u32, String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16)
            .map_err(|_| format!("invalid hexadecimal problem code {raw:?}"));
    }
    if trimmed.chars().all(|ch| ch.is_ascii_digit()) && !trimmed.is_empty() {
        return trimmed
            .parse::<u32>()
            .map_err(|_| format!("invalid decimal problem code {raw:?}"));
    }
    let upper = trimmed.to_ascii_uppercase();
    let name = if upper.starts_with("CM_PROB_") {
        upper
    } else {
        format!("CM_PROB_{upper}")
    };
    for code in 0..=CM_PROB_GUEST_ASSIGNMENT_FAILED {
        if problem_code_name(code) == Some(name.as_str()) {
            return Ok(code);
        }
    }
    Err(format!("unknown problem code name {raw:?}"))
}

/// Classify a problem code without guessing unknown values.
pub fn classify_problem_code(code: u32) -> ProblemClass {
    match code {
        CM_PROB_NONE => return ProblemClass::None,
        CM_PROB_DISABLED | CM_PROB_HARDWARE_DISABLED | CM_PROB_DISABLED_SERVICE => {
            return ProblemClass::Disabled;
        }
        CM_PROB_NEED_RESTART => return ProblemClass::RebootRequired,
        CM_PROB_DEVLOADER_FAILED
        | CM_PROB_FAILED_FILTER
        | CM_PROB_FAILED_START
        | CM_PROB_FAILED_ADD
        | CM_PROB_FAILED_DRIVER_ENTRY
        | CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD
        | CM_PROB_DRIVER_FAILED_LOAD
        | CM_PROB_FAILED_POST_START
        | CM_PROB_HALTED => return ProblemClass::StartFailed,
        CM_PROB_DRIVER_SERVICE_KEY_INVALID | CM_PROB_DRIVER_BLOCKED | CM_PROB_UNSIGNED_DRIVER => {
            return ProblemClass::LoadBlocked
        }
        CM_PROB_NOT_CONFIGURED
        | CM_PROB_PARTIAL_LOG_CONF
        | CM_PROB_REINSTALL
        | CM_PROB_NO_VALID_LOG_CONF
        | CM_PROB_FAILED_INSTALL => return ProblemClass::ReinstallRequired,
        CM_PROB_DEVICE_NOT_THERE | CM_PROB_MOVED | CM_PROB_BIOS_TABLE | CM_PROB_PHANTOM => {
            return ProblemClass::NotPresent
        }
        CM_PROB_LACKED_ARBITRATOR
        | CM_PROB_BOOT_CONFIG_CONFLICT
        | CM_PROB_NORMAL_CONFLICT
        | CM_PROB_UNKNOWN_RESOURCE
        | CM_PROB_CANT_SHARE_IRQ
        | CM_PROB_TRANSLATION_FAILED
        | CM_PROB_NO_SOFTCONFIG
        | CM_PROB_IRQ_TRANSLATION_FAILED => return ProblemClass::ResourceConflict,
        CM_PROB_REENUMERATION
        | CM_PROB_DEVLOADER_NOT_READY
        | CM_PROB_WILL_BE_REMOVED
        | CM_PROB_TOO_EARLY
        | CM_PROB_SYSTEM_SHUTDOWN
        | CM_PROB_HELD_FOR_EJECT
        | CM_PROB_WAITING_ON_DEPENDENCY
        | CM_PROB_USED_BY_DEBUGGER
        | CM_PROB_DEVICE_RESET
        | CM_PROB_CONSOLE_LOCKED
        | CM_PROB_NEED_CLASS_CONFIG => return ProblemClass::PendingOrTransient,
        CM_PROB_ENTRY_IS_WRONG_TYPE
        | CM_PROB_REGISTRY
        | CM_PROB_NOT_VERIFIED
        | CM_PROB_LIAR
        | CM_PROB_INVALID_DATA
        | CM_PROB_REGISTRY_TOO_LARGE
        | CM_PROB_SETPROPERTIES_FAILED => return ProblemClass::InvalidOrRegistry,
        _ => {}
    }
    if problem_code_name(code).is_some() {
        ProblemClass::OtherKnown
    } else {
        ProblemClass::Unknown
    }
}
