use crate::table::{itu_code, prosign_code};
use crate::types::{CoreError, Element};

#[derive(Debug, Clone, Copy, Default)]
pub struct EncodeOpts {
    /// Drop characters with no code instead of returning an error.
    pub skip_unsupported: bool,
}

/// Encode text into timing elements. Leading whitespace is ignored, runs of
/// whitespace become one word gap, and trailing whitespace yields one final
/// word gap (so "PARIS " is the standard 50-unit word).
pub fn encode(text: &str, opts: EncodeOpts) -> Result<Vec<Element>, CoreError> {
    let mut codes: Vec<Option<&'static str>> = Vec::new(); // None = word break
    let mut chars = text.trim_start().chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            if codes.last().is_some_and(|x| x.is_some()) {
                codes.push(None);
            }
            continue;
        }
        if c == '<' {
            let name: String = chars.by_ref().take_while(|&x| x != '>').collect();
            let code = prosign_code(&name).ok_or_else(|| CoreError::UnknownProsign(name))?;
            codes.push(Some(code));
            continue;
        }
        match itu_code(c) {
            Some(code) => codes.push(Some(code)),
            None if opts.skip_unsupported => {}
            None => return Err(CoreError::UnsupportedChar(c)),
        }
    }
    if !codes.iter().any(|c| c.is_some()) {
        return Err(CoreError::Empty);
    }
    let mut out = Vec::new();
    let mut prev_was_char = false;
    for code in codes {
        match code {
            None => {
                out.push(Element::Gap7);
                prev_was_char = false;
            }
            Some(code) => {
                if prev_was_char {
                    out.push(Element::Gap3);
                }
                for (i, s) in code.chars().enumerate() {
                    if i > 0 {
                        out.push(Element::Gap1);
                    }
                    out.push(if s == '.' { Element::Dit } else { Element::Dah });
                }
                prev_was_char = true;
            }
        }
    }
    Ok(out)
}
