//! Held-out synthetic evaluation, separate from the M1 matrix.
//!
//! M1 (`datasets/corpus/en.txt`, its seeds) has been looked at during
//! tuning, so its numbers are no longer an unbiased check. This set uses its
//! own texts (written here; not in the M1 corpus and not passed to
//! `build-prior`), its own seed and three repeats per cell, including the
//! jitter 0.25 and 0 dB cells. A second set holds non-Morse inputs (noise,
//! carriers, other keyed modes, band-filtered noise) where the right output
//! is no text at all, and a third realistic channels and fists (Watterson
//! fading, receiver filter, AGC, bug keys, weighting, speed drift).
//!
//! Two text sets: `v1` (`HELDOUT_EN`, `HELDOUT_HAM`), looked at while the
//! defaults were tuned, and `fresh` (`FRESH_EN`, `FRESH_HAM`, groups from
//! their own random stream), written for the release review and used only
//! for reporting. The old report seed `HELDOUT_SEED` was used in tuning
//! too; tune on seeds 1000-1999 with `v1`, report on 9001-9010 with `fresh`.

use morse_core::{encode, timeline, EncodeOpts, KeySpan, TimingParams};
use morse_decoder::Pcm;
use morse_synth::{apply_fist, render_audio, Agc, ChannelParams, Fist, FlatFading, ToneParams};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

/// English sentences for the held-out set (written for it; not from any corpus).
pub const HELDOUT_EN: &str = "Grandmother kept her violin in a wooden box under the kitchen window. \
Every spring the river floods the lower meadow and the cattle move up to the ridge. \
The doctor asked whether the medicine had helped with the cough during the night. \
Our expedition reached the glacier camp two days later than the schedule required. \
Nobody expected the young engineer to repair the bridge before the winter market. \
Hungry travellers queued outside the bakery while the church bell struck eight. \
The museum bought a rare map of the island drawn by a Portuguese captain. \
Children were throwing pebbles into the pond and counting the circles on the water. \
A quiet clerk copied every invoice twice because the printer jammed again. \
Mountain villages lose electricity whenever heavy snow breaks the old cables.";

/// Amateur-radio traffic for the held-out set (written for it).
pub const HELDOUT_HAM: &str = "CQ CQ DE SM5XYZ SM5XYZ K \
SM5XYZ DE JA1QRT JA1QRT KN \
JA1QRT DE SM5XYZ GM DR OM TNX FER CALL UR RST 579 579 NAME LARS QTH UPPSALA HW? BK \
R TNX LARS UR 559 QSB HR NAME KENJI QTH YOKOHAMA RIG TS590 PWR 100W ANT 4 EL YAGI WX RAIN 12C \
CQ TEST PY2ZEA PY2ZEA TEST \
VE3KTB 5NN 11 TU PY2ZEA TEST ZS6WN 5NN 38 TU \
CQ WW OH8X OH8X TEST UA9CDC 5NN 17 R TU OH8X \
VK2GR 5NN 3T TU 4X4DZ 5NN 2T QRZ? LU5FF TEST \
EA8RM 5NN 33 TU HB9CA 5NN A4 TU CQ ZL1BQD TEST \
QRL? QSY UP 2 PSE QRS AGN? NR? CFM 73 ES GL SK E E \
G4IRN DE 9A2AA R R FB OM TNX QSO 73 GB CU AGN DE 9A2AA SK";

/// English sentences of the `fresh` text set (written for the release
/// review; not in any corpus, prior or tuning run).
pub const FRESH_EN: &str = "The lighthouse keeper painted the iron railing green before the autumn storms arrived. \
Seven students missed the last ferry and slept on benches in the harbour office. \
A retired pilot grows tomatoes on the flat roof of the old cinema. \
Fresh snow covered the tracks so the hunters followed the frozen stream instead. \
The orchestra rehearsed the final movement until the conductor finally smiled. \
My neighbour borrowed a ladder in March and returned it with a basket of plums. \
Heavy trucks rattle the windows of the library every morning at half past six. \
Scientists counted fourteen new species of beetle in the flooded forest. \
The tailor measured the groom twice and still cut the sleeves too short. \
During the blackout the whole street gathered around a single candle and told stories. \
Our cat sleeps on the warm radio whenever the station broadcasts the weather. \
Volunteers carried sandbags along the canal while the rain kept falling.";

/// Amateur-radio traffic of the `fresh` text set (written for the review).
pub const FRESH_HAM: &str = "CQ CQ CQ DE OZ7FB OZ7FB PSE K \
OZ7FB DE W8QJR W8QJR AR \
W8QJR DE OZ7FB TNX FER QSO OM UR RST 589 589 QTH ODENSE NAME BENT HW CPY? KN \
FB BENT RST 469 469 NAME RAY QTH COLUMBUS OHIO RIG IC7300 ES DIPOLE WX SUNNY 18C \
TEST DL0WRC DL0WRC \
K3ZO 599 05 TU DL0WRC TEST S53M 599 15 TU \
CQ CQ TEST IR4X IR4X UR5MID 5NN 16 TU \
JH1EIZ 5NN 25 TU RA3CW 5NN 1E TU QRZ? F6DXE TEST \
EI9KF 5NN 14 ON4UN 5NN 0B TU QRL? CQ IK2SGC \
AGN PSE QRM QSB QRZ? R R TU 73 CUL SK \
YO3APG DE CT1BOH R FB DR OM TNX RPRT 73 ES HPE CUAGN SK TU";

/// Which sentences, ham lines and groups the held-out cases draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextSet {
    /// `HELDOUT_EN` / `HELDOUT_HAM`: seen during tuning.
    #[default]
    V1,
    /// `FRESH_EN` / `FRESH_HAM`: report only.
    Fresh,
}

impl std::str::FromStr for TextSet {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "v1" => Ok(Self::V1),
            "fresh" => Ok(Self::Fresh),
            o => Err(format!("unknown text set {o:?}; expected v1 or fresh")),
        }
    }
}

impl TextSet {
    pub fn name(self) -> &'static str {
        match self {
            Self::V1 => "v1",
            Self::Fresh => "fresh",
        }
    }

    fn corpus(self, kind: &str) -> &'static str {
        match (self, kind) {
            (Self::V1, "en") => HELDOUT_EN,
            (Self::V1, _) => HELDOUT_HAM,
            (Self::Fresh, "en") => FRESH_EN,
            (Self::Fresh, _) => FRESH_HAM,
        }
    }

    /// Salt of the case streams (a fresh set never repeats v1's draws).
    fn salt(self) -> u64 {
        match self {
            Self::V1 => 0,
            Self::Fresh => 0x5eed_f2e5_0000_0001,
        }
    }
}

/// The old report seed of the held-out set. It was used while the
/// defaults were tuned, so its numbers are not a held-out check.
pub const HELDOUT_SEED: u64 = 20_261_130;

/// Seeds to tune on (`morse-heldout --seeds 1000..1004`).
pub const TUNING_SEEDS: std::ops::RangeInclusive<u64> = 1000..=1999;
/// Seeds to report on, with the fresh text set (`--seeds 9001..9010 --texts fresh`).
pub const REPORT_SEEDS: std::ops::RangeInclusive<u64> = 9001..=9010;

/// Text kinds: English, ham traffic, random 5-character groups (no prior help possible).
pub const HELDOUT_KINDS: [&str; 3] = ["en", "ham", "rand"];
pub const HELDOUT_SNRS: [Option<f32>; 5] = [None, Some(12.0), Some(6.0), Some(3.0), Some(0.0)];
pub const HELDOUT_JITTERS: [f32; 3] = [0.0, 0.15, 0.25];
pub const HELDOUT_WPMS: [f32; 4] = [12.0, 20.0, 30.0, 45.0];
pub const HELDOUT_REPEATS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct HeldoutCase {
    /// Realistic condition (`REALISTIC_CONDS`), or "" for the main grid.
    pub cond: &'static str,
    pub kind: &'static str,
    pub snr_db: Option<f32>,
    pub jitter: f32,
    pub wpm: f32,
    pub text: String,
    pub seed: u64,
}

impl HeldoutCase {
    /// Short tag of the SNR: "clean" or the value in dB.
    pub fn snr_tag(&self) -> String {
        self.snr_db.map_or("clean".into(), |x| format!("{x}"))
    }

    /// Render at 8 kHz with 0.5 s of lead and tail.
    pub fn render(&self) -> Pcm {
        let (dah_ratio, fist, extra) = realistic(self.cond, self.seed);
        let t = TimingParams { wpm: self.wpm, jitter: self.jitter, seed: self.seed, dah_ratio, ..Default::default() };
        let mut spans = timeline(&encode(&self.text, EncodeOpts::default()).expect("held-out text encodes"), &t).expect("valid timing");
        if let Some(f) = fist {
            spans = apply_fist(&spans, self.wpm, &f).expect("valid fist");
        }
        let ch = ChannelParams { snr_db: self.snr_db, seed: self.seed ^ 0x9e37_79b9, ..extra };
        Pcm { sr: 8000, samples: render_audio(&spans, &ToneParams::default(), &ch, 8000, 0.5).expect("render") }
    }
}

/// Realistic conditions: Watterson-like flat Rayleigh fading (Doppler
/// spread 0.1, 0.5, 2 Hz) at 12 dB, Rician (K 6 dB, 1 Hz) at 6 dB, a
/// receiver CW filter (250 or 500 Hz) at 6 dB, AGC pumping at 12 dB, and at
/// 12 dB fists: a bug key, heavy weighting (+0.35 dit), light sending
/// (dah 2.3 dits, -0.1 dit) and slow speed drift (10 %, 8 s). Hand jitter
/// 5 % on all but the bug (which has its own).
pub const REALISTIC_CONDS: [&str; 11] =
    ["watterson-0.1hz", "watterson-0.5hz", "watterson-2hz", "rician-k6-1hz", "cwfilter-250", "cwfilter-500", "agc", "bug", "weight-heavy", "weight-light", "drift"];
pub const REALISTIC_WPMS: [f32; 4] = [12.0, 18.0, 25.0, 35.0];

/// SNR and jitter of a realistic condition.
fn realistic_snr_jitter(cond: &str) -> (Option<f32>, f32) {
    let snr = match cond {
        "rician-k6-1hz" | "cwfilter-250" | "cwfilter-500" => 6.0,
        _ => 12.0,
    };
    (Some(snr), if cond == "bug" { 0.0 } else { 0.05 })
}

/// Dah ratio, fist and channel extras of a condition ("" = none).
fn realistic(cond: &str, seed: u64) -> (f32, Option<Fist>, ChannelParams) {
    let ch = |f: Option<FlatFading>, rx: Option<f32>, agc: Option<Agc>| ChannelParams { flat_fading: f, rx_filter_hz: rx, agc, ..Default::default() };
    let fist = |f: Fist| Some(Fist { seed: seed ^ 0xf157, ..f });
    let none = ChannelParams::default();
    match cond {
        "" => (3.0, None, none),
        "watterson-0.1hz" => (3.0, None, ch(Some(FlatFading { doppler_hz: 0.1, k_db: None }), None, None)),
        "watterson-0.5hz" => (3.0, None, ch(Some(FlatFading { doppler_hz: 0.5, k_db: None }), None, None)),
        "watterson-2hz" => (3.0, None, ch(Some(FlatFading { doppler_hz: 2.0, k_db: None }), None, None)),
        "rician-k6-1hz" => (3.0, None, ch(Some(FlatFading { doppler_hz: 1.0, k_db: Some(6.0) }), None, None)),
        "cwfilter-250" => (3.0, None, ch(None, Some(250.0), None)),
        "cwfilter-500" => (3.0, None, ch(None, Some(500.0), None)),
        "agc" => (3.0, None, ch(None, Some(500.0), Some(Agc::default()))),
        "bug" => (3.0, fist(Fist { bug: true, ..Default::default() }), none),
        "weight-heavy" => (3.0, fist(Fist { weight_dits: 0.35, ..Default::default() }), none),
        "weight-light" => (2.3, fist(Fist { weight_dits: -0.1, ..Default::default() }), none),
        "drift" => (3.0, fist(Fist { drift_sd: 0.1, drift_tau_s: 8.0, ..Default::default() }), none),
        other => panic!("unknown realistic condition {other}"),
    }
}

/// Realistic-condition cases for one seed: conditions x kinds x WPM (132).
pub fn realistic_cases(seed: u64, texts: TextSet) -> Vec<HeldoutCase> {
    let mut out = vec![];
    for (ci, cond) in REALISTIC_CONDS.iter().enumerate() {
        for (ki, kind) in HELDOUT_KINDS.iter().copied().enumerate() {
            let cell = (ci * HELDOUT_KINDS.len() + ki) as u64 + 1;
            let mut rng = StdRng::seed_from_u64(seed ^ texts.salt() ^ 0x0ea1_1571_c000_0000 ^ cell.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            for wpm in REALISTIC_WPMS {
                let n = rng.random_range(8..=12);
                let text = pick_text(kind, texts, &mut rng, n);
                let (snr_db, jitter) = realistic_snr_jitter(cond);
                out.push(HeldoutCase { cond, kind, snr_db, jitter, wpm, text, seed: rng.random() });
            }
        }
    }
    out
}

fn words(corpus: &str) -> Vec<String> {
    corpus
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_ascii_alphanumeric() || morse_core::itu_code(*c).is_some()).collect::<String>().to_uppercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn pick_text(kind: &str, texts: TextSet, rng: &mut StdRng, n: usize) -> String {
    if kind == "rand" {
        let ch = |k: u8| if k < 26 { (b'A' + k) as char } else { (b'0' + k - 26) as char };
        return (0..n).map(|_| (0..5).map(|_| ch(rng.random_range(0..36u8))).collect::<String>()).collect::<Vec<_>>().join(" ");
    }
    let w = words(texts.corpus(kind));
    let s = rng.random_range(0..w.len());
    (0..n).map(|i| w[(s + i) % w.len()].clone()).collect::<Vec<_>>().join(" ")
}

/// All held-out cases: kinds x SNR x jitter x WPM x repeats (540 cases).
pub fn heldout_cases() -> Vec<HeldoutCase> {
    heldout_cases_seeded(HELDOUT_SEED)
}

/// The held-out matrix drawn with another seed, v1 texts.
pub fn heldout_cases_seeded(seed: u64) -> Vec<HeldoutCase> {
    heldout_cases_with(seed, TextSet::V1)
}

/// The held-out matrix drawn with `seed` from the text set `texts`.
pub fn heldout_cases_with(seed: u64, texts: TextSet) -> Vec<HeldoutCase> {
    let mut out = vec![];
    for kind in HELDOUT_KINDS {
        for snr_db in HELDOUT_SNRS {
            for jitter in HELDOUT_JITTERS {
                // one stream per cell: a cell's texts do not depend on the other cells
                let mut rng = StdRng::seed_from_u64(seed ^ texts.salt() ^ (out.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                for wpm in HELDOUT_WPMS {
                    for _ in 0..HELDOUT_REPEATS {
                        let n = rng.random_range(8..=12);
                        let text = pick_text(kind, texts, &mut rng, n);
                        out.push(HeldoutCase { cond: "", kind, snr_db, jitter, wpm, text, seed: rng.random() });
                    }
                }
            }
        }
    }
    out
}

/// Non-Morse inputs: none should produce text. The `band*`, `ssb` and
/// `cwfilter` kinds are noise only, through a receiver filter: brick-wall
/// 400-900 Hz with a -60 dB stop band, 575-825 Hz at -40 dB, an SSB
/// filter 300-2700 Hz at -60 dB, and a 4-pole 500 Hz band-pass at 700 Hz.
pub const NOISE_KINDS: [&str; 9] = ["noise", "steady", "fading", "rttyish", "fsk45", "band500", "band250", "ssb", "cwfilter"];

/// Brick-wall filter in the frequency domain: gain 1 within `lo..=hi` Hz,
/// `stop_db` outside.
fn brick(x: &mut [f32], sr: u32, lo: f64, hi: f64, stop_db: f64) {
    use rustfft::{num_complex::Complex, FftPlanner};
    let n = x.len();
    if n == 0 {
        return;
    }
    let mut buf: Vec<Complex<f64>> = x.iter().map(|&v| Complex::new(v as f64, 0.0)).collect();
    let mut planner = FftPlanner::<f64>::new();
    planner.plan_fft_forward(n).process(&mut buf);
    let stop = 10f64.powf(stop_db / 20.0);
    for (k, b) in buf.iter_mut().enumerate() {
        let f = k.min(n - k) as f64 * sr as f64 / n as f64;
        *b *= if (lo..=hi).contains(&f) { 1.0 } else { stop };
    }
    planner.plan_fft_inverse(n).process(&mut buf);
    for (v, b) in x.iter_mut().zip(&buf) {
        *v = (b.re / n as f64) as f32;
    }
}

/// Scale `x` to standard deviation `sd`.
fn rescale(x: &mut [f32], sd: f64) {
    let rms = (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64).sqrt();
    if rms > 0.0 {
        x.iter_mut().for_each(|v| *v = (*v as f64 * sd / rms) as f32);
    }
}

fn gauss(rng: &mut StdRng) -> f32 {
    let u1: f32 = rng.random::<f32>().max(1e-9);
    let u2: f32 = rng.random();
    (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
}

/// `secs` of 8 kHz audio: white noise plus, by kind, nothing (`noise`), a
/// steady 700 Hz carrier (`steady`), a slowly fading one (`fading`), random
/// telegraph keying with exponential dwell of mean 70 ms (`rttyish`) or
/// 45.45-baud random on/off keying (`fsk45`, one leg of RTTY). Tone about
/// 10 dB over the noise in 500 Hz.
pub fn noise_pcm(kind: &str, seed: u64, secs: f64) -> Pcm {
    let sr = 8000u32;
    let n = (secs * sr as f64) as usize;
    let mut rng = StdRng::seed_from_u64(seed);
    let mut x: Vec<f32> = (0..n).map(|_| 0.1 * gauss(&mut rng)).collect();
    let a = (2.0f32 * 0.01 * 500.0 / 4000.0 * 10.0).sqrt();
    let w = 2.0 * std::f32::consts::PI * 700.0 / sr as f32;
    let tone = |i: usize| (w * (i % 8000) as f32).sin();
    match kind {
        "noise" => {}
        "steady" => x.iter_mut().enumerate().for_each(|(i, v)| *v += a * tone(i)),
        "fading" => x.iter_mut().enumerate().for_each(|(i, v)| {
            let t = i as f32 / sr as f32;
            let tau = 2.0 * std::f32::consts::PI;
            let g = 0.55 + 0.45 * (tau * 0.4 * t).sin() * (tau * 0.13 * t).cos();
            *v += a * g * tone(i)
        }),
        "rttyish" => {
            let (mut on, mut left) = (false, 0usize);
            for (i, v) in x.iter_mut().enumerate() {
                if left == 0 {
                    on = !on;
                    left = (-(rng.random::<f32>().max(1e-6)).ln() * 0.06 * sr as f32) as usize + 80;
                }
                left -= 1;
                if on {
                    *v += a * tone(i);
                }
            }
        }
        "fsk45" => {
            let bit = (sr as f32 / 45.45) as usize;
            let mut on = false;
            for (i, v) in x.iter_mut().enumerate() {
                if i % bit == 0 {
                    on = rng.random();
                }
                if on {
                    *v += a * tone(i);
                }
            }
        }
        "band500" => brick(&mut x, sr, 400.0, 900.0, -60.0),
        "band250" => brick(&mut x, sr, 575.0, 825.0, -40.0),
        "ssb" => brick(&mut x, sr, 300.0, 2700.0, -60.0),
        "cwfilter" => {
            // a 500 Hz band-pass through the synthesiser's receiver filter
            let ch = ChannelParams { rx_filter_hz: Some(500.0), ..Default::default() };
            let silent = vec![KeySpan { on: false, start_s: 0.0, dur_s: secs }];
            let mut y = render_audio(&silent, &ToneParams::default(), &ChannelParams { snr_db: Some(0.0), seed, ..ch }, sr, 0.0).expect("render");
            y.truncate(n);
            x = y;
        }
        other => panic!("unknown noise kind {other}"),
    }
    if matches!(kind, "band500" | "band250" | "ssb" | "cwfilter") {
        rescale(&mut x, 0.1);
    }
    Pcm { sr, samples: x }
}

/// Non-space characters per minute of output.
pub fn chars_per_min(text: &str, secs: f64) -> f64 {
    text.chars().filter(|c| !c.is_whitespace()).count() as f64 * 60.0 / secs
}
