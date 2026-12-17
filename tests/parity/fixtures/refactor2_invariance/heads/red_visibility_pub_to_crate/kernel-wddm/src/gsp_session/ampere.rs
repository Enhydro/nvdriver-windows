//! REFACTOR-2 invariance fixture (thin facade head).
//! IRQL: PASSIVE_LEVEL for every fixture function.

mod parts;

pub use parts::PublicThing;
pub use parts::PUB_CONST;
pub(crate) use parts::api_pub;
pub(crate) use parts::CRATE_CONST;
pub(crate) use parts::CrateThing;
pub(crate) use parts::api_crate;
pub(super) use parts::api_super;
