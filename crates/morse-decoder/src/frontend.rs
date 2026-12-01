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

    /// FFT bins searched for a carrier (`MIN_CARRIER_HZ` to 0.45 sr);
    /// `None` before the first frame or when the sample rate leaves no band.
    fn band(&self) -> Option<(usize, usize)> {
        if self.frames == 0 {
            return None;
        }
        let bin_hz = self.sr as f64 / self.n as f64;
        let lo = ((MIN_CARRIER_HZ as f64 / bin_hz).ceil() as usize).max(1);
        let hi = ((0.45 * self.sr as f64 / bin_hz) as usize).min(self.n / 2 - 2);
        (lo <= hi).then_some((lo, hi))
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
                    // a NaN or infinite sample would poison the average for good
                    *b = Complex::new(if x.is_finite() { x as f64 * w } else { 0.0 }, 0.0);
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
        let Some((lo, hi)) = self.band() else { return vec![] };
        let (n, acc) = (self.n, &self.acc);
        let bin_hz = self.sr as f64 / n as f64;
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
            .filter(|&k| !self.edge_leak(k, lo, hi))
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

    /// A bin at the edge of the searched band that rises towards the bin
    /// outside it: leakage of a carrier beyond the band (e.g. 3.7 kHz at
    /// 8 kHz), not a carrier in it.
    fn edge_leak(&self, k: usize, lo: usize, hi: usize) -> bool {
        (k == lo && self.acc[k - 1] > self.acc[k]) || (k == hi && self.acc[k + 1] > self.acc[k])
    }

    /// Level of the average spectrum at `freq_hz` (nearest bin) over the
    /// median, dB; `None` before the first frame.
    pub fn level_db_at(&self, freq_hz: f32) -> Option<f32> {
        let (lo, hi) = self.band()?;
        let (n, acc) = (self.n, &self.acc);
        let bin_hz = self.sr as f64 / n as f64;
        let mut sorted = acc[lo..=hi].to_vec();
        let m = sorted.len() / 2;
        let floor = *sorted.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
        let k = ((freq_hz as f64 / bin_hz).round() as usize).clamp(1, n / 2 - 2);
        let p = acc[k - 1].max(acc[k]).max(acc[k + 1]);
        (floor > 0.0).then(|| (10.0 * (p / floor).log10()) as f32)
    }

    /// Frames folded in so far.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// Strongest component so far; `None` before the first full frame.
    pub fn current(&self, min_peak_db: f32) -> Option<Carrier> {
        let (lo, hi) = self.band()?;
        let (n, acc) = (self.n, &self.acc);
        let bin_hz = self.sr as f64 / n as f64;
        let band = &acc[lo..=hi];
        let mut sorted = band.to_vec();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let floor = sorted[sorted.len() / 2];
        let (k_rel, &peak) = band.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let k = lo + k_rel;
        if self.edge_leak(k, lo, hi) {
            // the strongest component is a carrier outside the band (3.7 kHz
            // at 8 kHz), seen through its skirt: what is left in the band is
            // its leakage and distortion products, not a station
            return Some(Carrier { freq_hz: (k as f64 * bin_hz) as f32, peak_db: 0.0, threshold_db: min_peak_db.max(noise_peak_db(self.frames as f64, band.len())) });
        }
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

/// Peaks of the long-term spectrum examined for keying.
pub const KEYED_CANDIDATES: usize = 4;
/// Below this keying depth (`keying_depth`) a carrier is steady: hum, a
/// birdie, an unkeyed carrier. Keyed CW at 0 dB SNR reaches about 3.
pub const STEADY_DEPTH: f32 = 2.0;

/// Keying depth of the carrier at `freq_hz`: the 95th over the 10th
/// percentile of its 20 ms envelope (a steady carrier well above the noise:
/// 1.1-1.5; keying: the mark-to-gap ratio once marks fill 5 % of the
/// time). At most the last 60 s are read.
pub fn keying_depth(samples: &[f32], sr: u32, freq_hz: f32) -> f32 {
    let from = samples.len().saturating_sub(60 * sr as usize);
    let mut values = Vec::with_capacity((samples.len() - from) / block_len(sr) + 1);
    Mixer::new(sr, freq_hz).push(&samples[from..], &mut values);
    let mut env = envelope_bb_k(&Baseband { rate_hz: Mixer::rate_hz(sr), start_s: 0.0, values }, 0.02, 2).values;
    if env.len() < 20 {
        return f32::INFINITY;
    }
    let k = |p: f64| ((env.len() - 1) as f64 * p).round() as usize;
    let (k10, k90) = (k(0.1), k(0.95));
    let p90 = *env.select_nth_unstable_by(k90, |a, b| a.total_cmp(b)).1;
    let p10 = *env[..k90].select_nth_unstable_by(k10, |a, b| a.total_cmp(b)).1;
    if p10 <= 0.0 {
        return if p90 > 0.0 { f32::INFINITY } else { 0.0 };
    }
    p90 / p10
}

/// The carrier to decode in `cs`: the strongest of its first
/// `KEYED_CANDIDATES` peaks that is keyed (`keying_depth` at least
/// `STEADY_DEPTH` on `samples`), so a stronger steady tone (hum harmonic,
/// birdie) does not win; the strongest peak when none is keyed, as before.
pub fn pick_carrier(cs: &CarrierSearch, samples: &[f32], sr: u32, min_peak_db: f32) -> Option<Carrier> {
    let best = cs.current(min_peak_db)?;
    if !best.present() {
        return Some(best);
    }
    let peaks = cs.peaks(min_peak_db, crate::channels::MIN_CHANNEL_SPACING_HZ);
    if peaks.len() < 2 {
        return Some(best);
    }
    let keyed = peaks.iter().take(KEYED_CANDIDATES).find(|c| keying_depth(samples, sr, c.freq_hz) >= STEADY_DEPTH).copied();
    Some(keyed.unwrap_or(best))
}

/// `find_carrier_with`, preferring a keyed carrier (`pick_carrier`).
pub fn find_keyed_carrier(pcm: &Pcm, min_peak_db: f32) -> Option<Carrier> {
    let mut cs = CarrierSearch::new(pcm.sr, None);
    cs.push(&pcm.samples);
    pick_carrier(&cs, &pcm.samples, pcm.sr, min_peak_db)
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

    /// Retune to `freq_hz` from the next sample on (phase continuous).
    pub fn set_freq(&mut self, sr: u32, freq_hz: f32) {
        let w = 2.0 * PI * freq_hz as f64 / sr.max(1) as f64;
        self.rot = Complex::new(w.cos(), -w.sin());
    }

    pub fn push(&mut self, samples: &[f32], out: &mut Vec<Complex<f32>>) {
        for &x in samples {
            let x = if x.is_finite() { x } else { 0.0 };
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

/// Frequency of a carrier over time, as an offset from the frequency its
/// baseband was mixed at. Offsets are sampled every `hop_s` from `start_s`
/// (stream time of the first frame centre) and interpolated linearly.
#[derive(Debug, Clone, PartialEq)]
pub struct FreqTrack {
    pub start_s: f64,
    pub hop_s: f64,
    pub offset_hz: Vec<f32>,
    /// Share of frames where the carrier was seen (the rest are held).
    pub seen: f32,
}

impl FreqTrack {
    /// Offset at stream time `t`.
    pub fn at(&self, t: f64) -> f32 {
        let n = self.offset_hz.len();
        if n == 0 {
            return 0.0;
        }
        let x = ((t - self.start_s) / self.hop_s).max(0.0);
        let i = (x.floor() as usize).min(n - 1);
        if i + 1 >= n {
            return self.offset_hz[n - 1];
        }
        let f = (x - i as f64) as f32;
        self.offset_hz[i] * (1.0 - f) + self.offset_hz[i + 1] * f
    }

    /// Largest minus smallest offset, Hz.
    pub fn span_hz(&self) -> f32 {
        let (lo, hi) = self.offset_hz.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
        if lo.is_finite() {
            hi - lo
        } else {
            0.0
        }
    }
}

/// Track window (baseband samples, about 0.5 s) and hop.
const TRACK_WIN: usize = 512;
const TRACK_HOP: usize = 128;
/// FFT length of the track (zero padded: about 1 Hz per bin at 1 kHz).
const TRACK_FFT: usize = 1024;
/// Largest step of the track between frames, Hz (about 8 Hz/s at the hop).
const TRACK_STEP_HZ: f64 = 1.0;
/// Search half-width around the previous estimate, Hz.
const TRACK_SEARCH_HZ: f64 = 3.0;

/// Incremental frequency estimate of the carrier at offset 0 of `bb`.
///
/// Frames of 0.5 s (Hann, zero padded) every 0.128 s. The track starts at
/// the frame where the carrier is strongest within 2 Hz of the mixing
/// frequency and is followed forwards and backwards: in each frame the peak
/// within 3 Hz of the previous estimate is taken (parabolic interpolation)
/// if it stands 10 dB over the frame's median, its step limited to 1 Hz per
/// frame; otherwise the estimate is held. A neighbour 40 Hz or more away is
/// never inside the search window, so the track cannot jump to it. The track
/// is then smoothed over about 2 s. `None` when the baseband is shorter than
/// two frames or the carrier is never seen.
pub fn track_carrier(bb: &Baseband) -> Option<FreqTrack> {
    let n = bb.values.len();
    if n < TRACK_WIN + TRACK_HOP {
        return None;
    }
    let frames = (n - TRACK_WIN) / TRACK_HOP + 1;
    let bin_hz = bb.rate_hz / TRACK_FFT as f64;
    // offsets within +-250 Hz (wrapped bins)
    let reach = (250.0 / bin_hz).ceil() as isize;
    let fft = FftPlanner::<f64>::new().plan_fft_forward(TRACK_FFT);
    let win: Vec<f64> = (0..TRACK_WIN).map(|i| 0.5 - 0.5 * (2.0 * PI * i as f64 / TRACK_WIN as f64).cos()).collect();
    let mut buf = vec![Complex::new(0.0, 0.0); TRACK_FFT];
    // power[f][k + reach] for offsets k * bin_hz, plus the frame's median power
    let mut power: Vec<Vec<f64>> = Vec::with_capacity(frames);
    let mut floor: Vec<f64> = Vec::with_capacity(frames);
    for f in 0..frames {
        let s = &bb.values[f * TRACK_HOP..f * TRACK_HOP + TRACK_WIN];
        buf.iter_mut().for_each(|b| *b = Complex::new(0.0, 0.0));
        for ((b, v), w) in buf.iter_mut().zip(s).zip(&win) {
            *b = Complex::new(v.re as f64 * w, v.im as f64 * w);
        }
        fft.process(&mut buf);
        let p: Vec<f64> = (-reach..=reach).map(|k| buf[k.rem_euclid(TRACK_FFT as isize) as usize].norm_sqr()).collect();
        let mut all: Vec<f64> = buf.iter().map(|c| c.norm_sqr()).collect();
        let m = all.len() / 2;
        floor.push(*all.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1);
        power.push(p);
    }
    let r = reach as f64;
    let near = (2.0 / bin_hz).ceil() as usize;
    let anchor = (0..frames).max_by(|&a, &b| {
        let pa = (reach as usize - near..=reach as usize + near).map(|k| power[a][k]).fold(0.0, f64::max);
        let pb = (reach as usize - near..=reach as usize + near).map(|k| power[b][k]).fold(0.0, f64::max);
        pa.total_cmp(&pb)
    })?;
    let mut est = vec![f64::NAN; frames];
    let mut seen = vec![false; frames];
    // peak near `prev` (search half-width `reach_hz`), if it stands out
    let step = |f: usize, prev: f64, reach_hz: f64| -> Option<f64> {
        let p = &power[f];
        let c = prev / bin_hz + r;
        let lo = ((c - reach_hz / bin_hz).floor().max(1.0)) as usize;
        let hi = ((c + reach_hz / bin_hz).ceil().max(1.0) as usize).min(p.len() - 2);
        if lo > hi {
            return None;
        }
        let k = (lo..=hi).max_by(|&a, &b| p[a].total_cmp(&p[b]))?;
        // `<=`: in exact digital silence power and median are both 0
        if p[k] <= 10.0 * floor[f] || p[k] < p[k - 1] || p[k] < p[k + 1] {
            return None;
        }
        let (a, b, cc) = (p[k - 1].max(1e-30).ln(), p[k].max(1e-30).ln(), p[k + 1].max(1e-30).ln());
        let d = a - 2.0 * b + cc;
        let delta = if d.abs() > 1e-12 { (0.5 * (a - cc) / d).clamp(-0.5, 0.5) } else { 0.0 };
        Some((k as f64 + delta - r) * bin_hz)
    };
    let start = step(anchor, 0.0, TRACK_SEARCH_HZ)?;
    est[anchor] = start;
    seen[anchor] = true;
    // follow in one direction; through frames without the carrier (pauses)
    // the estimate moves on at the recent rate and the search widens
    let mut follow = |order: &mut dyn Iterator<Item = usize>| {
        let (mut prev, mut vel, mut unseen) = (start, 0.0f64, 0usize);
        for f in order {
            let guess = prev + vel * (unseen + 1) as f64;
            let reach = (TRACK_SEARCH_HZ + 0.5 * unseen as f64).min(3.0 * TRACK_SEARCH_HZ);
            match step(f, guess, reach) {
                Some(off) => {
                    let lim = TRACK_STEP_HZ * (unseen + 1) as f64;
                    let v = prev + (off - prev).clamp(-lim, lim);
                    let rate = (v - prev) / (unseen + 1) as f64;
                    vel = 0.9 * vel + 0.1 * rate;
                    prev = v;
                    unseen = 0;
                    seen[f] = true;
                    est[f] = v;
                }
                None => {
                    unseen += 1;
                    est[f] = prev + vel * unseen as f64;
                }
            }
        }
    };
    follow(&mut (anchor + 1..frames));
    follow(&mut (0..anchor).rev());
    // smooth over about 2 s (centred moving average)
    let half = 8usize;
    let sm: Vec<f32> = (0..frames)
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(frames));
            (est[a..b].iter().sum::<f64>() / (b - a) as f64) as f32
        })
        .collect();
    let hop_s = TRACK_HOP as f64 / bb.rate_hz;
    Some(FreqTrack { start_s: bb.start_s + 0.5 * TRACK_WIN as f64 / bb.rate_hz, hop_s, offset_hz: sm, seen: seen.iter().filter(|&&s| s).count() as f32 / frames as f32 })
}

/// The baseband mixed down once more by the track, so a drifting carrier
/// stays at offset 0.
pub fn retune(bb: &Baseband, track: &FreqTrack) -> Baseband {
    let dt = 1.0 / bb.rate_hz;
    let mut phase = 0.0f64;
    let values = bb
        .values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = bb.start_s + (i as f64 + 0.5) * dt;
            let rot = Complex::new(phase.cos(), -phase.sin());
            phase = (phase + 2.0 * PI * track.at(t) as f64 * dt) % (2.0 * PI);
            let c = Complex::new(v.re as f64, v.im as f64) * rot;
            Complex::new(c.re as f32, c.im as f32)
        })
        .collect();
    Baseband { rate_hz: bb.rate_hz, start_s: bb.start_s, values }
}

/// Tracks smaller than this are left alone: a steady carrier keeps its
/// fixed mix (the frame estimates wobble by a fraction of a hertz).
pub const MIN_DRIFT_HZ: f32 = 2.0;

/// A track seen in fewer frames than this is mostly extrapolated through
/// noise and is not followed.
pub const MIN_TRACK_SEEN: f32 = 0.25;

/// Baseband of the carrier at `freq_hz`, following its drift when the
/// track moves by at least `MIN_DRIFT_HZ` and was seen in at least
/// `MIN_TRACK_SEEN` of its frames. Returns the track when used.
pub fn baseband_tracked(pcm: &Pcm, freq_hz: f32) -> (Baseband, Option<FreqTrack>) {
    let bb = baseband(pcm, freq_hz);
    match track_carrier(&bb) {
        Some(t) if t.span_hz() >= MIN_DRIFT_HZ && t.seen >= MIN_TRACK_SEEN => (retune(&bb, &t), Some(t)),
        _ => (bb, None),
    }
}

/// Offset of the carrier from the mixing frequency over the last second of
/// a baseband (Hann, about 1 Hz bins, peak within 10 Hz of the mix), when
/// it stands 10 dB over the median of the spectrum. A stream re-centres its
/// mixer on it, so a drifting carrier stays inside the narrow filter.
pub fn carrier_offset(values: &[Complex<f32>], rate_hz: f64) -> Option<f32> {
    let n = TRACK_FFT;
    let len = (rate_hz as usize).min(n).min(values.len());
    if len < n / 2 {
        return None;
    }
    let s = &values[values.len() - len..];
    let mut buf: Vec<Complex<f64>> = s
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / len as f64).cos();
            Complex::new(v.re as f64 * w, v.im as f64 * w)
        })
        .collect();
    buf.resize(n, Complex::new(0.0, 0.0));
    FftPlanner::<f64>::new().plan_fft_forward(n).process(&mut buf);
    let p: Vec<f64> = buf.iter().map(|c| c.norm_sqr()).collect();
    let mut sorted = p.clone();
    let m = sorted.len() / 2;
    let med = *sorted.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
    let bin_hz = rate_hz / n as f64;
    let reach = (10.0 / bin_hz).ceil() as isize;
    let at = |k: isize| p[k.rem_euclid(n as isize) as usize];
    let k = (-reach + 1..reach).max_by(|&a, &b| at(a).total_cmp(&at(b)))?;
    if at(k) <= 10.0 * med || at(k) < at(k - 1) || at(k) < at(k + 1) {
        return None;
    }
    let (a, b, c) = (at(k - 1).max(1e-30).ln(), at(k).max(1e-30).ln(), at(k + 1).max(1e-30).ln());
    let d = a - 2.0 * b + c;
    let delta = if d.abs() > 1e-12 { (0.5 * (a - c) / d).clamp(-0.5, 0.5) } else { 0.0 };
    Some(((k as f64 + delta) * bin_hz) as f32)
}
