use nv_win_abi::{NtStatus, NvStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    NtStatus,
    NvStatus,
}

impl StatusKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::NtStatus => "NTSTATUS",
            Self::NvStatus => "NV_STATUS",
        }
    }

    pub fn name(self, raw: u32) -> Option<&'static str> {
        // Values come from the shared ABI. These domains can overlap numerically.
        macro_rules! name_for {
            ($value:expr, $ty:ident, $prefix:literal, $($name:ident),+ $(,)?) => {
                match $value {
                    $($ty::$name => Some(concat!($prefix, stringify!($name))),)+
                    _ => None,
                }
            };
        }

        match self {
            Self::NtStatus => name_for!(
                NtStatus(raw as i32),
                NtStatus,
                "STATUS_",
                SUCCESS,
                PENDING,
                UNSUCCESSFUL,
                NOT_IMPLEMENTED,
                INVALID_PARAMETER,
                NO_SUCH_DEVICE,
                INVALID_DEVICE_REQUEST,
                BUFFER_TOO_SMALL,
                REVISION_MISMATCH,
                INSUFFICIENT_RESOURCES,
                NOT_SUPPORTED,
                DEVICE_REMOVED,
            ),
            Self::NvStatus => name_for!(
                NvStatus(raw),
                NvStatus,
                "NvStatus::",
                OK,
                INSUFFICIENT_RESOURCES,
                INVALID_CLIENT,
                INVALID_ARGUMENT,
                INVALID_CLASS,
                INVALID_DATA,
                INVALID_LOCK_STATE,
                INVALID_OBJECT_HANDLE,
                OBJECT_NOT_FOUND,
                NOT_SUPPORTED,
                STATE_IN_USE,
                TIMEOUT,
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_only_the_selected_status_domain() {
        assert_eq!(StatusKind::NtStatus.name(0), Some("STATUS_SUCCESS"));
        assert_eq!(StatusKind::NvStatus.name(0), Some("NvStatus::OK"));
        assert_eq!(
            StatusKind::NtStatus.name(0xc000_000d),
            Some("STATUS_INVALID_PARAMETER")
        );
        assert_eq!(StatusKind::NvStatus.name(0x65), Some("NvStatus::TIMEOUT"));
        assert_eq!(StatusKind::NtStatus.name(0x65), None);
        assert_eq!(StatusKind::NvStatus.name(0xc000_000d), None);
    }
}
