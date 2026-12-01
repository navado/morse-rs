//! Light keying (short dahs) still decodes; clean keying that is not Morse
//! still gives no text.

mod common;

use common::spans;
use morse_core::TimingParams;
use morse_decoder::*;
use morse_synth::{render_audio, ChannelParams, ToneParams};

const TEXT: &str = "CQ CQ DE DL1ABC DL1ABC PSE K THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 599 TU";

#[test]
fn dah_ratios_from_two_to_three_decode() {
    for ratio in [2.0f32, 2.2, 2.5, 3.0] {
        for snr in [None, Some(12.0f32)] {
            let s = spans(TEXT, TimingParams { wpm: 22.0, dah_ratio: ratio, ..Default::default() });
            let x = render_audio(&s, &ToneParams::default(), &ChannelParams { snr_db: snr, seed: 7, ..Default::default() }, 8000, 0.5).unwrap();
            let r = decode_pcm(&Pcm { sr: 8000, samples: x }, &DecoderConfig::default());
            assert_eq!(r.text, TEXT, "dah ratio {ratio}, snr {snr:?}: {:?}", r.status);
        }
    }
}

/// Random telegraph keying: on/off with exponential dwell (mean 70 ms),
/// a tone about 10 dB over the noise in 500 Hz.
fn random_telegraph(seed: u64, secs: f64) -> Pcm {
    let sr = 8000u32;
    let mut st = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut uni = || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f64 / (1u64 << 53) as f64
    };
    let a = (2.0f64 * 0.01 * 500.0 / 4000.0 * 10.0).sqrt();
    let (mut on, mut left) = (false, 0usize);
    let mut x = Vec::with_capacity((secs * sr as f64) as usize);
    for i in 0..(secs * sr as f64) as usize {
        if left == 0 {
            on = !on;
            left = (-(uni().max(1e-6)).ln() * 0.06 * sr as f64) as usize + 80;
        }
        left -= 1;
        // Box-Muller noise, sigma 0.1
        let n = 0.1 * (-2.0 * uni().max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * uni()).cos();
        let t = if on { a * (2.0 * std::f64::consts::PI * 700.0 * i as f64 / sr as f64).sin() } else { 0.0 };
        x.push((n + t) as f32);
    }
    Pcm { sr, samples: x }
}

#[test]
fn random_telegraph_is_not_morse() {
    for seed in 1..=4 {
        let p = random_telegraph(seed, 40.0);
        let r = decode_pcm(&p, &DecoderConfig::default());
        assert!(r.text.is_empty(), "seed {seed}: {:?}", r.text);
    }
}
