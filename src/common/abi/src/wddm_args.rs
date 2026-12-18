//! Public-documentation argument layouts for display DDIs whose
//! `DXGKARG_*` shapes were previously UNVERIFIED in this repo.
//!
//! Every field order/size below is taken from the cited Microsoft
//! Learn reference page (evidence `[D]` public documentation); no
//! numeric value is guessed. Where the pages do not pin a question
//! (AdapterPerfData total size, MPO query types, the eight
//! undocumented BuildPagingBuffer union members, the CancelCommand
//! `Flags` member), the item is listed UNDERIVABLE in
//! `docs/WDDM_ARG_LAYOUTS.md` instead of being invented here.
//!
//! x64 layout assumed throughout (pointer = 8 bytes, `UINT`/`LONG` =
//! 4 bytes, natural alignment, no packing pragmas documented on the
//! cited pages except where noted). Pointer-shaped fields are opaque
//! `u64` integers per crate convention.

mod display_args;
pub use display_args::*;

mod allocation_args;
pub use allocation_args::*;

mod paging_args;
pub use paging_args::*;

mod context_args;
pub use context_args::*;

mod command_args;
pub use command_args::*;

mod layout_proofs;

#[cfg(test)]
mod tests;
