//! Signal buffers of the live session: the sample ring, a streaming
//! resampler to the session rate, the tone synthesiser that turns a light's
//! brightness trace into audio for the stream decoder, and the light's levels.

use std::collections::VecDeque;

/// Rolling window of samples; `start` is the stream index of the oldest.
#[derive(Debug, Clone)]
pub(crate) struct SampleRing {
    buf: VecDeque<f32>,
    start: u64,
    cap: usize,
}

impl SampleRing {
    pub fn new(cap: usize) -> Self {
        Self { buf: VecDeque::with_capacity(cap + 1), start: 0, cap: cap.max(1) }
    }

    pub fn push(&mut self, x: &[f32]) {
        self.buf.extend(x.iter().copied());
        if self.buf.len() > self.cap {
            let d = self.buf.len() - self.cap;
            self.buf.drain(..d);
            self.start += d as u64;
        }
    }

    /// Drop everything; the next sample has stream index `next`.
    pub fn restart_at(&mut self, next: u64) {
        self.buf.clear();
        self.start = next;
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Stream index of the oldest sample and a copy of the window.
    pub fn snapshot(&self) -> (u64, Vec<f32>) {
        (self.start, self.buf.iter().copied().collect())
    }
}

/// Streaming resampler to the session rate: two one-pole low-passes (when
/// down-sampling) and linear interpolation. Morse tones sit far below the
/// new Nyquist frequency, so this is plenty.
#[derive(Debug, Clone)]
pub(crate) struct Resampler {
    pub in_sr: u32,
    ratio: f64,
    t: f64,
    prev: Option<f32>,
    lp: [f32; 2],
    alpha: f32,
}

impl Resampler {
    pub fn new(in_sr: u32, out_sr: u32) -> Self {
        let ratio = in_sr.max(1) as f64 / out_sr.max(1) as f64;
        // cut-off at 0.4 of the output rate
        let fc = 0.4 * out_sr as f64;
        let alpha = if ratio > 1.0 { (1.0 - (-2.0 * std::f64::consts::PI * fc / in_sr as f64).exp()) as f32 } else { 1.0 };
        Self { in_sr, ratio, t: 0.0, prev: None, lp: [0.0; 2], alpha }
    }

    pub fn passthrough(&self) -> bool {
        (self.ratio - 1.0).abs() < 1e-12
    }

    /// Forget the signal (after a dropout).
    pub fn reset(&mut self) {
        self.t = 0.0;
        self.prev = None;
        self.lp = [0.0; 2];
    }

    pub fn process(&mut self, x: &[f32]) -> Vec<f32> {
        if self.passthrough() {
            return x.to_vec();
        }
        let mut out = Vec::with_capacity((x.len() as f64 / self.ratio) as usize + 2);
        for &s in x {
            let mut v = s;
            if self.alpha < 1.0 {
                self.lp[0] += self.alpha * (v - self.lp[0]);
                self.lp[1] += self.alpha * (self.lp[0] - self.lp[1]);
                v = self.lp[1];
            }
            let Some(p) = self.prev else {
                self.prev = Some(v);
                out.push(v);
                self.t = self.ratio;
                continue;
            };
            // output positions in (prev, v], measured from prev
            while self.t <= 1.0 {
                out.push(p + (v - p) * self.t as f32);
                self.t += self.ratio;
            }
            self.t -= 1.0;
            self.prev = Some(v);
        }
        out
    }
}

/// Two brightness levels of a light and the noise around them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Levels {
    pub lo: f32,
    pub hi: f32,
    pub noise: f32,
}

/// Smallest level span that counts as keying, grey levels.
const MIN_SPAN: f32 = 2.0;
/// The span must also be this many times the noise.
const GATE: f32 = 6.0;
/// Dead band at both ends of the normalised level.
const DEAD: f32 = 0.15;

impl Levels {
    /// Two-means split of the samples, the median of each cluster, and the
    /// noise from the 30th percentile of the distances to the own level (the
    /// frames caught mid-switch are a minority), as `tools/light/camera.html`.
    pub fn of(samples: &[f32]) -> Option<Levels> {
        if samples.len() < 4 {
            return None;
        }
        let mut w = samples.to_vec();
        w.sort_by(|a, b| a.total_cmp(b));
        let n = w.len();
        let mut m = 0.5 * (w[0] + w[n - 1]);
        let mut k = 0;
        for _ in 0..8 {
            let k2 = w.partition_point(|&v| v < m);
            if k2 == 0 || k2 == n {
                k = k2;
                break;
            }
            let lo: f32 = w[..k2].iter().sum::<f32>() / k2 as f32;
            let hi: f32 = w[k2..].iter().sum::<f32>() / (n - k2) as f32;
            let m2 = 0.5 * (lo + hi);
            k = k2;
            if m2 == m {
                break;
            }
            m = m2;
        }
        if k == 0 || k == n {
            return Some(Levels { lo: w[0], hi: w[n - 1], noise: f32::INFINITY });
        }
        let (lo, hi) = (w[k / 2], w[k + (n - k) / 2]);
        let mut r: Vec<f32> = w.iter().enumerate().map(|(i, &v)| if i < k { (v - lo).abs() } else { (v - hi).abs() }).collect();
        r.sort_by(|a, b| a.total_cmp(b));
        Some(Levels { lo, hi, noise: r[((n - 1) as f32 * 0.3).round() as usize] / 0.385 })
    }

    /// The levels stand clearly apart from the noise.
    pub fn keyed(&self) -> bool {
        self.hi - self.lo >= MIN_SPAN.max(GATE * self.noise)
    }

    /// Key-down amplitude 0..1 of brightness `b` (`dark`: the light is lit
    /// while the key is up), with a dead band at both ends so the dark
    /// level gives exact silence.
    pub fn amp(&self, b: f32, dark: bool) -> f32 {
        if !self.keyed() {
            return 0.0;
        }
        let mut a = ((b - self.lo) / (self.hi - self.lo)).clamp(0.0, 1.0);
        if dark {
            a = 1.0 - a;
        }
        if a <= DEAD {
            0.0
        } else if a >= 1.0 - DEAD {
            1.0
        } else {
            (a - DEAD) / (1.0 - 2.0 * DEAD)
        }
    }
}

/// A tiny noise floor (about -54 dB of a full-scale tone): exact digital
/// silence gives the detector a zero floor, and a perfectly silent input
/// reads its rounding noise as keying. Xorshift, deterministic.
pub(crate) fn dither(rng: &mut u64) -> f32 {
    *rng ^= *rng << 13;
    *rng ^= *rng >> 7;
    *rng ^= *rng << 17;
    ((*rng >> 40) as f32 / (1u64 << 24) as f32 * 2.0 - 1.0) * 1e-3
}

/// Keyed tone from a sampled amplitude, on the shared clock: sample `k`
/// sits at `origin + k / sr`. The amplitude is interpolated linearly between
/// frame times, so a partly exposed frame moves an edge by part of a frame.
#[derive(Debug, Clone)]
pub(crate) struct ToneSynth {
    pub origin: f64,
    pub next: u64,
    sr: u32,
    freq: f32,
    last: Option<(f64, f32)>,
    phase: f64,
    rng: u64,
    /// A gap longer than this is filled with silence up to this length;
    /// the rest moves the origin.
    max_fill_s: f64,
}

/// Frames further apart than this are a stall: the tone is silent between.
const STALL_S: f64 = 0.5;

impl ToneSynth {
    pub fn new(origin: f64, sr: u32, freq: f32, max_fill_s: f64) -> Self {
        Self { origin, next: 0, sr, freq, last: None, phase: 0.0, rng: 0x9E37_79B9_7F4A_7C15, max_fill_s }
    }

    fn noise(&mut self) -> f32 {
        dither(&mut self.rng)
    }

    /// Amplitude `a` at time `t`; returns the samples up to `t` and the gap
    /// (seconds) when the frames stalled.
    pub fn push(&mut self, t: f64, a: f32) -> (Vec<f32>, Option<f64>) {
        let Some((lt, la)) = self.last else {
            self.last = Some((t, a));
            return (vec![], None);
        };
        if t <= lt {
            return (vec![], None);
        }
        let mut gap = None;
        let (mut lt, mut la) = (lt, la);
        if t - lt > STALL_S {
            gap = Some(t - lt);
            let fill_end = t - (t - lt).min(self.max_fill_s);
            if fill_end > lt {
                // re-anchor: the clock jumps over the part that is not filled
                self.origin += fill_end - lt;
            }
            lt = t - STALL_S.min(t - lt);
            la = 0.0;
        }
        let sr = self.sr as f64;
        let end = ((t - self.origin) * sr).floor().max(0.0) as u64;
        let n = end.saturating_sub(self.next) as usize;
        let mut x = Vec::with_capacity(n);
        let w = 2.0 * std::f64::consts::PI * self.freq as f64 / sr;
        let dt = t - lt;
        for i in 0..n {
            let ts = self.origin + (self.next + i as u64) as f64 / sr;
            let f = ((ts - lt) / dt).clamp(0.0, 1.0) as f32;
            let amp = if ts < lt { 0.0 } else { la + (a - la) * f };
            let v = 0.5 * amp * self.phase.sin() as f32 + self.noise();
            x.push(v);
            self.phase = (self.phase + w) % (2.0 * std::f64::consts::PI);
        }
        self.next = end.max(self.next);
        self.last = Some((t, a));
        (x, gap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_the_newest_samples() {
        let mut r = SampleRing::new(10);
        r.push(&(0..25).map(|i| i as f32).collect::<Vec<_>>());
        let (s, v) = r.snapshot();
        assert_eq!(s, 15);
        assert_eq!(v, (15..25).map(|i| i as f32).collect::<Vec<_>>());
        r.restart_at(40);
        assert_eq!(r.snapshot(), (40, vec![]));
    }

    #[test]
    fn resampler_keeps_rate_and_tone() {
        let mut r = Resampler::new(48_000, 8000);
        let x: Vec<f32> = (0..48_000).map(|i| (2.0 * std::f32::consts::PI * 700.0 * i as f32 / 48_000.0).sin()).collect();
        let mut y = vec![];
        for c in x.chunks(441) {
            y.extend(r.process(c));
        }
        assert!((y.len() as i64 - 8000).abs() <= 2, "{}", y.len());
        let peak = y[1000..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.9 && peak < 1.05, "{peak}");
        let mut r = Resampler::new(44_100, 8000);
        let n: usize = (0..100).map(|_| r.process(&[0.0; 441]).len()).sum();
        assert!((n as i64 - 8000).abs() <= 2, "{n}");
    }

    #[test]
    fn levels_gate_keying() {
        let mut v: Vec<f32> = (0..100).map(|i| if i % 3 == 0 { 200.0 } else { 40.0 }).collect();
        let lv = Levels::of(&v).unwrap();
        assert!(lv.keyed() && (lv.lo - 40.0).abs() < 1e-3 && (lv.hi - 200.0).abs() < 1e-3);
        assert_eq!(lv.amp(200.0, false), 1.0);
        assert_eq!(lv.amp(40.0, false), 0.0);
        assert_eq!(lv.amp(40.0, true), 1.0);
        v.iter_mut().for_each(|x| *x = 100.0);
        assert!(!Levels::of(&v).unwrap().keyed());
    }

    #[test]
    fn synth_bridges_stalls_and_keeps_the_clock() {
        let mut s = ToneSynth::new(10.0, 8000, 700.0, 12.0);
        let mut n = 0;
        for k in 0..=30 {
            n += s.push(10.0 + k as f64 / 30.0, 1.0).0.len();
        }
        assert!((n as i64 - 8000).abs() <= 1);
        // a 2 s stall is filled with silence, clock unchanged
        let (x, gap) = s.push(13.0, 1.0);
        assert!(gap.is_some_and(|g| (g - 2.0).abs() < 1e-9));
        assert_eq!(x.len(), 16_000);
        assert!(x[..11_000].iter().all(|v| v.abs() < 2e-3));
        // a 100 s stall moves the origin
        let (x, _) = s.push(113.0, 1.0);
        assert_eq!(x.len(), 12 * 8000);
        assert!((s.origin - 98.0).abs() < 1e-9);
    }
}
