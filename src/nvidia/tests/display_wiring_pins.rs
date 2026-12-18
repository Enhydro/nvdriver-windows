//! Display wiring host pins and pure-model consumption tests.
//!
//! `[A]` static source pins over `kernel-wddm/src/**` + `[V]` host tests of
//! the pure core helpers the kernel calls. No VM, no GPU, no driver install.
//! Cases are split by WI into small sibling modules under
//! `display_wiring_pins/`; shared fixtures live in `common.rs`.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "display_wiring_pins/common.rs"]
mod common;
#[path = "display_wiring_pins/wi0.rs"]
mod wi0;
#[path = "display_wiring_pins/wi1.rs"]
mod wi1;
#[path = "display_wiring_pins/wi2.rs"]
mod wi2;
#[path = "display_wiring_pins/wi3.rs"]
mod wi3;
#[path = "display_wiring_pins/wi4.rs"]
mod wi4;
#[path = "display_wiring_pins/wi5.rs"]
mod wi5;
#[path = "display_wiring_pins/wi6.rs"]
mod wi6;
#[path = "display_wiring_pins/wi7.rs"]
mod wi7;
#[path = "display_wiring_pins/wi8.rs"]
mod wi8;
#[path = "display_wiring_pins/wi9.rs"]
mod wi9;
