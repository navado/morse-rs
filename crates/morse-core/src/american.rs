//! American (railroad) Morse: its own codes, internal spaces inside some
//! letters (C O R Y Z &) and long dashes (L, 0).
//!
//! Codes: Wikipedia "American Morse code" (punctuation after Coe, p. 68)
//! and F. L. Pope, *Modern Practice of the Electric Telegraph*, 11th ed.
//! 1881, ch. VIII sect. 150-157. Notation: `.` dot, `-` dash, `L` long dash,
//! `0` the zero's longer dash, ` ` the internal space of a spaced letter.
//!
//! Timing (Pope sect. 150-151): dot 1 unit, dash 3, long dash 6, gap
//! inside a letter 1, internal space 2, gap between letters 3, between
//! words 6. Pope draws 0 as long as L; Wikipedia calls it an "even longer
//! dash": 9 units here, so the two stay apart.

use crate::timing::{dit_s, KeySpan, TimingParams};
use crate::types::CoreError;
use rand::SeedableRng;
use rand_distr::{Distribution, Normal};

/// `(text, code)`.
pub const AMERICAN: &[(&str, &str)] = &[
    ("A", ".-"),
    ("B", "-..."),
    ("C", ".. ."),
    ("D", "-.."),
    ("E", "."),
    ("F", ".-."),
    ("G", "--."),
    ("H", "...."),
    ("I", ".."),
    ("J", "-.-."),
    ("K", "-.-"),
    ("L", "L"),
    ("M", "--"),
    ("N", "-."),
    ("O", ". ."),
    ("P", "....."),
    ("Q", "..-."),
    ("R", ". .."),
    ("S", "..."),
    ("T", "-"),
    ("U", "..-"),
    ("V", "...-"),
    ("W", ".--"),
    ("X", ".-.."),
    ("Y", ".. .."),
    ("Z", "... ."),
    ("&", ". ..."),
    ("1", ".--."),
    ("2", "..-.."),
    ("3", "...-."),
    ("4", "....-"),
    ("5", "---"),
    ("6", "......"),
    ("7", "--.."),
    ("8", "-...."),
    ("9", "-..-"),
    ("0", "0"),
    (".", "..--.."),
    (",", ".-.-"),
    ("?", "-..-."),
    ("!", "---."),
];

/// Lengths in units: dot, dash, long dash, zero dash; gaps inside a
/// letter, internal space, between letters, between words.
pub const AMERICAN_UNITS: [f64; 8] = [1.0, 3.0, 6.0, 9.0, 1.0, 2.0, 3.0, 6.0];

/// American code of a character (case-insensitive).
pub fn american_code(c: char) -> Option<&'static str> {
    let u = c.to_ascii_uppercase();
    AMERICAN.iter().find(|(t, _)| t.chars().next() == Some(u)).map(|(_, c)| *c)
}

/// Key spans of `text` in American Morse (`p.dah_ratio` and Farnsworth
/// are ignored; `jitter` as for International).
pub fn american_timeline(text: &str, p: &TimingParams) -> Result<Vec<KeySpan>, CoreError> {
    p.validate()?;
    let u = dit_s(p.wpm);
    let mut rng = rand::rngs::StdRng::seed_from_u64(p.seed);
    let normal = Normal::new(0.0, p.jitter as f64).expect("jitter validated");
    // (on, units)
    let mut iv: Vec<(bool, f64)> = vec![];
    let mut word_pending = false;
    for c in text.trim().chars() {
        if c.is_whitespace() {
            word_pending = !iv.is_empty();
            continue;
        }
        let code = american_code(c).ok_or(CoreError::UnsupportedChar(c))?;
        if !iv.is_empty() {
            iv.push((false, AMERICAN_UNITS[if word_pending { 7 } else { 6 }]));
        }
        word_pending = false;
        let mut prev_mark = false;
        for s in code.chars() {
            let len = match s {
                '.' => AMERICAN_UNITS[0],
                '-' => AMERICAN_UNITS[1],
                'L' => AMERICAN_UNITS[2],
                '0' => AMERICAN_UNITS[3],
                _ => {
                    iv.push((false, AMERICAN_UNITS[5]));
                    prev_mark = false;
                    continue;
                }
            };
            if prev_mark {
                iv.push((false, AMERICAN_UNITS[4]));
            }
            iv.push((true, len));
            prev_mark = true;
        }
    }
    if iv.is_empty() {
        return Err(CoreError::Empty);
    }
    iv.push((false, AMERICAN_UNITS[7]));
    let mut t = 0.0;
    Ok(iv
        .into_iter()
        .map(|(on, n)| {
            let f = if p.jitter > 0.0 { (1.0 + normal.sample(&mut rng)).max(0.2) } else { 1.0 };
            let d = n * u * f;
            let k = KeySpan { on, start_s: t, dur_s: d };
            t += d;
            k
        })
        .collect())
}
