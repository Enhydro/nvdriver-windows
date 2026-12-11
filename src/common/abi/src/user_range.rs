//! Canonical x64 user-address range predicate extracted from the
//! kernel copy wrappers (P-Muse-16). Pure and total: overflow-safe,
//! zero-length ranges are rejected.

/// Lowest valid user VA (first usable user page).
pub const USER_VA_MIN: u64 = 0x0000_0000_0001_0000;
/// Highest valid user VA end (canonical user-space ceiling).
pub const USER_VA_MAX: u64 = 0x0000_7FFF_FFFF_0000;

/// Checks whether `[user_va, user_va + len)` lies strictly inside
/// canonical x64 user space: non-empty, at or above [`USER_VA_MIN`],
/// and ending at or below [`USER_VA_MAX`] without overflow.
pub fn is_valid_user_range(user_va: u64, len: usize) -> bool {
    if len == 0 || user_va < USER_VA_MIN {
        return false;
    }
    match user_va.checked_add(len as u64) {
        Some(end) => end <= USER_VA_MAX,
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundaries() {
        assert!(!is_valid_user_range(USER_VA_MIN, 0));
        assert!(!is_valid_user_range(USER_VA_MIN - 1, 1));
        assert!(!is_valid_user_range(0, 1));
        assert!(is_valid_user_range(USER_VA_MIN, 1));
        assert!(is_valid_user_range(USER_VA_MAX - 1, 1));
        assert!(!is_valid_user_range(USER_VA_MAX, 1));
        assert!(!is_valid_user_range(USER_VA_MAX - 1, 2));
        assert!(!is_valid_user_range(u64::MAX - 0x1000, 0x2000));
        assert!(is_valid_user_range(0x0000_7FFF_FFFE_F000, 0x1000));
    }
}
