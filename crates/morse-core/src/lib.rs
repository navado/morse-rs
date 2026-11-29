//! Shared types, code tables and timing model for the Morse decoder.
//! No I/O and no network access, by design.

mod encode;
mod table;
mod types;

pub use encode::{encode, EncodeOpts};
pub use table::{decode_code, itu_code, prosign_code, ITU_CHARS, PROSIGNS};
pub use types::{CoreError, Element};

mod timing;
pub use timing::{dit_s, timeline, KeySpan, TimingParams, MAX_WPM, MIN_WPM};
