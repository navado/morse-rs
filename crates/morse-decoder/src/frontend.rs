//! S1a: carrier search and keying envelope for audio.

use std::f64::consts::PI;

use std::sync::Arc;

use rustfft::{num_complex::Complex, Fft, FftPlanner};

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

/// Incremental long-term average spectrum. Frames of `fft_len(sr)` samples
/// with 50 % overlap are folded in as they fill, so chunking does not change
/// the result. With `forget_s` the average decays exponentially.
pub struct CarrierSearch {
    sr: u32,
    n: usize,
    fft: Arc<dyn Fft<f64>>,
    win: Vec<f64>,
    pending: Vec<f32>,
    acc: Vec<f64>,
    frames: usize,
    decay: Option<f64>,
}

impl CarrierSearch {
    pub fn new(sr: u32, forget_s: Option<f64>) -> Self {
        let n = fft_len(sr);
        let hop = (n / 2) as f64;
        Self {
            sr,
            n,
            fft: FftPlanner::<f64>::new().plan_fft_forward(n),
            win: (0..n).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()).collect(),
            pending: Vec::with_capacity(2 * n),
            acc: vec![0.0; n / 2],
            frames: 0,
            decay: forget_s.map(|t| (-hop / (sr.max(1) as f64 * t.max(1e-3))).exp()),
        }
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.acc.iter_mut().for_each(|a| *a = 0.0);
        self.frames = 0;
    }

    pub fn push(&mut self, samples: &[f32]) {
        let (n, hop) = (self.n, self.n / 2);
        let mut buf = vec![Complex::new(0.0, 0.0); n];
        let mut src = samples;
        while !src.is_empty() {
            let take = (n - self.pending.len()).min(src.len());
            self.pending.extend_from_slice(&src[..take]);
            src = &src[take..];
            if self.pending.len() == n {
                for ((b, &x), &w) in buf.iter_mut().zip(&self.pending).zip(&self.win) {
                    *b = Complex::new(x as f64 * w, 0.0);
                }
                self.fft.process(&mut buf);
                let d = self.decay.unwrap_or(1.0);
                for (a, b) in self.acc.iter_mut().zip(&buf[..n / 2]) {
                    *a = d * *a + b.norm_sqr();
                }
                self.frames += 1;
                self.pending.drain(..hop);
            }
        }
    }

    /// All local maxima of the average spectrum that stand above the noise
    /// threshold, strongest first, at least `min_spacing_hz` apart. A peak
    /// more than 30 dB below a stronger one within 200 Hz is treated as a
    /// keying sideband and dropped.
    pub fn peaks(&self, min_peak_db: f32, min_spacing_hz: f32) -> Vec<Carrier> {
        if self.frames == 0 {
            return vec![];
        }
        let (n, acc) = (self.n, &self.acc);
        let bin_hz = self.sr as f64 / n as f64;
        let lo = ((MIN_CARRIER_HZ as f64 / bin_hz).ceil() as usize).max(1);
        let hi = ((0.45 * self.sr as f64 / bin_hz) as usize).min(n / 2 - 2);
        let mut sorted = acc[lo..=hi].to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let floor = sorted[sorted.len() / 2];
        if floor <= 0.0 {
            return vec![];
        }
        let eff = match self.decay {
            Some(d) => (self.frames as f64).min((1.0 + d) / (1.0 - d)),
            None => self.frames as f64,
        };
        let threshold_db = min_peak_db.max(noise_peak_db(eff, hi - lo + 1));
        let half = ((min_spacing_hz as f64 / bin_hz).ceil() as usize).max(1);
        let mut cand: Vec<usize> = (lo..=hi)
            .filter(|&k| {
                let (a, b) = (k.saturating_sub(half).max(lo), (k + half).min(hi));
                (a..=b).all(|j| j == k || acc[j] < acc[k] || (acc[j] == acc[k] && j > k))
            })
            .filter(|&k| 10.0 * (acc[k] / floor).log10() >= threshold_db as f64)
            .collect();
        cand.sort_by(|&a, &b| acc[b].total_cmp(&acc[a]));
        let mut out: Vec<(usize, Carrier)> = Vec::new();
        for k in cand {
            let sideband = out.iter().any(|(j, _)| (*j as f64 - k as f64).abs() * bin_hz < 200.0 && acc[*j] > 1000.0 * acc[k]);
            if sideband {
                continue;
            }
            let (a, b, c) = (acc[k - 1].max(1e-30).ln(), acc[k].ln(), acc[k + 1].max(1e-30).ln());
            let denom = a - 2.0 * b + c;
            let delta = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
            out.push((k, Carrier { freq_hz: ((k as f64 + delta) * bin_hz) as f32, peak_db: (10.0 * (acc[k] / floor).log10()) as f32, threshold_db }));
        }
        out.into_iter().map(|(_, c)| c).collect()
    }

    /// Frames folded in so far.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Strongest component so far; `None` before the first full frame.
    pub fn current(&self, min_peak_db: f32) -> Option<Carrier> {
        if self.frames == 0 {
            return None;
        }
        let (n, acc) = (self.n, &self.acc);
        let bin_hz = self.sr as f64 / n as f64;
        let lo = ((MIN_CARRIER_HZ as f64 / bin_hz).ceil() as usize).max(1);
        let hi = ((0.45 * self.sr as f64 / bin_hz) as usize).min(n / 2 - 2);
        let band = &acc[lo..=hi];
        let mut sorted = band.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let floor = sorted[sorted.len() / 2];
        let (k_rel, &peak) = band.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let k = lo + k_rel;
        // noise-only peak: averaged periodogram bins have relative std ~ 1/sqrt(frames)
        let eff = match self.decay {
            Some(d) => (self.frames as f64).min((1.0 + d) / (1.0 - d)),
            None => self.frames as f64,
        };
        let threshold_db = min_peak_db.max(noise_peak_db(eff, band.len()));
        if floor <= 0.0 || peak <= 0.0 {
            return Some(Carrier { freq_hz: (k as f64 * bin_hz) as f32, peak_db: 0.0, threshold_db });
        }
        // parabolic interpolation on log power
        let (a, b, c) = (acc[k - 1].max(1e-30).ln(), peak.ln(), acc[k + 1].max(1e-30).ln());
        let denom = a - 2.0 * b + c;
        let delta = if denom.abs() > 1e-12 { (0.5 * (a - c) / denom).clamp(-0.5, 0.5) } else { 0.0 };
        Some(Carrier { freq_hz: ((k as f64 + delta) * bin_hz) as f32, peak_db: (10.0 * (peak / floor).log10()) as f32, threshold_db })
    }
}

/// Level (over the median) that the largest of `bins` noise-only bins, each
/// averaged over `frames` periodograms, exceeds with probability about 1e-4.
/// Uses the gamma tail bound P(X - 1 > sqrt(2x/k) + x/k) <= e^-x, k = frames.
fn noise_peak_db(frames: f64, bins: usize) -> f32 {
    let x = (bins.max(1) as f64).ln() + 1e4f64.ln();
    let k = frames.max(1.0);
    (10.0 * (1.0 + (2.0 * x / k).sqrt() + x / k).log10()) as f32
}

/// Strongest steady-frequency component of the long-term average spectrum.
/// Returns `None` if the input is shorter than one analysis window.
pub fn find_carrier(pcm: &Pcm) -> Option<Carrier> {
    find_carrier_with(pcm, 2.0)
}

pub fn find_carrier_with(pcm: &Pcm, min_peak_db: f32) -> Option<Carrier> {
    let mut cs = CarrierSearch::new(pcm.sr, None);
    cs.push(&pcm.samples);
    cs.current(min_peak_db)
}

/// Complex baseband: the input mixed down by the carrier and averaged over
/// blocks of `round(sr / 1000)` samples (about 1 kHz).
#[derive(Debug, Clone, PartialEq)]
pub struct Baseband {
    pub rate_hz: f64,
    /// Stream time of `values[0]`'s block start, seconds.
    pub start_s: f64,
    pub values: Vec<Complex<f32>>,
}

/// Streaming mix-down to `Baseband` blocks; output is independent of chunking.
#[derive(Debug, Clone)]
pub struct Mixer {
    step: usize,
    rot: Complex<f64>,
    osc: Complex<f64>,
    index: u64,
    acc: Complex<f64>,
    fill: usize,
}

impl Mixer {
    pub fn new(sr: u32, freq_hz: f32) -> Self {
        let w = 2.0 * PI * freq_hz as f64 / sr.max(1) as f64;
        Self { step: block_len(sr), rot: Complex::new(w.cos(), -w.sin()), osc: Complex::new(1.0, 0.0), index: 0, acc: Complex::new(0.0, 0.0), fill: 0 }
    }

    /// Output rate for this sample rate.
    pub fn rate_hz(sr: u32) -> f64 {
        sr as f64 / block_len(sr) as f64
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<Complex<f32>>) {
        for &x in samples {
            self.acc += self.osc * x as f64;
            self.osc *= self.rot;
            if self.index.is_multiple_of(1024) {
                self.osc /= self.osc.norm(); // keep the oscillator on the unit circle
            }
            self.index += 1;
            self.fill += 1;
            if self.fill == self.step {
                let m = self.acc / self.step as f64;
                out.push(Complex::new(m.re as f32, m.im as f32));
                self.acc = Complex::new(0.0, 0.0);
                self.fill = 0;
            }
        }
    }
}

fn block_len(sr: u32) -> usize {
    ((sr as f64 / ENVELOPE_RATE_HZ as f64).round() as usize).max(1)
}

pub fn baseband(pcm: &Pcm, freq_hz: f32) -> Baseband {
    let mut values = Vec::with_capacity(pcm.samples.len() / block_len(pcm.sr) + 1);
    Mixer::new(pcm.sr, freq_hz).push(&pcm.samples, &mut values);
    Baseband { rate_hz: Mixer::rate_hz(pcm.sr), start_s: 0.0, values }
}

/// Keying envelope sampled at ~1 kHz.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub rate_hz: f32,
    /// Estimated tone amplitude at each output sample.
    pub values: Vec<f32>,
}

/// Centred boxcar of `smooth_s` over the baseband, magnitude times two
/// (a tone of amplitude A mixes down to A/2).
pub fn envelope_bb(bb: &Baseband, smooth_s: f32) -> Envelope {
    envelope_bb_k(bb, smooth_s, 1)
}

/// Like `envelope_bb`, with `stages` cascaded boxcars on the complex
/// baseband before the magnitude. Each stage is `1/sqrt(stages)` as long, so
/// the time resolution stays about the same while the sidelobes fall from
/// -13 dB (one stage) to -26 dB (two) or -39 dB (three): a strong neighbour
/// 100-200 Hz away no longer leaks into the channel.
pub fn envelope_bb_k(bb: &Baseband, smooth_s: f32, stages: usize) -> Envelope {
    let stages = stages.max(1);
    let len = ((smooth_s as f64 * bb.rate_hz / (stages as f64).sqrt()).round() as usize).max(1);
    let mut cur: Vec<Complex<f64>> = bb.values.iter().map(|v| Complex::new(v.re as f64, v.im as f64)).collect();
    let n = cur.len();
    let half = len / 2;
    let mut pre = Vec::with_capacity(n + 1);
    for _ in 0..stages {
        pre.clear();
        let mut s = Complex::new(0.0f64, 0.0);
        pre.push(s);
        for v in &cur {
            s += v;
            pre.push(s);
        }
        for (i, out) in cur.iter_mut().enumerate() {
            let a = i.saturating_sub(half);
            let b = (i + len - half).min(n);
            *out = (pre[b] - pre[a]) / (b - a).max(1) as f64;
        }
    }
    Envelope { rate_hz: bb.rate_hz as f32, values: cur.iter().map(|c| (2.0 * c.norm()) as f32).collect() }
}

/// Mix the carrier to DC, average over a centred boxcar of `smooth_s`, take
/// the magnitude; sampled at about 1 kHz.
pub fn envelope(pcm: &Pcm, freq_hz: f32, smooth_s: f32) -> Envelope {
    envelope_bb(&baseband(pcm, freq_hz), smooth_s)
}
