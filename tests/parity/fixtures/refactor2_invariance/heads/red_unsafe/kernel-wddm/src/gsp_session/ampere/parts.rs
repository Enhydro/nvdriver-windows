//! REFACTOR-2 invariance fixture portion (moved definitions).
//! IRQL: PASSIVE_LEVEL for every fixture function.

pub const PUB_CONST: u32 = 1;
pub(crate) const CRATE_CONST: u32 = 2;

pub fn api_pub(p: *const u8) -> u8 {
    klog::record(b"Demo", 0, 0, 0, 0);
    // SAFETY: fixture pointer is provided by the caller as a readable byte.
    let first = unsafe { core::ptr::read_volatile(p) };
    // SAFETY: same caller-provided readable pointer as above.
    let second = unsafe { core::ptr::read_volatile(p) };
    first.wrapping_add(second)
}

pub(crate) fn api_crate() -> u32 {
    3
}

pub(in crate::gsp_session) fn api_super() -> u32 {
    4
}

pub(super) fn helper_private(p: *const u8) -> u8 {
    // SAFETY: fixture pointer is provided by the caller as a readable byte.
    unsafe { core::ptr::read_volatile(p) }
}

pub struct PublicThing {
    pub visible: u32,
    hidden: u32,
}

impl PublicThing {
    pub fn visible_method(&self) -> u32 {
        self.visible
    }

    fn private_method(&self) -> u32 {
        self.hidden
    }
}

pub(crate) struct CrateThing;
