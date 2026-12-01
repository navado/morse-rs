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

mod alphabet;
mod american;
pub mod hangul;
mod tables;
pub use alphabet::{encode_with, table_def, wabun_compose, CodeTable, Codebook, TableDef, TableKind, Unit, TABLES};
pub use american::{american_code, american_timeline, AMERICAN, AMERICAN_UNITS};
pub use tables::{WABUN_SHIFT_IN, WABUN_SHIFT_OUT};
