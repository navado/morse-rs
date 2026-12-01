//! M12 neural S2 experiment: a small dilated 1-D CNN that reads per-frame
//! P(key down) from the baseband, as an alternative source of the soft
//! evidence the lattice takes (`DecoderConfig::neural`).
//!
//! Frames are 4 baseband samples (4 ms at the 1 kHz baseband rate). Inputs
//! per frame: the log magnitude of the coherent average over 1, 3 and 9
//! frames (4, 12, 36 ms), each over its running noise level (Rayleigh
//! sigma from the 20th percentile over 6 s), and the 12 ms magnitude over
//! its running mark level (85th percentile over 2 s), clipped. The net: a
//! 5-tap convolution to `NN_CH` channels, then residual 3-tap convolutions
//! dilated 2, 4, 8, 16, 32 (ReLU), and a 1x1 output: a logit per frame.
//! The receptive field is 129 frames (0.52 s), centred.
//!
//! Weights are trained only on morse-synth output by
//! `morse-eval/src/bin/train-neural.rs` and committed as
//! `assets/neural-pkd.bin` (`MNN1`, little-endian f32).

use crate::frontend::Baseband;
use crate::detector::KeyEvent;
use rustfft::num_complex::Complex;

/// Baseband samples per frame.
pub const NN_FRAME: usize = 4;
/// Inputs per frame.
pub const NN_IN: usize = 4;
/// Channels of the hidden layers.
pub const NN_CH: usize = 16;
/// Taps of the first layer.
pub const NN_K0: usize = 5;
/// Dilations of the residual 3-tap layers.
pub const NN_DIL: [usize; 5] = [2, 4, 8, 16, 32];
/// Number of parameters.
pub const NN_PARAMS: usize = NN_CH * NN_IN * NN_K0 + NN_CH + NN_DIL.len() * (NN_CH * NN_CH * 3 + NN_CH) + NN_CH + 1;

const MAGIC: &[u8; 4] = b"MNN1";

/// Weights of the net. `w0[o][k][i]`, `layers[l].0[o][k][i]`, flat.
#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    pub w0: Vec<f32>,
    pub b0: Vec<f32>,
    pub layers: Vec<(Vec<f32>, Vec<f32>)>,
    pub wo: Vec<f32>,
    pub bo: f32,
}

/// Activations of one forward pass, time-major (`[t * NN_CH + c]`):
/// `h[0]` after the first layer, `h[l + 1]` after residual layer `l`.
#[derive(Debug, Clone)]
pub struct Acts {
    pub h: Vec<Vec<f32>>,
    pub logit: Vec<f32>,
}

/// `y[t][o] = b[o] + sum_k sum_i w[o][k][i] x[t + (k - K/2) d][i]`, zero
/// padded; `x` has `cin` values per frame.
pub fn conv(x: &[f32], cin: usize, w: &[f32], b: &[f32], cout: usize, k: usize, d: usize) -> Vec<f32> {
    let n = x.len() / cin;
    let mut y = vec![0.0f32; n * cout];
    let half = (k / 2) as isize;
    for t in 0..n {
        let yt = &mut y[t * cout..(t + 1) * cout];
        yt.copy_from_slice(b);
        for kk in 0..k {
            let s = t as isize + (kk as isize - half) * d as isize;
            if s < 0 || s >= n as isize {
                continue;
            }
            let xs = &x[s as usize * cin..(s as usize + 1) * cin];
            for (o, yo) in yt.iter_mut().enumerate() {
                let wk = &w[(o * k + kk) * cin..(o * k + kk + 1) * cin];
                *yo += wk.iter().zip(xs).map(|(a, b)| a * b).sum::<f32>();
            }
        }
    }
    y
}

impl Net {
    /// Zero weights (for training to fill).
    pub fn zeros() -> Self {
        Self {
            w0: vec![0.0; NN_CH * NN_K0 * NN_IN],
            b0: vec![0.0; NN_CH],
            layers: NN_DIL.iter().map(|_| (vec![0.0; NN_CH * 3 * NN_CH], vec![0.0; NN_CH])).collect(),
            wo: vec![0.0; NN_CH],
            bo: 0.0,
        }
    }

    /// All parameters in file order.
    pub fn params(&self) -> Vec<f32> {
        let mut v = Vec::with_capacity(NN_PARAMS);
        v.extend(&self.w0);
        v.extend(&self.b0);
        for (w, b) in &self.layers {
            v.extend(w);
            v.extend(b);
        }
        v.extend(&self.wo);
        v.push(self.bo);
        v
    }

    /// Inverse of `params`.
    pub fn from_params(p: &[f32]) -> Option<Self> {
        if p.len() != NN_PARAMS {
            return None;
        }
        let mut net = Self::zeros();
        let mut it = p.iter().copied();
        let mut fill = |v: &mut Vec<f32>| v.iter_mut().for_each(|x| *x = it.next().unwrap_or(0.0));
        fill(&mut net.w0);
        fill(&mut net.b0);
        for (w, b) in &mut net.layers {
            fill(w);
            fill(b);
        }
        fill(&mut net.wo);
        net.bo = p[NN_PARAMS - 1];
        Some(net)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let p = self.params();
        let mut out = Vec::with_capacity(8 + 4 * p.len());
        out.extend(MAGIC);
        out.extend((p.len() as u32).to_le_bytes());
        for x in p {
            out.extend(x.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 8 || &b[..4] != MAGIC {
            return None;
        }
        let n = u32::from_le_bytes(b[4..8].try_into().ok()?) as usize;
        if b.len() != 8 + 4 * n {
            return None;
        }
        let p: Vec<f32> = b[8..].as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        Self::from_params(&p)
    }

    /// The committed weights.
    pub fn builtin() -> &'static Net {
        static NET: std::sync::OnceLock<Net> = std::sync::OnceLock::new();
        NET.get_or_init(|| Net::from_bytes(include_bytes!("../assets/neural-pkd.bin")).unwrap_or_else(Net::zeros))
    }

    /// Forward pass over `x` (`NN_IN` features per frame).
    pub fn forward(&self, x: &[f32]) -> Acts {
        let mut h = vec![];
        let mut a = conv(x, NN_IN, &self.w0, &self.b0, NN_CH, NN_K0, 1);
        a.iter_mut().for_each(|v| *v = v.max(0.0));
        h.push(a);
        for ((w, b), &d) in self.layers.iter().zip(&NN_DIL) {
            let prev = h.last().expect("first layer");
            let mut y = conv(prev, NN_CH, w, b, NN_CH, 3, d);
            for (yv, pv) in y.iter_mut().zip(prev) {
                *yv = pv + yv.max(0.0);
            }
            h.push(y);
        }
        let last = h.last().expect("layers");
        let logit = last.as_chunks::<NN_CH>().0.iter().map(|c| self.bo + c.iter().zip(&self.wo).map(|(a, b)| a * b).sum::<f32>()).collect();
        Acts { h, logit }
    }
}

/// Running quantile `q` of `v` over +-`half` values, evaluated every
/// `stride` values and interpolated linearly.
fn running_quantile(v: &[f32], half: usize, stride: usize, q: f64) -> Vec<f32> {
    let n = v.len();
    if n == 0 {
        return vec![];
    }
    let mut tmp = Vec::with_capacity(2 * half + 1);
    let at = |i: usize, tmp: &mut Vec<f32>| {
        tmp.clear();
        tmp.extend_from_slice(&v[i.saturating_sub(half)..(i + half + 1).min(n)]);
        let k = ((tmp.len() - 1) as f64 * q).round() as usize;
        *tmp.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1
    };
    let mut out = vec![0.0f32; n];
    let mut prev = (0usize, at(0, &mut tmp));
    out[0] = prev.1;
    let mut i = 0;
    while i < n - 1 {
        let j = (i + stride).min(n - 1);
        let y = at(j, &mut tmp);
        for (k, o) in out.iter_mut().enumerate().take(j + 1).skip(prev.0 + 1) {
            let f = (k - prev.0) as f32 / (j - prev.0) as f32;
            *o = prev.1 + (y - prev.1) * f;
        }
        prev = (j, y);
        i = j;
    }
    out
}

/// Input features of `bb`, `NN_IN` per frame of `NN_FRAME` samples.
pub fn features(bb: &Baseband) -> Vec<f32> {
    let nf = bb.values.len() / NN_FRAME;
    if nf == 0 {
        return vec![];
    }
    let c: Vec<Complex<f32>> = bb.values.as_chunks::<NN_FRAME>().0.iter().map(|s| s.iter().sum::<Complex<f32>>() / NN_FRAME as f32).collect();
    // magnitudes of centred coherent averages over 1, 3 and 9 frames
    let mag = |w: usize| -> Vec<f32> {
        let h = w / 2;
        let mut pre = vec![Complex::new(0.0f32, 0.0); nf + 1];
        for i in 0..nf {
            pre[i + 1] = pre[i] + c[i];
        }
        (0..nf)
            .map(|i| {
                let (a, b) = (i.saturating_sub(h), (i + h + 1).min(nf));
                ((pre[b] - pre[a]) / (b - a) as f32).norm()
            })
            .collect()
    };
    let rate = bb.rate_hz / NN_FRAME as f64;
    let noise_half = (3.0 * rate) as usize;
    let mark_half = (1.0 * rate) as usize;
    let stride = (0.1 * rate).max(1.0) as usize;
    let scales = [mag(1), mag(3), mag(9)];
    let mut out = vec![0.0f32; nf * NN_IN];
    for (k, m) in scales.iter().enumerate() {
        let sigma = running_quantile(m, noise_half, stride, 0.2);
        for i in 0..nf {
            let s = (sigma[i] / 0.668).max(1e-9);
            out[i * NN_IN + k] = (m[i] / s).max(0.05).ln().min(6.0);
        }
    }
    let mark = running_quantile(&scales[1], mark_half, stride, 0.85);
    for i in 0..nf {
        out[i * NN_IN + 3] = (scales[1][i] / mark[i].max(1e-9)).min(2.0);
    }
    out
}

/// Per-frame logit of P(key down) for `bb` from the built-in net.
pub fn frame_logits(bb: &Baseband) -> Vec<f32> {
    Net::builtin().forward(&features(bb)).logit
}

/// Per-sample (baseband rate) log-likelihood ratio key down vs up: the
/// frame logits, repeated over each frame's samples (the tail beyond the
/// last whole frame takes the last frame's value).
pub fn sample_llr(bb: &Baseband) -> Vec<f32> {
    let z = frame_logits(bb);
    let n = bb.values.len();
    (0..n).map(|i| z.get(i / NN_FRAME).or(z.last()).copied().unwrap_or(0.0)).collect()
}

/// Per-event evidence (nats, > 0: key down) from per-sample LLRs starting
/// at stream time `t0_s`: each sample's value clipped to +-8, summed over
/// the event and divided by `corr` (samples per independent value).
/// Events longer than `max_dur_s` get NaN, as in `event_evidence`.
pub fn neural_evidence(events: &[KeyEvent], llr: &[f32], rate_hz: f64, t0_s: f64, corr: f32, max_dur_s: f64) -> Vec<f32> {
    let n = llr.len();
    events
        .iter()
        .map(|e| {
            if e.dur_s > max_dur_s {
                return f32::NAN;
            }
            let i0 = (((e.start_s - t0_s) * rate_hz).round().max(0.0) as usize).min(n);
            let i1 = (((e.start_s + e.dur_s - t0_s) * rate_hz).round().max(0.0) as usize).min(n);
            llr[i0..i1].iter().map(|v| v.clamp(-8.0, 8.0)).sum::<f32>() / corr
        })
        .collect()
}

/// Key events from per-sample LLRs: down where the LLR is above 0, with
/// `hyst` nats of hysteresis. Same contract as `detect`.
pub fn neural_events(llr: &[f32], rate_hz: f64, hyst: f32) -> Vec<KeyEvent> {
    let n = llr.len();
    if n == 0 {
        return vec![];
    }
    let dt = 1.0 / rate_hz;
    let mut out = vec![];
    let mut state = llr[0] > 0.0;
    let mut run = 0usize;
    for (i, &v) in llr.iter().enumerate().skip(1) {
        let next = if state { v > -hyst } else { v > hyst };
        if next != state {
            out.push(KeyEvent { on: state, start_s: run as f64 * dt, dur_s: (i - run) as f64 * dt });
            state = next;
            run = i;
        }
    }
    out.push(KeyEvent { on: state, start_s: run as f64 * dt, dur_s: (n - run) as f64 * dt });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_roundtrip_through_bytes() {
        let mut net = Net::zeros();
        net.w0[3] = 1.5;
        net.layers[2].1[4] = -2.0;
        net.bo = 0.25;
        let b = net.to_bytes();
        assert_eq!(b.len(), 8 + 4 * NN_PARAMS);
        assert_eq!(Net::from_bytes(&b), Some(net));
        assert!(Net::from_bytes(&b[..b.len() - 4]).is_none());
    }

    #[test]
    fn conv_is_centred_and_zero_padded() {
        // one channel, 3 taps, dilation 2: y[t] = x[t-2] + 2 x[t] + 3 x[t+2]
        let x = [1.0, 0.0, 0.0, 0.0, 0.0];
        let y = conv(&x, 1, &[1.0, 2.0, 3.0], &[0.0], 1, 3, 2);
        assert_eq!(y, vec![2.0, 0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn running_quantile_of_a_constant_is_the_constant() {
        let v = vec![3.0f32; 100];
        assert!(running_quantile(&v, 10, 7, 0.2).iter().all(|&x| x == 3.0));
    }

    #[test]
    fn events_cover_the_input() {
        let llr = [-1.0, 2.0, 2.0, 0.1, -2.0, -2.0];
        let ev = neural_events(&llr, 1000.0, 0.5);
        assert_eq!(ev.iter().map(|e| e.on).collect::<Vec<_>>(), vec![false, true, false]);
        assert!((ev.iter().map(|e| e.dur_s).sum::<f64>() - 0.006).abs() < 1e-9);
    }
}
