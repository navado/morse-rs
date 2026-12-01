//! Held-out synthetic evaluation, separate from the M1 matrix.
//!
//! M1 (`datasets/corpus/en.txt`, its seeds) has been looked at during
//! tuning, so its numbers are no longer an unbiased check. This set uses its
//! own texts (written here; not in the M1 corpus and not passed to
//! `build-prior`), its own seed and three repeats per cell, including the
//! jitter 0.25 and 0 dB cells. A second set holds non-Morse inputs (noise,
//! carriers, other keyed modes) where the right output is no text at all.

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::Pcm;
use morse_synth::{render_audio, ChannelParams, ToneParams};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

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

/// Seed of the held-out set (M1 uses its own matrix seeds).
pub const HELDOUT_SEED: u64 = 20_261_130;

/// Text kinds: English, ham traffic, random 5-character groups (no prior help possible).
pub const HELDOUT_KINDS: [&str; 3] = ["en", "ham", "rand"];
pub const HELDOUT_SNRS: [Option<f32>; 5] = [None, Some(12.0), Some(6.0), Some(3.0), Some(0.0)];
pub const HELDOUT_JITTERS: [f32; 3] = [0.0, 0.15, 0.25];
pub const HELDOUT_WPMS: [f32; 4] = [12.0, 20.0, 30.0, 45.0];
pub const HELDOUT_REPEATS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct HeldoutCase {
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
        let t = TimingParams { wpm: self.wpm, jitter: self.jitter, seed: self.seed, ..Default::default() };
        let spans = timeline(&encode(&self.text, EncodeOpts::default()).expect("held-out text encodes"), &t).expect("valid timing");
        let ch = ChannelParams { snr_db: self.snr_db, seed: self.seed ^ 0x9e37_79b9, ..Default::default() };
        Pcm { sr: 8000, samples: render_audio(&spans, &ToneParams::default(), &ch, 8000, 0.5).expect("render") }
    }
}

fn words(corpus: &str) -> Vec<String> {
    corpus
        .split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_ascii_alphanumeric() || morse_core::itu_code(*c).is_some()).collect::<String>().to_uppercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn pick_text(kind: &str, rng: &mut StdRng, n: usize) -> String {
    if kind == "rand" {
        let ch = |k: u8| if k < 26 { (b'A' + k) as char } else { (b'0' + k - 26) as char };
        return (0..n).map(|_| (0..5).map(|_| ch(rng.gen_range(0..36u8))).collect::<String>()).collect::<Vec<_>>().join(" ");
    }
    let w = words(if kind == "en" { HELDOUT_EN } else { HELDOUT_HAM });
    let s = rng.gen_range(0..w.len());
    (0..n).map(|i| w[(s + i) % w.len()].clone()).collect::<Vec<_>>().join(" ")
}

/// All held-out cases: kinds x SNR x jitter x WPM x repeats (540 cases).
pub fn heldout_cases() -> Vec<HeldoutCase> {
    heldout_cases_seeded(HELDOUT_SEED)
}

/// The held-out matrix drawn with another seed (for tuning without
/// touching the report seed).
pub fn heldout_cases_seeded(seed: u64) -> Vec<HeldoutCase> {
    let mut out = vec![];
    for kind in HELDOUT_KINDS {
        for snr_db in HELDOUT_SNRS {
            for jitter in HELDOUT_JITTERS {
                // one stream per cell: a cell's texts do not depend on the other cells
                let mut rng = StdRng::seed_from_u64(seed ^ (out.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
                for wpm in HELDOUT_WPMS {
                    for _ in 0..HELDOUT_REPEATS {
                        let n = rng.gen_range(8..=12);
                        let text = pick_text(kind, &mut rng, n);
                        out.push(HeldoutCase { kind, snr_db, jitter, wpm, text, seed: rng.gen() });
                    }
                }
            }
        }
    }
    out
}

/// Non-Morse inputs: none should produce text.
pub const NOISE_KINDS: [&str; 5] = ["noise", "steady", "fading", "rttyish", "fsk45"];

fn gauss(rng: &mut StdRng) -> f32 {
    let u1: f32 = rng.gen::<f32>().max(1e-9);
    let u2: f32 = rng.gen();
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
                    left = (-(rng.gen::<f32>().max(1e-6)).ln() * 0.06 * sr as f32) as usize + 80;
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
                    on = rng.gen();
                }
                if on {
                    *v += a * tone(i);
                }
            }
        }
        other => panic!("unknown noise kind {other}"),
    }
    Pcm { sr, samples: x }
}

/// Non-space characters per minute of output.
pub fn chars_per_min(text: &str, secs: f64) -> f64 {
    text.chars().filter(|c| !c.is_whitespace()).count() as f64 * 60.0 / secs
}
