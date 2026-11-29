//! S4: elements -> code groups -> text (ITU Latin).

use morse_core::{decode_code, Element};

/// Pattern used in `text` for a code group that is not in the table.
pub const UNKNOWN: &str = "*";

/// Returns the text and the raw code groups (`" "` for word breaks).
pub fn elements_to_text(elements: &[Element]) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut raw = Vec::new();
    let mut cur = String::new();
    let mut flush = |cur: &mut String, text: &mut String, raw: &mut Vec<String>| {
        if !cur.is_empty() {
            text.push_str(&decode_code(cur).unwrap_or_else(|| UNKNOWN.to_string()));
            raw.push(std::mem::take(cur));
        }
    };
    for &e in elements {
        match e {
            Element::Dit => cur.push('.'),
            Element::Dah => cur.push('-'),
            Element::Gap1 => {}
            Element::Gap3 => flush(&mut cur, &mut text, &mut raw),
            Element::Gap7 => {
                flush(&mut cur, &mut text, &mut raw);
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                    raw.push(" ".into());
                }
            }
        }
    }
    flush(&mut cur, &mut text, &mut raw);
    (text.trim_end().to_string(), raw)
}
