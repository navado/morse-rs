//! S1a: carrier search and keying envelope for audio.

use std::f64::consts::PI;

use rustfft::{num_complex::Complex, FftPlanner};

use crate::types::Pcm;

pub const MIN_CARRIER_HZ: f32 = 150.0;
pub const ENVELOPE_RATE_HZ: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Carrier {
    pub freq_hz: f32,
    /// Peak of the long-term average spectrum over its median, dB.
    pub peak_db: f32,
    /// Peak level a noise-only input would rarely exceed for this many frames.
    pub threshold_db: f32,
}

impl Carrier {
    pub fn present(&self) -> bool {
        self.peak_db >= self.threshold_db
    }
}

fn fft_len(sr: u32) -> usize {
    ((sr as f64 * 0.064) as usize).next_power_of_two().max(256)
}

/// Strongest steady-frequency component of the long-term average spectrum.
/// Returns `None` if the input is shorter than one analysis window.
pub fn find_carrier(pcm: &Pcm) -> Option<Carrier> {
    find_carrier_with(pcm, 2.0)
}

pub fn find_carrier_with(pcm: &Pcm, min_peak_db: f32) -> Option<Carrier> {
    let n = fft_len(pcm.sr);
    if pcm.samples.len() < n {
        return None;
    }
    let hop = n / 2;
    let fft = FftPlanner::<f64>::new().plan_fft_forward(n);
    let win: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect();
    let mut acc = vec![0.0f64; n / 2];
    let mut buf = vec![Complex::new(0.0, 0.0); n];
    let mut frames = 0usize;
    let mut start = 0;
    while start + n <= pcm.samples.len() {
        for i in 0..n {
            buf[i] = Complex::new(pcm.samples[start + i] as f64 * win[i], 0.0);
        }
        fft.process(&mut buf);
        for (a, b) in acc.iter_mut().zip(&buf[..n / 2]) {
            *a += b.norm_sqr();
        }
        frames += 1;
        start += hop;
    }
    let bin_hz = pcm.sr as f64 / n as f64;
    let lo = ((MIN_CARRIER_HZ as f64 / bin_hz).ceil() as usize).max(1);
    let hi = ((0.45 * pcm.sr as f64 / bin_hz) as usize).min(n / 2 - 2);
    let band = &acc[lo..=hi];
    let mut sorted = band.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[sorted.len() / 2];
    let (k_rel, &peak) = band.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let k = lo + k_rel;
    // noise-only peak: averaged periodogram bins have relative std ~ 1/sqrt(frames)
    let threshold_db = min_peak_db.max((10.0 * (1.0 + 5.0 / (frames as f64).sqrt()).log10()) as f32);
    if floor <= 0.0 || peak <= 0.0 {
        return Some(Carrier { freq_hz: (k as f64 * bin_hz) as f32, peak_db: 0.0, threshold_db });
    }
    // parabolic interpolation on log power
    let (a, b, c) = (acc[k - 1].max(1e-30).ln(), peak.ln(), acc[k + 1].max(1e-30).ln());
    let denom = a - 2.0 * b + c;
    let delta = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
    Some(Carrier {
        freq_hz: ((k as f64 + delta) * bin_hz) as f32,
        peak_db: (10.0 * (peak / floor).log10()) as f32,
        threshold_db,
    })
}

/// Keying envelope sampled at ~1 kHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub rate_hz: f32,
    /// Estimated tone amplitude at each output sample.
    pub values: Vec<f32>,
}

/// Mix the carrier to DC, average over a centred boxcar of `smooth_s`, take
/// the magnitude, and decimate to about 1 kHz.
pub fn envelope(pcm: &Pcm, freq_hz: f32, smooth_s: f32) -> Envelope {
    let sr = pcm.sr as f64;
    let step = ((sr / ENVELOPE_RATE_HZ as f64).round() as usize).max(1);
    let len = ((smooth_s as f64 * sr).round() as usize).max(2);
    let w = 2.0 * PI * freq_hz as f64 / sr;
    // prefix sums of the mixed-down signal
    let mut pre = Vec::with_capacity(pcm.samples.len() + 1);
    pre.push(Complex::new(0.0f64, 0.0));
    let (mut re, mut im) = (0.0f64, 0.0f64);
    let rot = Complex::new(w.cos(), -w.sin());
    let mut osc = Complex::new(1.0f64, 0.0);
    for (i, &x) in pcm.samples.iter().enumerate() {
        re += x as f64 * osc.re;
        im += x as f64 * osc.im;
        pre.push(Complex::new(re, im));
        osc *= rot;
        if i % 1024 == 0 {
            osc /= osc.norm(); // keep the oscillator on the unit circle
        }
    }
    let n = pcm.samples.len();
    let half = len / 2;
    let values = (0..n)
        .step_by(step)
        .map(|i| {
            let a = i.saturating_sub(half);
            let b = (i + len - half).min(n);
            let s = pre[b] - pre[a];
            (2.0 * s.norm() / (b - a).max(1) as f64) as f32
        })
        .collect();
    Envelope { rate_hz: (sr / step as f64) as f32, values }
}
