//! Hangul syllables to SKATS jamo and back.
//!
//! SKATS sends one code per basic jamo (14 consonants, 12 vowels incl. ㅐ
//! ㅔ). Double consonants, compound vowels and compound finals are sent
//! as their parts (ㄲ = ㄱㄱ, ㅘ = ㅗㅏ, ㄺ = ㄹㄱ). Composition back into
//! syllables is ambiguous (ㅇㅏㄱㄱㅏ: 악가 or 아까), so `compose` chooses
//! the reading whose syllables are most frequent (a table from the
//! language pack) and falls back to fewest syllables.

use std::collections::HashMap;

const S_BASE: u32 = 0xAC00;
/// Initials (19), medials (21), finals (27 after "none") in Unicode order,
/// each as its SKATS parts.
const L: [&str; 19] = ["ㄱ", "ㄱㄱ", "ㄴ", "ㄷ", "ㄷㄷ", "ㄹ", "ㅁ", "ㅂ", "ㅂㅂ", "ㅅ", "ㅅㅅ", "ㅇ", "ㅈ", "ㅈㅈ", "ㅊ", "ㅋ", "ㅌ", "ㅍ", "ㅎ"];
const V: [&str; 21] = ["ㅏ", "ㅐ", "ㅑ", "ㅑㅣ", "ㅓ", "ㅔ", "ㅕ", "ㅕㅣ", "ㅗ", "ㅗㅏ", "ㅗㅐ", "ㅗㅣ", "ㅛ", "ㅜ", "ㅜㅓ", "ㅜㅔ", "ㅜㅣ", "ㅠ", "ㅡ", "ㅡㅣ", "ㅣ"];
const T: [&str; 28] = [
    "", "ㄱ", "ㄱㄱ", "ㄱㅅ", "ㄴ", "ㄴㅈ", "ㄴㅎ", "ㄷ", "ㄹ", "ㄹㄱ", "ㄹㅁ", "ㄹㅂ", "ㄹㅅ", "ㄹㅌ", "ㄹㅍ", "ㄹㅎ", "ㅁ", "ㅂ", "ㅂㅅ", "ㅅ", "ㅅㅅ", "ㅇ", "ㅈ", "ㅊ", "ㅋ",
    "ㅌ", "ㅍ", "ㅎ",
];
/// Compatibility jamo (U+3131..) written as SKATS parts, for text that
/// already holds loose jamo.
const COMPAT: &[(char, &str)] = &[
    ('ㄲ', "ㄱㄱ"),
    ('ㄸ', "ㄷㄷ"),
    ('ㅃ', "ㅂㅂ"),
    ('ㅆ', "ㅅㅅ"),
    ('ㅉ', "ㅈㅈ"),
    ('ㅒ', "ㅑㅣ"),
    ('ㅖ', "ㅕㅣ"),
    ('ㅘ', "ㅗㅏ"),
    ('ㅙ', "ㅗㅐ"),
    ('ㅚ', "ㅗㅣ"),
    ('ㅝ', "ㅜㅓ"),
    ('ㅞ', "ㅜㅔ"),
    ('ㅟ', "ㅜㅣ"),
    ('ㅢ', "ㅡㅣ"),
    ('ㄳ', "ㄱㅅ"),
    ('ㄵ', "ㄴㅈ"),
    ('ㄶ', "ㄴㅎ"),
    ('ㄺ', "ㄹㄱ"),
    ('ㄻ', "ㄹㅁ"),
    ('ㄼ', "ㄹㅂ"),
    ('ㄽ', "ㄹㅅ"),
    ('ㄾ', "ㄹㅌ"),
    ('ㄿ', "ㄹㅍ"),
    ('ㅀ', "ㄹㅎ"),
    ('ㅄ', "ㅂㅅ"),
];

/// Append the SKATS jamo of `c` if it is a Hangul syllable or a compound
/// jamo; false otherwise.
pub fn decompose_into(c: char, out: &mut String) -> bool {
    let u = c as u32;
    if (S_BASE..S_BASE + 11172).contains(&u) {
        let i = u - S_BASE;
        out.push_str(L[(i / 588) as usize]);
        out.push_str(V[((i % 588) / 28) as usize]);
        out.push_str(T[(i % 28) as usize]);
        return true;
    }
    if let Some((_, s)) = COMPAT.iter().find(|(k, _)| *k == c) {
        out.push_str(s);
        return true;
    }
    false
}

/// SKATS jamo of a text (other characters unchanged).
pub fn decompose(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if !decompose_into(c, &mut out) {
            out.push(c);
        }
    }
    out
}

fn syllable(l: usize, v: usize, t: usize) -> char {
    char::from_u32(S_BASE + (l as u32 * 21 + v as u32) * 28 + t as u32).expect("Hangul syllable")
}

/// Index of the part list that `s[i..]` starts with, longest first.
fn starts(parts: &[&str], s: &[char], i: usize) -> Vec<(usize, usize)> {
    let mut v = vec![];
    for (k, p) in parts.iter().enumerate() {
        let n = p.chars().count();
        if n > 0 && i + n <= s.len() && p.chars().zip(&s[i..i + n]).all(|(a, b)| a == *b) {
            v.push((k, n));
        }
    }
    v
}

/// Score of a syllable when no frequency table is given: every syllable
/// costs the same, so the reading with fewest syllables wins.
const FLAT: f32 = -1.0;
/// Score of a syllable missing from the frequency table.
const RARE: f32 = -14.0;
/// Score of a lone jamo that does not fit a syllable.
const LONE: f32 = -30.0;

/// Compose SKATS jamo into Hangul syllables, choosing among the possible
/// readings the one with the highest total syllable log-frequency.
pub fn compose(text: &str, freq: Option<&HashMap<char, f32>>) -> String {
    let s: Vec<char> = text.chars().collect();
    let n = s.len();
    let score = |c: char| freq.map_or(FLAT, |f| f.get(&c).copied().unwrap_or(RARE));
    // best[i]: best score of s[..i] and the back pointer (start, output)
    let mut best: Vec<(f32, usize, Option<char>)> = vec![(f32::NEG_INFINITY, 0, None); n + 1];
    best[0].0 = 0.0;
    for i in 0..n {
        let b = best[i].0;
        if b == f32::NEG_INFINITY {
            continue;
        }
        // a non-jamo character, or a lone jamo, passes through
        let jamo = ('ㄱ'..='ㅣ').contains(&s[i]);
        let pass = if jamo { LONE } else { 0.0 };
        if b + pass > best[i + 1].0 {
            best[i + 1] = (b + pass, i, None);
        }
        for (l, nl) in starts(&L, &s, i) {
            for (v, nv) in starts(&V, &s, i + nl) {
                for (t, nt) in starts(&T, &s, i + nl + nv).into_iter().chain([(0, 0)]) {
                    let j = i + nl + nv + nt;
                    let c = syllable(l, v, t);
                    let x = b + score(c);
                    if x > best[j].0 {
                        best[j] = (x, i, Some(c));
                    }
                }
            }
        }
    }
    let mut out = vec![];
    let mut j = n;
    while j > 0 {
        let (_, i, c) = best[j];
        match c {
            Some(c) => out.push(c),
            None => out.push(s[i]),
        }
        j = i;
    }
    out.reverse();
    out.into_iter().collect()
}
