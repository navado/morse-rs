use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One timing element of a Morse transmission, in units of a dit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Element {
    /// Key down, 1 unit.
    Dit,
    /// Key down, nominally 3 units.
    Dah,
    /// Gap between elements of one character, 1 unit.
    Gap1,
    /// Gap between characters, 3 units.
    Gap3,
    /// Gap between words, 7 units.
    Gap7,
}

impl Element {
    pub fn is_mark(self) -> bool {
        matches!(self, Element::Dit | Element::Dah)
    }
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum CoreError {
    #[error("unsupported character {0:?}")]
    UnsupportedChar(char),
    #[error("unknown prosign <{0}>")]
    UnknownProsign(String),
    #[error("invalid timing: {0}")]
    InvalidTiming(String),
    #[error("invalid table: {0}")]
    InvalidTable(String),
    #[error("input text is empty")]
    Empty,
}
