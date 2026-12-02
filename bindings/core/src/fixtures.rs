//! Synthetic test audio for the binding tests (feature `fixtures`).
//!
//! Per case, `<name>.wav` (16-bit) and `<name>.f32` (raw little-endian
//! float32), plus `fixtures.json`: `[{name, text, wpm, snr_db, sr, gap_ends,
//! wav, f32}]`. `gap_ends[k]` is the stream time (s) at which letter `k`
//! (spaces skipped) has its letter gap closed: 3 units after its last mark.
//! The latency tests of every binding measure when the shown text first holds
//! letters `0..=k`; letters whose gap ends after `WARM_S` must show within
//! `MAX_LATENCY_S`, earlier ones (carrier and speed acquisition) within
//! `COLD_LATENCY_S`. Same rule as `morse-decoder/tests/stream_latency.rs`.
use std::path::{Path, PathBuf};

use morse_core::{encode, encode_with, timeline, CodeTable, EncodeOpts, KeySpan, TimingParams};
use morse_synth::{render_audio, write_wav, ChannelParams, ToneParams};

const TEXT: &str = "PARIS CQ DE W1ABC K";
const SR: u32 = 8000;
const LEAD_S: f32 = 0.5;

fn gap_ends(spans: &[KeySpan], dit: f64) -> Vec<f64> {
    let mut out = vec![];
    for (i, s) in spans.iter().enumerate() {
        if !s.on {
            continue;
        }
        let ends_char = spans.get(i + 1).is_none_or(|n| !n.on && n.dur_s > 2.0 * dit);
        if ends_char {
            out.push(LEAD_S as f64 + s.start_s + s.dur_s + 3.0 * dit);
        }
    }
    out
}

/// Russian sample text for the pack tests (decode after loading `ru`).
pub const RU_TEXT: &str = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ К РЕКЕ";

/// Clean 700 Hz keying of `text` in code table `table` (e.g.
/// `"cyrillic-ru"`) at `wpm`, mono at `sr` Hz, with 0.5 s lead and tail.
pub fn render_text(text: &str, table: &str, wpm: f32, sr: u32) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    render_text_at(text, table, wpm, sr, 700.0, 0.5)
}

/// `render_text` on a `freq_hz` carrier at `amplitude` (peak).
pub fn render_text_at(text: &str, table: &str, wpm: f32, sr: u32, freq_hz: f32, amplitude: f32) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let t = CodeTable::builtin(table).ok_or_else(|| format!("no code table {table}"))?;
    let spans = timeline(&encode_with(text, &t, None, false)?, &TimingParams { wpm, ..Default::default() })?;
    let tone = ToneParams { freq_hz, amplitude, ..Default::default() };
    let mut x = render_audio(&spans, &tone, &ChannelParams::default(), sr, LEAD_S)?;
    x.extend(std::iter::repeat_n(0.0, sr as usize / 2));
    Ok(x)
}

/// Letters whose gap closes after this stream time count as warm, s.
pub const WARM_S: f64 = 3.0;
/// Latency limit for warm letters, s (design: about 200 ms).
pub const MAX_LATENCY_S: f64 = 0.2;
/// Latency limit while the decoder acquires the carrier and speed, s.
pub const COLD_LATENCY_S: f64 = 3.0;

/// One fixture as listed in `fixtures.json`.
#[derive(Debug, Clone)]
pub struct Fixture {
    pub name: String,
    pub text: String,
    pub sr: u32,
    pub gap_ends: Vec<f64>,
    pub f32_path: PathBuf,
    pub wav_path: PathBuf,
}

/// Write the fixtures into `out` and return them.
pub fn write_all(out: &Path) -> Result<Vec<Fixture>, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out)?;
    let mut list = vec![];
    let mut fx = vec![];
    for (wpm, snr) in [(20.0f32, None), (40.0, None), (20.0, Some(12.0f32))] {
        let name = format!("paris_{}wpm_{}", wpm as u32, snr.map_or("clean".into(), |s| format!("{}db", s as i32)));
        let spans = timeline(&encode(TEXT, EncodeOpts::default())?, &TimingParams { wpm, ..Default::default() })?;
        let tone = ToneParams { freq_hz: 700.0, ..Default::default() };
        let ch = ChannelParams { snr_db: snr, seed: 9, ..Default::default() };
        let mut x = render_audio(&spans, &tone, &ch, SR, LEAD_S)?;
        let dit = 1.2 / wpm as f64;
        // the clip must outlast the last letter gap
        x.extend(std::iter::repeat_n(0.0, ((3.0 * dit + 0.3) * SR as f64) as usize));
        write_wav(&out.join(format!("{name}.wav")), &x, SR)?;
        let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(out.join(format!("{name}.f32")), bytes)?;
        fx.push(Fixture {
            name: name.clone(),
            text: TEXT.into(),
            sr: SR,
            gap_ends: gap_ends(&spans, dit),
            f32_path: out.join(format!("{name}.f32")),
            wav_path: out.join(format!("{name}.wav")),
        });
        list.push(serde_json::json!({
            "name": name, "text": TEXT, "wpm": wpm, "snr_db": snr, "sr": SR,
            "gap_ends": gap_ends(&spans, dit),
            "wav": format!("{name}.wav"), "f32": format!("{name}.f32"),
        }));
    }
    std::fs::write(out.join("fixtures.json"), serde_json::to_string_pretty(&list)?)?;
    Ok(fx)
}

impl Fixture {
    /// Letters of the text, spaces skipped.
    pub fn letters(&self) -> Vec<char> {
        self.text.chars().filter(|c| *c != ' ').collect()
    }

    /// Record a shown text at stream time `t`: fills `first_ok[k]` the first
    /// time letters `0..=k` are shown correctly (`first_ok` starts as NaN).
    pub fn observe(&self, shown: &str, t: f64, first_ok: &mut [f64]) {
        let truth = self.letters();
        let shown: Vec<char> = shown.chars().filter(|c| *c != ' ').collect();
        for k in 0..truth.len().min(first_ok.len()) {
            if first_ok[k].is_nan() && shown.len() > k && shown[..=k] == truth[..=k] {
                first_ok[k] = t;
            }
        }
    }

    /// Check first-shown times against the latency limits. Returns the worst
    /// warm and cold latency, s.
    pub fn check_latency(&self, first_ok: &[f64]) -> Result<(f64, f64), String> {
        if first_ok.len() != self.gap_ends.len() {
            return Err(format!("{}: {} times for {} letters", self.name, first_ok.len(), self.gap_ends.len()));
        }
        let lat: Vec<(f64, f64)> = first_ok.iter().zip(&self.gap_ends).map(|(t, e)| (t - e, *e)).collect();
        if lat.iter().any(|(l, _)| !l.is_finite()) {
            return Err(format!("{}: letters never shown: {lat:?}", self.name));
        }
        let warm = lat.iter().filter(|(_, e)| *e >= WARM_S).map(|(l, _)| *l).fold(f64::NEG_INFINITY, f64::max);
        let cold = lat.iter().filter(|(_, e)| *e < WARM_S).map(|(l, _)| *l).fold(f64::NEG_INFINITY, f64::max);
        if warm > MAX_LATENCY_S || cold > COLD_LATENCY_S {
            return Err(format!("{}: warm max {warm:.3} s, cold max {cold:.3} s: {lat:?}", self.name));
        }
        Ok((warm, cold))
    }
}
