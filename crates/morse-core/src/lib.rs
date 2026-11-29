//! Shared types, code tables and timing model for the Morse decoder.
//! No I/O and no network access, by design.

mod encode;
mod table;
mod types;

pub use encode::{encode, EncodeOpts};
pub use table::{itu_code, prosign_code};
pub use types::{CoreError, Element};
