//! Reverse Beacon Network spots as a reference for real recordings.
//! Daily archive: https://data.reversebeacon.net/rbn_history/YYYYMMDD.zip
//! (unzip first; CSV with a header row).

use std::path::Path;

use anyhow::{Context, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub skimmer: String,
    pub skimmer_cont: String,
    pub freq_khz: f64,
    pub dx: String,
    pub db: Option<f32>,
    /// "YYYY-MM-DD HH:MM" (UTC, minute resolution)
    pub minute_utc: String,
    pub wpm: Option<f32>,
}

/// CW spots from an RBN CSV file.
pub fn load_rbn(path: &Path) -> Result<Vec<Spot>> {
    let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').collect();
    let col = |name: &str| header.iter().position(|h| h.trim() == name).with_context(|| format!("RBN column {name} missing"));
    let (c_sk, c_cont, c_f, c_dx, c_db, c_date, c_wpm, c_mode) =
        (col("callsign")?, col("de_cont")?, col("freq")?, col("dx")?, col("db")?, col("date")?, col("speed")?, col("tx_mode")?);
    let mut out = Vec::new();
    for l in lines {
        let f: Vec<&str> = l.split(',').collect();
        if f.len() < header.len() || f[c_mode].trim() != "CW" {
            continue;
        }
        let Ok(freq_khz) = f[c_f].trim().parse::<f64>() else { continue };
        out.push(Spot {
            skimmer: f[c_sk].trim().into(),
            skimmer_cont: f[c_cont].trim().into(),
            freq_khz,
            dx: f[c_dx].trim().to_uppercase(),
            db: f[c_db].trim().parse().ok(),
            minute_utc: f[c_date].trim().get(..16).unwrap_or_default().into(),
            wpm: f[c_wpm].trim().parse().ok(),
        });
    }
    Ok(out)
}

/// Passband and time of a recorded clip.
#[derive(Debug, Clone)]
pub struct ClipWindow {
    pub lo_khz: f64,
    pub hi_khz: f64,
    /// ISO 8601, e.g. "2026-11-29T22:33:34.123Z"
    pub start_utc: String,
    pub seconds: f64,
    pub slack_min: i64,
}

/// Minutes since the start of the day for "YYYY-MM-DD HH:MM" or ISO time,
/// plus the date part; None if malformed.
fn day_minute(s: &str) -> Option<(String, i64)> {
    let date = s.get(..10)?.to_string();
    let h: i64 = s.get(11..13)?.parse().ok()?;
    let m: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19).and_then(|x| x.parse().ok()).unwrap_or(0);
    Some((date, h * 60 + m + if sec >= 30 { 1 } else { 0 }))
}

/// Spots inside the clip's passband and time window (one per call, nearest in frequency to the band centre kept first).
pub fn spots_in<'a>(spots: &'a [Spot], w: &ClipWindow) -> Vec<&'a Spot> {
    let Some((date, t0)) = day_minute(&w.start_utc) else { return vec![] };
    let t1 = t0 + (w.seconds / 60.0).ceil() as i64;
    let mut out: Vec<&Spot> = spots
        .iter()
        .filter(|s| s.freq_khz >= w.lo_khz && s.freq_khz <= w.hi_khz)
        .filter(|s| day_minute(&s.minute_utc).is_some_and(|(d, t)| d == date && t >= t0 - w.slack_min && t <= t1 + w.slack_min))
        .collect();
    out.sort_by(|a, b| a.dx.cmp(&b.dx).then(a.freq_khz.total_cmp(&b.freq_khz)));
    out.dedup_by(|a, b| a.dx == b.dx);
    out
}

/// How a clip's audio maps to RF: `rf_khz = dial_khz + sign * tone_khz`,
/// and the RF passband `(lo, hi)`. LSB, or a filter given below the dial
/// (negative, as in the WebSDR CW mode), is the lower sideband; the filter
/// edges count as audio offsets whatever their sign.
pub fn sideband(dial_khz: f64, mode: &str, filter_khz: [f64; 2]) -> (f64, f64, f64) {
    let sign = if mode.eq_ignore_ascii_case("LSB") || filter_khz[1] <= 0.0 { -1.0 } else { 1.0 };
    let (a, b) = (dial_khz + sign * filter_khz[0].abs(), dial_khz + sign * filter_khz[1].abs());
    (sign, a.min(b), a.max(b))
}

/// The day's file in the RBN archive (published the next day).
pub fn rbn_url(date: &str) -> String {
    format!("https://data.reversebeacon.net/rbn_history/{}.zip", date.replace('-', ""))
}

/// The unzipped RBN CSV for `date` ("YYYY-MM-DD") under `root`:
/// `root/YYYYMMDD/YYYYMMDD.csv` or `root/YYYYMMDD.csv`, whichever exists.
pub fn rbn_file_in(root: &Path, date: &str) -> Option<std::path::PathBuf> {
    let d = date.replace('-', "");
    [root.join(&d).join(format!("{d}.csv")), root.join(format!("{d}.csv"))].into_iter().find(|p| p.is_file())
}

/// Tokens shaped like amateur call signs: letters and digits, at least one
/// digit followed by a letter, optional /suffix (e.g. YT7X, 9A5W, DL1ABC/P).
/// Unique, in order of first appearance.
pub fn call_tokens(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    text.split_whitespace().filter(|t| call_shaped(t)).filter(|t| seen.insert(*t)).map(str::to_string).collect()
}

fn call_shaped(t: &str) -> bool {
    let base = t.split('/').max_by_key(|p| p.len()).unwrap_or(t);
    let b = base.as_bytes();
    (3..=7).contains(&b.len())
        && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && b.windows(2).enumerate().any(|(i, w)| i + 1 < b.len() && w[0].is_ascii_digit() && w[1].is_ascii_uppercase())
        && b.iter().any(|c| c.is_ascii_uppercase())
        && !matches!(t, "5NN" | "599")
}

/// Tokens that would be call-shaped if their unreadable characters (`*`)
/// were letters or digits. `call_tokens` cannot count them; a decoder that
/// marks more groups unreadable would otherwise look as if it produced fewer
/// unconfirmed calls. Unique, in order of first appearance.
pub fn unreadable_call_tokens(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    text.split_whitespace().filter(|t| t.contains('*') && ["A", "0"].iter().any(|r| call_shaped(&t.replace('*', r)))).filter(|t| seen.insert(*t)).map(str::to_string).collect()
}

/// How loose "confirmed by an RBN spot that day" is: the share of single
/// character substitutions (letter for letter, digit for digit) of `calls`
/// that are themselves spotted that day. `trials` substitutions per call,
/// deterministic for a given `seed`.
pub fn chance_match_rate(calls: &[String], day: &std::collections::HashSet<&str>, trials: usize, seed: u64) -> f64 {
    use rand::{RngExt, SeedableRng};
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
    let (mut hit, mut tot) = (0usize, 0usize);
    for c in calls {
        let pos: Vec<usize> = c.bytes().enumerate().filter(|(_, b)| b.is_ascii_alphanumeric()).map(|(i, _)| i).collect();
        if pos.is_empty() {
            continue;
        }
        for _ in 0..trials {
            let mut b = c.clone().into_bytes();
            let i = pos[rng.random_range(0..pos.len())];
            let old = b[i];
            // a different character of the same kind
            b[i] = if old.is_ascii_digit() { b'0' + (old - b'0' + rng.random_range(1..10)) % 10 } else { b'A' + (old - b'A' + rng.random_range(1..26)) % 26 };
            tot += 1;
            hit += day.contains(std::str::from_utf8(&b).expect("ascii")) as usize;
        }
    }
    hit as f64 / tot.max(1) as f64
}
