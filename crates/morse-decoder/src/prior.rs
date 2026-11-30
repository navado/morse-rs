//! S6-lite: a character trigram prior over Morse text.
//!
//! 38 symbols: space, A-Z, 0-9 and one class for everything else
//! (punctuation, prosigns, unknown groups). The table holds
//! `-ln P(c | a b)` quantised to one byte, dense: 38^3 = 54 872 entries.
//! Built offline by `morse-eval`'s `build-prior` from public-domain English
//! and generated amateur-radio traffic; the test corpus is never used.

use std::sync::OnceLock;

/// Number of symbols.
pub const SYMBOLS: usize = 38;
const MAGIC: &[u8; 4] = b"MPR1";
/// Quantisation step of `-ln p`, nats.
const STEP: f32 = 0.06;
/// Symbol for punctuation, prosigns and unknown groups.
const OTHER: usize = SYMBOLS - 1;

/// Symbol index of a character (case-insensitive).
pub fn sym(c: char) -> usize {
    match c.to_ascii_uppercase() {
        ' ' => 0,
        c @ 'A'..='Z' => 1 + (c as usize - 'A' as usize),
        c @ '0'..='9' => 27 + (c as usize - '0' as usize),
        _ => OTHER,
    }
}

/// Symbol of a decoded character string (`"A"`, `"<SK>"`, `"*"`).
pub fn sym_of(text: &str) -> usize {
    let mut it = text.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => sym(c),
        _ => OTHER,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prior {
    table: Vec<u8>,
}

impl Prior {
    /// `ln P(c | a b)` (natural log, always < 0).
    pub fn logp(&self, a: usize, b: usize, c: usize) -> f32 {
        -(self.table[(a * SYMBOLS + b) * SYMBOLS + c] as f32 + 0.5) * STEP
    }

    /// The prior compiled into the library, if the asset is present.
    pub fn builtin() -> Option<&'static Prior> {
        static P: OnceLock<Option<Prior>> = OnceLock::new();
        P.get_or_init(|| Prior::from_bytes(include_bytes!("../assets/prior-en-ham.bin"))).as_ref()
    }

    pub fn from_bytes(b: &[u8]) -> Option<Prior> {
        let n = SYMBOLS * SYMBOLS * SYMBOLS;
        (b.len() == 4 + n && &b[..4] == MAGIC).then(|| Prior { table: b[4..].to_vec() })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        v.extend_from_slice(&self.table);
        v
    }

    /// Train on texts with weights (a text with weight 2 counts twice).
    /// Text is upper-cased; runs of whitespace become one space; characters
    /// without a Morse code are dropped. Witten-Bell interpolation of
    /// trigram, bigram and add-one unigram estimates.
    pub fn train(texts: &[(&str, f64)]) -> Prior {
        let s = SYMBOLS;
        let mut c3 = vec![0.0f64; s * s * s];
        for (text, w) in texts {
            let (mut a, mut b) = (0usize, 0usize);
            let mut last_space = true;
            for ch in text.chars() {
                let c = if ch.is_whitespace() {
                    if last_space {
                        continue;
                    }
                    0
                } else if ch.is_ascii_alphanumeric() || morse_core::itu_code(ch).is_some() {
                    sym(ch)
                } else {
                    continue;
                };
                last_space = c == 0;
                c3[(a * s + b) * s + c] += w;
                (a, b) = (b, c);
            }
        }
        let mut c2 = vec![0.0f64; s * s];
        for ab in 0..s * s {
            for c in 0..s {
                c2[(ab % s) * s + c] += c3[ab * s + c];
            }
        }
        let mut c1 = vec![0.0f64; s];
        for b in 0..s {
            for c in 0..s {
                c1[c] += c2[b * s + c];
            }
        }
        let n1: f64 = c1.iter().sum();
        let p1: Vec<f64> = c1.iter().map(|&x| (x + 1.0) / (n1 + s as f64)).collect();
        let wb = |counts: &[f64], lower: &dyn Fn(usize) -> f64| -> Vec<f64> {
            let total: f64 = counts.iter().sum();
            let types = counts.iter().filter(|&&x| x > 0.0).count() as f64;
            (0..s)
                .map(|c| if total > 0.0 { (counts[c] + types * lower(c)) / (total + types) } else { lower(c) })
                .collect()
        };
        let p2: Vec<Vec<f64>> = (0..s).map(|b| wb(&c2[b * s..(b + 1) * s], &|c| p1[c])).collect();
        let mut table = vec![0u8; s * s * s];
        for a in 0..s {
            for (b, p2b) in p2.iter().enumerate() {
                let ab = a * s + b;
                let p3 = wb(&c3[ab * s..(ab + 1) * s], &|c| p2b[c]);
                for c in 0..s {
                    table[ab * s + c] = (-p3[c].ln() / STEP as f64).floor().clamp(0.0, 255.0) as u8;
                }
            }
        }
        Prior { table }
    }
}
