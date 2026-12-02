//! Held-out traffic for the code packs (M11): the held-out ham texts and a
//! contest-exchange generator whose call signs are built from the
//! `callsign` pack's prefix table (ITU series and amateur prefixes), with
//! the exchanges of CQ WW (RST + zone), CQ WPX (RST + serial), ARRL DX
//! (RST + state/province or power), ARRL Field Day (class + section) and
//! Sweepstakes (serial, precedence, call, check, section). Cut numbers are
//! sent as operators send them (5NN, A4, TT1). Nothing here comes from the
//! M1 corpus (`datasets/corpus/en.txt`).

use morse_decoder::{code_pack, find_code_pack, ActiveCodes, CodeSet};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

use crate::heldout::{HeldoutCase, HELDOUT_HAM};

/// Report seed of the code-pack evaluation (tuning uses another one).
pub const CODES_SEED: u64 = 20_261_201;
pub const CODES_KINDS: [&str; 2] = ["ham", "contest"];
pub const CODES_SNRS: [Option<f32>; 5] = [None, Some(12.0), Some(6.0), Some(3.0), Some(0.0)];
pub const CODES_JITTERS: [f32; 2] = [0.0, 0.15];
pub const CODES_WPMS: [f32; 3] = [20.0, 28.0, 36.0];

/// Prefixes to draw call signs from: (prefix, ends in a digit).
fn prefixes() -> Vec<String> {
    let p = code_pack(find_code_pack("callsign").expect("built-in callsign pack"));
    let mut out = vec![];
    let letters = |a: char, b: char| (a..=b).collect::<Vec<char>>();
    for r in &p.prefixes {
        if r.to.is_empty() {
            out.push(r.from.clone());
            continue;
        }
        // skip non-amateur entities (WMO, ICAO, UN series)
        if r.country.contains("Organization") || r.country.contains("United Nations") {
            continue;
        }
        let (f, t): (Vec<char>, Vec<char>) = (r.from.chars().collect(), r.to.chars().collect());
        match f.len() {
            1 => {
                out.push(r.from.clone());
                if f[0].is_ascii_alphabetic() {
                    for c in letters('A', 'Z').into_iter().step_by(5) {
                        out.push(format!("{}{c}", f[0]));
                    }
                }
            }
            2 => {
                // every two-character series in the range
                if f[0] == t[0] {
                    for c in f[1]..=t[1] {
                        out.push(format!("{}{c}", f[0]));
                    }
                }
            }
            _ => out.push(r.from.clone()),
        }
    }
    out.sort();
    out.dedup();
    out
}

/// A call sign: a prefix from the table, a digit unless the prefix ends
/// in one, then 1-3 letters; sometimes /P or /QRP.
pub fn table_call(r: &mut StdRng, pfx: &[String]) -> String {
    let p = &pfx[r.random_range(0..pfx.len())];
    let mut s = p.clone();
    if !p.ends_with(|c: char| c.is_ascii_digit()) {
        s.push(char::from(b'0' + r.random_range(0..10)));
    }
    let n = [1, 2, 2, 3, 3][r.random_range(0..5)];
    for _ in 0..n {
        s.push(char::from(b'A' + r.random_range(0..26)));
    }
    match r.random_range(0..25) {
        0 => s.push_str("/P"),
        1 => s.push_str("/QRP"),
        _ => {}
    }
    s
}

fn cut(n: &str, r: &mut StdRng) -> String {
    if r.random_bool(0.4) {
        n.chars()
            .map(|c| match c {
                '0' => 'T',
                '1' => 'A',
                '9' => 'N',
                '5' if r.random_bool(0.3) => 'E',
                c => c,
            })
            .collect()
    } else {
        n.to_string()
    }
}

const SECTIONS: &[&str] = &[
    "EMA", "WMA", "CT", "NH", "ENY", "NLI", "WNY", "EPA", "WPA", "MDC", "VA", "NC", "SFL", "GA", "TN", "OH", "MI", "IL", "WI", "MN", "IA", "MO", "CO", "NTX", "STX", "AZ", "LAX",
    "SDG", "SV", "SCV", "EWA", "WWA", "OR", "ID", "MT", "ONE", "ONS", "GTA", "QC", "BC", "AB", "MAR",
];
const STATES: &[&str] = &["MA", "NY", "PA", "OH", "TX", "CA", "FL", "GA", "IL", "MI", "WA", "CO", "AZ", "MN", "VA", "NC", "ON", "QC", "BC", "AB"];

/// One contest exchange snippet (run station working one caller).
pub fn contest_snippet(r: &mut StdRng, pfx: &[String]) -> String {
    let (run, them) = (table_call(r, pfx), table_call(r, pfx));
    let rst = if r.random_bool(0.85) { "5NN".to_string() } else { "599".to_string() };
    let exch = match r.random_range(0..5) {
        0 => cut(&format!("{:02}", r.random_range(1..=40)), r),
        1 => cut(&format!("{:03}", r.random_range(1..=1500)), r),
        2 => {
            if r.random_bool(0.6) {
                STATES[r.random_range(0..STATES.len())].to_string()
            } else {
                ["KW", "100", "1TT", "500", "5TT"][r.random_range(0..5)].to_string()
            }
        }
        3 => {
            return format!(
                "CQ FD {run} {them} {}{} {} TU {run} FD",
                r.random_range(1..=6),
                ["A", "B", "D", "E"][r.random_range(0..4)],
                SECTIONS[r.random_range(0..SECTIONS.len())]
            )
        }
        _ => {
            return format!(
                "{them} {} {} {run} {:02} {} TU {run} SS",
                r.random_range(1..=999),
                ["A", "B", "U", "M", "Q", "S"][r.random_range(0..6)],
                r.random_range(50..=99),
                SECTIONS[r.random_range(0..SECTIONS.len())]
            )
        }
    };
    match r.random_range(0..4) {
        0 => format!("CQ TEST {run} {run} TEST {them} {them} {rst} {exch} TU {run}"),
        1 => format!("{them} {rst} {exch} R TU {rst} {exch} TU {run} TEST"),
        2 => format!("TEST {run} {them} {rst} {exch} AGN? {rst} {exch} TU QRZ?"),
        _ => format!("{run} {them} {rst} {exch} TU {run} UP"),
    }
}

fn ham_words() -> Vec<String> {
    HELDOUT_HAM.split_whitespace().map(|w| w.to_uppercase()).collect()
}

/// Cases of the code-pack evaluation: kinds x SNR x jitter x WPM x repeats.
pub fn code_cases(seed: u64, repeats: usize) -> Vec<HeldoutCase> {
    let pfx = prefixes();
    let hw = ham_words();
    let mut out = vec![];
    for kind in CODES_KINDS {
        for snr_db in CODES_SNRS {
            for jitter in CODES_JITTERS {
                let mut rng = StdRng::seed_from_u64(seed ^ (out.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                for wpm in CODES_WPMS {
                    for _ in 0..repeats {
                        let text = if kind == "ham" {
                            let n = rng.random_range(8..=12);
                            let s = rng.random_range(0..hw.len());
                            (0..n).map(|i| hw[(s + i) % hw.len()].clone()).collect::<Vec<_>>().join(" ")
                        } else {
                            contest_snippet(&mut rng, &pfx)
                        };
                        out.push(HeldoutCase { cond: "", kind, snr_db, jitter, wpm, text, seed: rng.random() });
                    }
                }
            }
        }
    }
    out
}

/// Call signs in a text: words of call-sign shape whose prefix is in the
/// table.
pub fn calls_in(text: &str) -> Vec<String> {
    let set: &CodeSet = ActiveCodes::from_ids(&["callsign"]).expect("callsign").set().expect("set");
    text.split_whitespace().filter(|w| set.match_word(w).is_some_and(|m| m.1 == "callsign")).map(str::to_string).collect()
}

/// Share of the reference's call signs that the decoded text contains as
/// whole words (each decoded word counts once): (found, total).
pub fn call_accuracy(reference: &str, decoded: &str) -> (usize, usize) {
    let want = calls_in(reference);
    let mut got: Vec<&str> = decoded.split_whitespace().collect();
    let mut found = 0;
    for c in &want {
        if let Some(i) = got.iter().position(|g| g == c) {
            got.remove(i);
            found += 1;
        }
    }
    (found, want.len())
}
