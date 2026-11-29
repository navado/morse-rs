//! S4: elements -> code groups -> text (ITU Latin).

use morse_core::{decode_code, Element};

use crate::detector::KeyEvent;
use crate::timing::TimingEstimate;

/// Pattern used in `text` for a code group that is not in the table.
pub const UNKNOWN: &str = "*";

/// Returns the text and the raw code groups (`" "` for word breaks).
pub fn elements_to_text(elements: &[Element]) -> (String, Vec<String>) {
    let mut text = String::new();
    let mut raw = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, text: &mut String, raw: &mut Vec<String>| {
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

/// One decoded character, or a word break (`text == " "`), in stream time.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub text: String,
    /// Code group as received (`".-"`), or `" "` for a word break.
    pub raw: String,
    pub start_s: f64,
    pub end_s: f64,
}

/// Characters and word breaks with their times. Word breaks are emitted only
/// between characters. The last character is included only once the space
/// after it is longer than a character gap, or when `closed` (end of input).
pub fn tokens(events: &[KeyEvent], est: &TimingEstimate, closed: bool) -> Vec<Token> {
    let first = events.iter().position(|e| e.on).unwrap_or(events.len());
    let last = events.iter().rposition(|e| e.on).map_or(first, |i| i + 1);
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut start, mut end) = (0.0, 0.0);
    let flush = |cur: &mut String, out: &mut Vec<Token>, start: f64, end: f64| {
        if !cur.is_empty() {
            let text = decode_code(cur).unwrap_or_else(|| UNKNOWN.to_string());
            out.push(Token { text, raw: std::mem::take(cur), start_s: start, end_s: end });
        }
    };
    for e in &events[first..last] {
        let end_s = e.start_s + e.dur_s;
        if e.on {
            if cur.is_empty() {
                start = e.start_s;
            }
            cur.push(if e.dur_s > est.mark_split_s { '-' } else { '.' });
            end = end_s;
        } else if e.dur_s > est.char_split_s {
            flush(&mut cur, &mut out, start, end);
            if e.dur_s > est.word_split_s {
                out.push(Token { text: " ".into(), raw: " ".into(), start_s: e.start_s, end_s });
            }
        }
    }
    let trailing_gap = events.get(last).filter(|e| !e.on).map_or(0.0, |e| e.dur_s);
    if closed || trailing_gap > est.char_split_s {
        flush(&mut cur, &mut out, start, end);
    }
    out
}
