//! S1k: keyboard / straight-key tap front end, and the medium router.
//!
//! Taps have no carrier. A key-down is bounded by a press click and a
//! release click, both broadband transients. The front end
//!
//! 1. finds onsets with a noise-whitened spectral flux (4 ms STFT, 1 ms
//!    hop), weighted per bin by each key sound's own spectrum (learned from
//!    a first, unweighted pass),
//! 2. labels each onset press, release or spurious with a Viterbi pass over
//!    the onset sequence: alternation is the strong rule (a missed click
//!    costs `MISS_COST`), weak onsets are cheap to drop, marks and gaps far
//!    off Morse timing are penalised, and a two-class model of spectral shape
//!    and level (seeded by two-means, oriented by the word gaps, re-estimated
//!    EM-style) breaks ties,
//! 3. pairs presses with releases into marks, and
//! 4. renders the marks as a synthetic baseband that the ordinary S2+ path
//!    (`decode_carrier`) reads.
//!
//! `classify_medium` decides between the tone path and this one: a strong,
//! narrow long-term spectral peak is a tone; otherwise enough broadband
//! onsets whose energy dies within 12 ms are taps; anything else goes to
//! the tone path, which keeps its own no-signal handling.
//!
//! Batch only: the streaming decoder reads tone input. Iambic keying with a
//! sidetone is a tone and takes the tone path.

use std::f64::consts::PI;
use std::str::FromStr;

use rustfft::{num_complex::Complex, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::frontend::{Baseband, Carrier};
use crate::pipeline::{decode_carrier, decode_tone};
use crate::types::{DecodeResult, DecoderConfig, Pcm, Status};

/// Keying medium of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Medium {
    Tone,
    Taps,
}

/// Medium selection: classify automatically, or force one front end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediumMode {
    #[default]
    Auto,
    Tone,
    Taps,
}

impl FromStr for MediumMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "auto" => Ok(Self::Auto),
            "tone" => Ok(Self::Tone),
            "taps" => Ok(Self::Taps),
            o => Err(format!("unknown medium {o:?}; expected auto, tone or taps")),
        }
    }
}

/// Number of spectral-shape bands per onset.
pub const TAP_BANDS: usize = 6;

/// One detected onset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Onset {
    /// Time of the flux peak, seconds.
    pub t_s: f64,
    /// Whitened flux at the peak over the detection threshold (>= 1).
    pub strength: f32,
    /// Strength in the press-matched and the release-matched flux.
    pub class_strength: [f32; 2],
    /// Excess energy 12-16 ms after the onset over the energy at the onset.
    pub persistence: f32,
    /// Share of the onset's excess energy in its strongest STFT bin.
    pub peak_share: f32,
    /// Log band energies (mean removed): the spectral shape.
    pub shape: [f32; TAP_BANDS],
}

/// Short-time spectrum used by the onset detector.
struct Stft {
    hop_s: f64,
    /// Frames to compare against for the flux (about one window).
    lag: usize,
    /// power[frame][bin], bins from `k0`.
    power: Vec<Vec<f32>>,
    floor: Vec<f32>,
    band_of: Vec<usize>,
}

fn stft(samples: &[f32], sr: u32) -> Option<Stft> {
    let sr = sr.max(1) as f64;
    let hop = ((sr / 1000.0).round() as usize).max(1);
    let w = ((0.004 * sr) as usize).next_power_of_two().max(16);
    if samples.len() < w + hop {
        return None;
    }
    let bin_hz = sr / w as f64;
    let k0 = ((150.0 / bin_hz).ceil() as usize).max(1);
    if k0 > w / 2 - 1 {
        return None; // sample rate too low for the 150 Hz .. 0.45 sr band
    }
    let k1 = ((0.45 * sr / bin_hz) as usize).min(w / 2 - 1).max(k0);
    let win: Vec<f32> = (0..w).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / w as f64).cos()) as f32).collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(w);
    let nf = (samples.len() - w) / hop + 1;
    let mut buf = vec![Complex::new(0.0f32, 0.0); w];
    let mut power = Vec::with_capacity(nf);
    for f in 0..nf {
        let s = &samples[f * hop..f * hop + w];
        for ((b, &x), &g) in buf.iter_mut().zip(s).zip(&win) {
            *b = Complex::new(x * g, 0.0);
        }
        fft.process(&mut buf);
        power.push(buf[k0..=k1].iter().map(|c| c.norm_sqr()).collect::<Vec<f32>>());
    }
    let nb = k1 - k0 + 1;
    // per-bin noise floor: the 30th percentile over time (clicks are sparse)
    let mut floor = vec![0.0f32; nb];
    let mut col = Vec::with_capacity(nf);
    let mut mean = 0.0f64;
    for (k, fl) in floor.iter_mut().enumerate() {
        col.clear();
        col.extend(power.iter().map(|p| p[k]));
        mean += col.iter().map(|&v| v as f64).sum::<f64>();
        let m = col.len() * 3 / 10;
        *fl = *col.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
    }
    let eps = (1e-7 * mean / (nf * nb) as f64).max(1e-20) as f32;
    floor.iter_mut().for_each(|f| *f = f.max(eps));
    // log-spaced bands between 150 Hz and 0.45 sr
    let (l0, l1) = (((k0 as f64) * bin_hz).ln(), ((k1 as f64 + 1.0) * bin_hz).ln());
    let band_of = (k0..=k1).map(|k| ((((k as f64 + 0.5) * bin_hz).ln() - l0) / (l1 - l0) * TAP_BANDS as f64).clamp(0.0, TAP_BANDS as f64 - 1.0) as usize).collect();
    Some(Stft { hop_s: hop as f64 / sr, lag: (w / hop).max(1), power, floor, band_of })
}

impl Stft {
    /// Excess power over the floor, summed over bins.
    fn excess(&self, f: usize) -> f32 {
        self.power.get(f).map_or(0.0, |p| p.iter().zip(&self.floor).map(|(&v, &fl)| (v - fl).max(0.0)).sum())
    }
}

fn median(v: &mut [f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let m = v.len() / 2;
    *v.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1
}

/// Local maxima of `det` (strict within `half` frames) above `thr`.
fn local_max(det: &[f32], half: usize, thr: f32) -> Vec<usize> {
    let n = det.len();
    (0..n)
        .filter(|&i| {
            let v = det[i];
            v > thr && (i.saturating_sub(half)..(i + half + 1).min(n)).all(|j| det[j] < v || (det[j] == v && j >= i))
        })
        .collect()
}

/// Detection function in noise-sigma units: `(det - median) / sigma`,
/// sigma from the MAD. A noise-free recording has no spread; sigma then
/// falls back to a level far below the peaks.
fn robust_z(det: &[f32]) -> Vec<f32> {
    let mut tmp = det.to_vec();
    let med = median(&mut tmp);
    tmp.iter_mut().for_each(|v| *v = (*v - med).abs());
    let mad = median(&mut tmp);
    let top = det.iter().fold(0.0f32, |m, &v| m.max(v));
    let sigma = (1.4826 * mad).max(1e-5 * top).max(1e-30);
    det.iter().map(|&v| (v - med) / sigma).collect()
}

/// Whitened short-time power and the flux built on it.
struct Flux<'a> {
    st: &'a Stft,
    white: Vec<Vec<f32>>,
    csum: Vec<Vec<f64>>,
    refl: usize,
}

impl<'a> Flux<'a> {
    fn new(st: &'a Stft) -> Self {
        let nb = st.floor.len();
        let white: Vec<Vec<f32>> = st.power.iter().map(|p| p.iter().zip(&st.floor).map(|(&v, &fl)| v / fl).collect()).collect();
        let mut csum = vec![vec![0.0f64; nb]; white.len() + 1];
        for (f, w) in white.iter().enumerate() {
            for k in 0..nb {
                csum[f + 1][k] = csum[f][k] + w[k] as f64;
            }
        }
        Self { st, white, csum, refl: ((0.008 / st.hop_s).round() as usize).max(1) }
    }

    /// Weighted rise of the whitened power over its mean in the 8 ms that
    /// end one window earlier, half-wave rectified per bin.
    fn flux(&self, w: &[f32]) -> Vec<f32> {
        let nb = w.len();
        (0..self.white.len())
            .map(|f| {
                let b = f.saturating_sub(self.st.lag);
                let a = b.saturating_sub(self.refl);
                if b <= a {
                    return 0.0;
                }
                let inv = 1.0 / (b - a) as f64;
                (0..nb).map(|k| w[k] * (self.white[f][k] - ((self.csum[b][k] - self.csum[a][k]) * inv) as f32).max(0.0)).sum()
            })
            .collect()
    }

    /// Matched bin weights `s / (1 + s)` from the mean whitened power at
    /// `frames` (s = click-to-noise ratio per bin); uniform if no frames.
    fn weights(&self, frames: &[usize]) -> Vec<f32> {
        let (nb, nf) = (self.st.floor.len(), self.white.len());
        let uni = vec![1.0 / nb as f32; nb];
        if frames.is_empty() {
            return uni;
        }
        let w: Vec<f32> = (0..nb)
            .map(|k| {
                let noise = self.csum[nf][k] / nf.max(1) as f64;
                let sig = frames.iter().map(|&i| self.white[i][k] as f64).sum::<f64>() / frames.len() as f64;
                let snr = (sig / noise.max(1e-30) - 1.0).max(0.0);
                (snr / (1.0 + snr)) as f32
            })
            .collect();
        let sum: f32 = w.iter().sum();
        if sum > 1e-6 {
            w.iter().map(|g| g / sum).collect()
        } else {
            uni
        }
    }

    /// Time-frequency template detector: the mean excess whitened power of
    /// `frames` at offsets -4..=6 frames, as `s / (1 + s)` weights per
    /// offset and bin, correlated with the excess whitened power.
    fn template(&self, frames: &[usize]) -> Vec<f32> {
        let (nb, nf) = (self.st.floor.len(), self.white.len());
        if frames.is_empty() {
            return vec![0.0; nf];
        }
        let noise: Vec<f32> = (0..nb).map(|k| (self.csum[nf][k] / nf.max(1) as f64) as f32).collect();
        let offs: Vec<isize> = (-4..=6).collect();
        let at = |f: usize, o: isize| -> usize { (f as isize + o).clamp(0, nf as isize - 1) as usize };
        let w: Vec<Vec<f32>> = offs
            .iter()
            .map(|&o| {
                (0..nb)
                    .map(|k| {
                        let sig = frames.iter().map(|&f| self.white[at(f, o)][k]).sum::<f32>() / frames.len() as f32;
                        let snr = (sig / noise[k].max(1e-30) - 1.0).max(0.0);
                        snr / (1.0 + snr)
                    })
                    .collect()
            })
            .collect();
        (0..nf).map(|f| offs.iter().zip(&w).map(|(&o, wk)| self.white[at(f, o)].iter().zip(&noise).zip(wk).map(|((&x, &n), &g)| g * (x - n)).sum::<f32>()).sum()).collect()
    }

    fn onset(&self, i: usize, strength: f32, class_strength: [f32; 2]) -> Onset {
        let st = self.st;
        let nb = st.floor.len();
        let dly = ((0.012 / st.hop_s).round() as usize).max(st.lag + 1);
        let h = st.lag / 2;
        let e0 = (i..i + st.lag).map(|f| st.excess(f)).fold(0.0f32, f32::max).max(1e-30);
        let e1: f32 = (0..st.lag).map(|d| st.excess(i + dly + d)).sum::<f32>() / st.lag as f32;
        let mut bands = [0.0f64; TAP_BANDS];
        let mut bins = vec![0.0f32; nb];
        for f in i.saturating_sub(h)..=i + h {
            if let Some(p) = st.power.get(f) {
                for (k, (&v, &fl)) in p.iter().zip(&st.floor).enumerate() {
                    let ex = (v - fl).max(0.0);
                    bins[k] += ex;
                    bands[st.band_of[k]] += (ex + fl) as f64;
                }
            }
        }
        let tot: f32 = bins.iter().sum::<f32>().max(1e-30);
        let peak_share = bins.iter().fold(0.0f32, |m, &v| m.max(v)) / tot;
        let lb: Vec<f64> = bands.iter().map(|&b| (b.max(1e-30)).log10()).collect();
        let mean = lb.iter().sum::<f64>() / TAP_BANDS as f64;
        let mut shape = [0.0f32; TAP_BANDS];
        for (s, l) in shape.iter_mut().zip(&lb) {
            *s = (l - mean) as f32;
        }
        Onset { t_s: (i as f64 + 0.5) * st.hop_s, strength, class_strength, persistence: e1 / e0, peak_share, shape }
    }
}

/// Detection level of an onset, noise sigmas: `strength` 1 means this.
pub const ONSET_SIGMA: f32 = 8.0;

/// Onsets: local maxima (within 12 ms) of a noise-whitened spectral flux
/// (the rise of each bin's whitened power over its mean in the 8 ms before,
/// one window back). A first pass weights all bins alike; its strong onsets
/// are labelled press / release, and each key sound's own spectrum gives a
/// matched weighting (`s / (1 + s)` per bin, s = click-to-noise ratio). The
/// second pass takes the better of the two matched fluxes in noise sigmas.
/// `strength` is that over `ONSET_SIGMA`. Onsets at least `min_strength`
/// and 2 % of the typical strong peak (so a noise-free or reverberant
/// recording does not trigger on tails) are returned; the tap decoder asks
/// for weak candidates too and lets the pairing pick among them.
pub fn detect_onsets_min(pcm: &Pcm, min_strength: f32) -> Vec<Onset> {
    onsets_of(&pcm.samples, pcm.sr, min_strength)
}

fn onsets_of(samples: &[f32], sr: u32, min_strength: f32) -> Vec<Onset> {
    detect(samples, sr, min_strength, None).map_or(vec![], |d| d.onsets)
}

/// Onsets plus the press- and release-matched detection functions (noise
/// sigmas per 1 ms frame) for the segmental search.
struct Detection {
    onsets: Vec<Onset>,
    zp: Vec<f32>,
    zr: Vec<f32>,
    hop_s: f64,
}

/// With `known` key-down intervals, each key sound gets a time-frequency
/// template learned from its press or release frames (`Flux::template`),
/// and only the two detection functions are returned.
fn detect(samples: &[f32], sr: u32, min_strength: f32, known: Option<&[(f64, f64)]>) -> Option<Detection> {
    let st = stft(samples, sr)?;
    let fx = Flux::new(&st);
    let half = ((0.012 / st.hop_s).round() as usize).max(1);
    let uni = fx.weights(&[]);
    let frame = |t: f64| ((t / st.hop_s - 0.5).round().max(0.0) as usize).min(st.power.len() - 1);
    if let Some(marks) = known {
        let (fp, fr): (Vec<usize>, Vec<usize>) = marks.iter().map(|m| (frame(m.0), frame(m.1))).unzip();
        let (zp, zr) = (robust_z(&fx.template(&fp)), robust_z(&fx.template(&fr)));
        return Some(Detection { onsets: vec![], zp, zr, hop_s: st.hop_s });
    }
    let z1 = robust_z(&fx.flux(&uni));
    let p1 = local_max(&z1, half, 1.5 * ONSET_SIGMA);
    let mut wp = uni.clone();
    let mut wr = uni;
    if p1.len() >= 8 {
        let o1: Vec<Onset> = p1.iter().map(|&i| fx.onset(i, z1[i] / ONSET_SIGMA, [z1[i] / ONSET_SIGMA; 2])).collect();
        let l1 = label_onsets(&o1);
        let pick = |want: TapLabel| -> Vec<usize> { p1.iter().zip(&l1).filter(|(_, l)| **l == want).map(|(&i, _)| i).collect() };
        wp = fx.weights(&pick(TapLabel::Press));
        wr = fx.weights(&pick(TapLabel::Release));
    }
    let (zp, zr) = (robust_z(&fx.flux(&wp)), robust_z(&fx.flux(&wr)));
    let det: Vec<f32> = zp.iter().zip(&zr).map(|(&a, &b)| a.max(b) / ONSET_SIGMA).collect();
    let mut peaks = local_max(&det, half, min_strength);
    let mut pv: Vec<f32> = peaks.iter().map(|&i| det[i]).collect();
    pv.sort_by(|a, b| b.total_cmp(a));
    if let Some(&top) = pv.get(pv.len() / 10) {
        peaks.retain(|&i| det[i] >= 0.02 * top);
    }
    let onsets = peaks.into_iter().map(|i| fx.onset(i, det[i], [zp[i] / ONSET_SIGMA, zr[i] / ONSET_SIGMA])).collect();
    Some(Detection { onsets, zp, zr, hop_s: st.hop_s })
}

/// Onsets at full detection level (`strength >= 1`); see `detect_onsets_min`.
pub fn detect_onsets(pcm: &Pcm) -> Vec<Onset> {
    detect_onsets_min(pcm, 1.0)
}

/// Label of an onset after pairing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapLabel {
    Press,
    Release,
    Spurious,
}

/// Cost (nats) of two presses or two releases in a row: a missed click.
const MISS_COST: f64 = 6.0;
/// Scale of the timing and spectrum penalties (nats).
const DUR_COST: f64 = 6.0;

fn features(o: &Onset) -> Feat {
    let mut f = [0.0; TAP_BANDS + 1];
    for (a, &b) in f.iter_mut().zip(&o.shape) {
        *a = b as f64;
    }
    f[TAP_BANDS] = (o.strength as f64).log10() * 2.0;
    f
}

/// How far back (in candidates) the previous kept onset may lie.
const MAX_SKIP: usize = 40;

/// Strength at which an onset is as likely a click as noise.
const EVEN_STRENGTH: f64 = 0.8;
/// Slope of the click-or-noise logistic in strength.
const STRENGTH_SLOPE: f64 = 6.0;

fn softplus(x: f64) -> f64 {
    if x > 30.0 {
        x
    } else {
        x.exp().ln_1p()
    }
}

/// -log P(click | strength) for keeping onset `o` as class `l` (0 press,
/// 1 release), judged by that class's matched flux: keeping a weak onset
/// is expensive.
fn keep_cost(o: &Onset, l: usize) -> f64 {
    softplus(-STRENGTH_SLOPE * (o.class_strength[l] as f64 - EVEN_STRENGTH))
}

/// -log P(noise | strength): dropping a strong onset is expensive.
fn drop_cost(o: &Onset) -> f64 {
    softplus(STRENGTH_SLOPE * (o.strength as f64 - EVEN_STRENGTH))
}

/// Viterbi over the onset sequence. A path keeps some onsets as press or
/// release and drops the rest. Costs: `emit` per kept onset, `drop_cost`
/// per dropped one, `MISS_COST` for two presses or two releases in a row
/// (a click was missed), and with a `unit` estimate a penalty for marks or
/// gaps far shorter than half a unit or marks far longer than five.
fn viterbi(onsets: &[Onset], emit: &dyn Fn(usize, usize) -> f64, unit: Option<f64>) -> Vec<TapLabel> {
    let n = onsets.len();
    if n == 0 {
        return vec![];
    }
    let mut dsum = vec![0.0f64; n + 1];
    for (i, o) in onsets.iter().enumerate() {
        dsum[i + 1] = dsum[i] + drop_cost(o);
    }
    let drops = |a: usize, b: usize| dsum[b] - dsum[a]; // onsets a..b dropped
    let dur = |d: f64, from: usize, to: usize| -> f64 {
        let Some(u) = unit else { return 0.0 };
        if from == to {
            return 0.0; // a hidden click in between: no length rule
        }
        let x = d / u;
        let short = if x < 0.5 { DUR_COST * (1.0 - x / 0.5).powi(2) } else { 0.0 };
        // a dah is 3 units (about 4 with heavy jitter); a longer mark is a
        // word gap read upside down
        let long = if from == 0 { DUR_COST * ((x - 4.5) / 1.5).clamp(0.0, 1.0) } else { 0.0 };
        short + long
    };
    // cost[i][l]: best path whose last kept onset is i with label l
    let mut cost = vec![[f64::INFINITY; 2]; n];
    let mut back = vec![[None::<(usize, usize)>; 2]; n];
    for i in 0..n {
        for l in 0..2 {
            let e = emit(i, l) + keep_cost(&onsets[i], l);
            // first kept onset (a release first means a missed press)
            let mut best = drops(0, i) + if l == 1 { MISS_COST } else { 0.0 } + e;
            let mut arg = None;
            for j in i.saturating_sub(MAX_SKIP)..i {
                for (lj, &cj) in cost[j].iter().enumerate() {
                    if !cj.is_finite() {
                        continue;
                    }
                    let miss = if lj == l { MISS_COST } else { 0.0 };
                    let c = cj + drops(j + 1, i) + miss + e + dur(onsets[i].t_s - onsets[j].t_s, lj, l);
                    if c < best {
                        best = c;
                        arg = Some((j, lj));
                    }
                }
            }
            cost[i][l] = best;
            back[i][l] = arg;
        }
    }
    let mut out = vec![TapLabel::Spurious; n];
    let mut best = drops(0, n);
    let mut end = None;
    for (i, ci) in cost.iter().enumerate() {
        for (l, &cil) in ci.iter().enumerate() {
            // the last kept onset should be a release
            let c = cil + drops(i + 1, n) + if l == 0 { MISS_COST } else { 0.0 };
            if c < best {
                best = c;
                end = Some((i, l));
            }
        }
    }
    while let Some((i, l)) = end {
        out[i] = if l == 0 { TapLabel::Press } else { TapLabel::Release };
        end = back[i][l];
    }
    out
}

type Feat = [f64; TAP_BANDS + 1];

/// Two diagonal Gaussians (press, release) with pooled variance.
fn fit_model(feats: &[Feat], labels: &[TapLabel]) -> Option<([Feat; 2], Feat)> {
    let cls = |l: &TapLabel| match l {
        TapLabel::Press => Some(0),
        TapLabel::Release => Some(1),
        TapLabel::Spurious => None,
    };
    let mut mu = [[0.0f64; TAP_BANDS + 1]; 2];
    let mut cnt = [0usize; 2];
    for (f, l) in feats.iter().zip(labels) {
        let Some(c) = cls(l) else { continue };
        cnt[c] += 1;
        for (m, v) in mu[c].iter_mut().zip(f) {
            *m += v;
        }
    }
    if cnt[0] < 3 || cnt[1] < 3 {
        return None;
    }
    for c in 0..2 {
        mu[c].iter_mut().for_each(|m| *m /= cnt[c] as f64);
    }
    let mut var = [0.0f64; TAP_BANDS + 1];
    for (f, l) in feats.iter().zip(labels) {
        let Some(c) = cls(l) else { continue };
        for (d, v) in var.iter_mut().enumerate() {
            *v += (f[d] - mu[c][d]).powi(2);
        }
    }
    let tot = (cnt[0] + cnt[1]) as f64;
    var.iter_mut().for_each(|v| *v = (*v / tot).max(0.01));
    Some((mu, var))
}

/// Silences longer than this are word gaps. Only onsets clearly above the
/// threshold count (spurious onsets are weak). Word gaps (7 units) are the
/// only silences no mark (at most ~4 units with jitter) reaches; a dah is
/// as long as a character gap.
fn word_gap_s(onsets: &[Onset]) -> Option<f64> {
    let mut st: Vec<f32> = onsets.iter().map(|o| o.strength).collect();
    let m = median(&mut st);
    let t: Vec<f64> = onsets.iter().filter(|o| o.strength >= (0.3 * m).max(1.5)).map(|o| o.t_s).collect();
    if t.len() < 4 {
        return None;
    }
    let mut gaps: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.total_cmp(b));
    // the lower quartile of intervals is one unit (dits and element gaps)
    Some(5.0 * gaps[gaps.len() / 4])
}

/// Seed labels: a strong onset after a word gap starts a character (a
/// press); one before it ends one (a release). Everything else is left out
/// of the first model.
fn seed_labels(onsets: &[Onset]) -> Vec<TapLabel> {
    let n = onsets.len();
    let mut out = vec![TapLabel::Spurious; n];
    let Some(long) = word_gap_s(onsets) else { return out };
    let mut st: Vec<f32> = onsets.iter().map(|o| o.strength).collect();
    let m = median(&mut st);
    let strong: Vec<usize> = (0..n).filter(|&i| onsets[i].strength >= (0.3 * m).max(1.5)).collect();
    out[strong[0]] = TapLabel::Press;
    out[strong[strong.len() - 1]] = TapLabel::Release;
    for w in strong.windows(2) {
        if onsets[w[1]].t_s - onsets[w[0]].t_s >= long {
            out[w[1]] = TapLabel::Press;
            out[w[0]] = TapLabel::Release;
        }
    }
    out
}

/// Seed labels by sound: two-means over the features of the onsets at
/// full strength (started from the stronger and the weaker half), the
/// cluster that more often follows the longest silences being the press.
/// Weak onsets are left out.
fn cluster_labels(onsets: &[Onset], feats: &[Feat]) -> Vec<TapLabel> {
    let n = onsets.len();
    let mut out = vec![TapLabel::Spurious; n];
    let idx: Vec<usize> = (0..n).filter(|&i| onsets[i].strength >= 1.0).collect();
    if idx.len() < 8 {
        return seed_labels(onsets);
    }
    let mut by_s = idx.clone();
    by_s.sort_by(|&a, &b| onsets[b].strength.total_cmp(&onsets[a].strength));
    let mean = |set: &[usize]| -> Feat {
        let mut m = [0.0; TAP_BANDS + 1];
        for &i in set {
            for (a, b) in m.iter_mut().zip(&feats[i]) {
                *a += b / set.len().max(1) as f64;
            }
        }
        m
    };
    let mut var = [0.0f64; TAP_BANDS + 1];
    let all = mean(&idx);
    for &i in &idx {
        for (d, v) in var.iter_mut().enumerate() {
            *v += (feats[i][d] - all[d]).powi(2) / idx.len() as f64;
        }
    }
    var.iter_mut().for_each(|v| *v = v.max(1e-3));
    let dist = |f: &Feat, m: &Feat| -> f64 { (0..=TAP_BANDS).map(|d| (f[d] - m[d]).powi(2) / var[d]).sum() };
    let mut mu = [mean(&by_s[..by_s.len() / 2]), mean(&by_s[by_s.len() / 2..])];
    let mut cls = vec![0usize; idx.len()];
    for _ in 0..10 {
        for (c, &i) in cls.iter_mut().zip(&idx) {
            *c = (dist(&feats[i], &mu[1]) < dist(&feats[i], &mu[0])) as usize;
        }
        for (k, m) in mu.iter_mut().enumerate() {
            let set: Vec<usize> = idx.iter().zip(&cls).filter(|(_, &c)| c == k).map(|(&i, _)| i).collect();
            if !set.is_empty() {
                *m = mean(&set);
            }
        }
    }
    for (&c, &i) in cls.iter().zip(&idx) {
        out[i] = if c == 0 { TapLabel::Press } else { TapLabel::Release };
    }
    orient(onsets, &mut out);
    out
}

/// Word gaps run from a release to a press. If most long silences between
/// kept onsets run the other way, the labelling is upside down: swap it.
fn orient(onsets: &[Onset], labels: &mut [TapLabel]) {
    let kept: Vec<usize> = (0..onsets.len()).filter(|&i| labels[i] != TapLabel::Spurious).collect();
    // the longest silences between kept onsets: word gaps, which no mark reaches
    let mut iv: Vec<(f64, usize)> = kept.windows(2).map(|w| (onsets[w[1]].t_s - onsets[w[0]].t_s, w[0])).collect();
    iv.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top = (iv.len() / 30).max(3).min(iv.len());
    let (mut right, mut wrong) = (0, 0);
    for &(_, j) in &iv[..top] {
        let next = kept[kept.partition_point(|&k| k <= j)];
        match (labels[j], labels[next]) {
            (TapLabel::Release, TapLabel::Press) => right += 1,
            (TapLabel::Press, TapLabel::Release) => wrong += 1,
            _ => {}
        }
    }
    if wrong > right {
        for l in labels.iter_mut() {
            *l = match *l {
                TapLabel::Press => TapLabel::Release,
                TapLabel::Release => TapLabel::Press,
                TapLabel::Spurious => TapLabel::Spurious,
            };
        }
    }
}

/// Unit estimate from labelled onsets: the lower quartile of the marks
/// (press to the next release), most of which are dits.
fn unit_of(onsets: &[Onset], labels: &[TapLabel]) -> Option<f64> {
    let kept: Vec<usize> = (0..onsets.len()).filter(|&i| labels[i] != TapLabel::Spurious).collect();
    let mut marks: Vec<f64> =
        kept.windows(2).filter(|w| labels[w[0]] == TapLabel::Press && labels[w[1]] == TapLabel::Release).map(|w| onsets[w[1]].t_s - onsets[w[0]].t_s).collect();
    if marks.len() < 8 {
        return None;
    }
    marks.sort_by(|a, b| a.total_cmp(b));
    Some(marks[marks.len() / 4])
}

/// Label onsets press / release / spurious. A first model of spectral
/// shape and level per class comes from the onsets around long silences
/// (`seed_labels`); then up to four rounds of Viterbi decoding (alternation
/// is the strong rule, a missed click costs `MISS_COST`) and re-estimating
/// the model from the decoded labels.
pub fn label_onsets(onsets: &[Onset]) -> Vec<TapLabel> {
    if onsets.is_empty() {
        return vec![];
    }
    let feats: Vec<Feat> = onsets.iter().map(features).collect();
    let mut unit = word_gap_s(onsets).map(|g| g / 5.0);
    let mut labels = cluster_labels(onsets, &feats);
    let mut model = fit_model(&feats, &labels);
    if model.is_none() {
        labels = viterbi(onsets, &|_, _| 0.0, unit);
        orient(onsets, &mut labels);
        model = fit_model(&feats, &labels);
    }
    for _ in 0..4 {
        let Some((mu, var)) = model else { break };
        let emit = |i: usize, l: usize| -> f64 {
            let d: f64 = (0..=TAP_BANDS).map(|k| 0.5 * (feats[i][k] - mu[l][k]).powi(2) / var[k]).sum();
            // only the worse-fitting class pays, capped so that the spectrum
            // alone never outweighs a missed click
            let o: f64 = (0..=TAP_BANDS).map(|k| 0.5 * (feats[i][k] - mu[1 - l][k]).powi(2) / var[k]).sum();
            (d - o).clamp(0.0, 0.4 * DUR_COST)
        };
        let mut next = viterbi(onsets, &emit, unit);
        orient(onsets, &mut next);
        if next == labels {
            break;
        }
        labels = next;
        unit = unit_of(onsets, &labels).or(unit);
        model = fit_model(&feats, &labels);
    }
    labels
}

/// Key-down intervals `(start, end)` from labelled onsets. A press without
/// its release (or a release without its press) gets the length of a
/// typical short mark, clipped to the neighbouring onsets.
pub fn pair_onsets(onsets: &[Onset], labels: &[TapLabel]) -> Vec<(f64, f64)> {
    pair_events(&onsets.iter().zip(labels).filter(|(_, l)| **l != TapLabel::Spurious).map(|(o, l)| (o.t_s, *l == TapLabel::Press)).collect::<Vec<_>>())
}

/// `pair_onsets` on kept events `(t, is_press)`.
fn pair_events(kept: &[(f64, bool)]) -> Vec<(f64, f64)> {
    let mut marks = Vec::new();
    let mut orphans = Vec::new(); // (index in kept)
    let mut i = 0;
    while i < kept.len() {
        if kept[i].1 && i + 1 < kept.len() && !kept[i + 1].1 {
            marks.push((kept[i].0, kept[i + 1].0));
            i += 2;
        } else {
            orphans.push(i);
            i += 1;
        }
    }
    if !orphans.is_empty() {
        let mut lens: Vec<f64> = marks.iter().map(|(a, b)| b - a).collect();
        lens.sort_by(|a, b| a.total_cmp(b));
        let short = if lens.is_empty() { 0.05 } else { lens[lens.len() / 4] };
        for j in orphans {
            let (t, press) = kept[j];
            if press {
                let lim = kept.get(j + 1).map_or(f64::INFINITY, |k| k.0 - 0.005);
                marks.push((t, (t + short).min(lim).max(t + 0.001)));
            } else {
                let lim = if j > 0 { kept[j - 1].0 + 0.005 } else { f64::NEG_INFINITY };
                marks.push(((t - short).max(lim).min(t - 0.001), t));
            }
        }
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    marks
}

/// Synthetic baseband (1 kHz) of key-down intervals for the S2+ path: 0.5
/// during a mark (the tone envelope reads it as amplitude 1), 0 otherwise.
pub fn tap_baseband(marks: &[(f64, f64)], duration_s: f64) -> Baseband {
    let rate = 1000.0;
    let n = (duration_s * rate).ceil().max(1.0) as usize;
    let mut values = vec![Complex::new(0.0f32, 0.0); n];
    for &(a, b) in marks {
        let (i0, i1) = (((a * rate).round().max(0.0)) as usize, ((b * rate).round().max(0.0) as usize).min(n));
        for v in values.iter_mut().take(i1).skip(i0) {
            *v = Complex::new(0.5, 0.0);
        }
    }
    Baseband { rate_hz: rate, start_s: 0.0, values }
}

/// Weakest onset the tap decoder considers (0.6 of `ONSET_SIGMA`, about
/// 5 noise sigmas); weak candidates are kept only where the alternation
/// of press and release needs them.
const CANDIDATE_STRENGTH: f32 = 0.6;

/// Key-down intervals of a tap recording (straight-key mode) and the
/// median press strength in dB over the detection level.
pub fn tap_marks(pcm: &Pcm) -> (Vec<(f64, f64)>, f32) {
    let (mut r, snr) = tap_readings(pcm);
    (if r.is_empty() { vec![] } else { r.swap_remove(0).0 }, snr)
}

/// Key-down intervals with their segmental score (lower is better).
type Reading = (Vec<(f64, f64)>, f64);

/// The best reading of each orientation (press/release as labelled, and
/// swapped), best segmental score first, with that score.
fn tap_readings(pcm: &Pcm) -> (Vec<Reading>, f32) {
    let Some(det) = detect(&pcm.samples, pcm.sr, CANDIDATE_STRENGTH, None) else { return (vec![], 0.0) };
    let onsets = &det.onsets;
    // no clicks clearly above the noise: stationary noise, not taps
    if onsets.iter().filter(|o| o.strength >= STRONG_TAP && o.persistence < 0.25).count() < MIN_TRANSIENTS {
        return (vec![], 0.0);
    }
    let labels = label_onsets(onsets);
    let mut st: Vec<f32> = onsets.iter().zip(&labels).filter(|(_, l)| **l == TapLabel::Press).map(|(o, _)| o.strength).collect();
    let snr = 10.0 * median(&mut st).max(1.0).log10();
    let pairs = pair_onsets(onsets, &labels);
    let (Some(u), Some(model)) = (unit_of(onsets, &labels), ClassModel::fit(onsets, &labels)) else { return (vec![(pairs, 0.0)], snr) };
    let p = DpParams::default();
    // the unit from the first labelling can be off by a factor of two:
    // try a few around it and keep the best-scoring reading
    // and the first labelling may have press and release the wrong way
    // round: try the swapped class model too
    let swapped = (Detection { onsets: vec![], zp: det.zr.clone(), zr: det.zp.clone(), hop_s: det.hop_s }, model.swapped());
    let mut out = vec![];
    for (d, m) in [(&det, &model), (&swapped.0, &swapped.1)] {
        let mut best = (vec![], f64::INFINITY);
        for f in [0.5, 0.71, 1.0, 1.41, 2.0] {
            let r = segment_dp(d, m, u * f, &p);
            if r.1 < best.1 {
                best = r;
            }
        }
        let score = best.1;
        let mut marks = orient_marks(best.0);
        // re-learn both key sounds, the class model and the unit from the
        // decoded marks (many more clicks than the first pass), then search again
        for _ in 0..p.iters {
            let mut m: Vec<f64> = marks.iter().map(|(a, b)| b - a).collect();
            if m.len() < 8 {
                break;
            }
            m.sort_by(|a, b| a.total_cmp(b));
            let Some(d2) = detect(&pcm.samples, pcm.sr, CANDIDATE_STRENGTH, Some(&marks)) else { break };
            let Some(m2) = ClassModel::fit_marks(&d2, &marks) else { break };
            marks = orient_marks(segment_dp(&d2, &m2, m[m.len() / 4], &p).0);
        }
        out.push((marks, score));
    }
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    (out, snr)
}

/// Word gaps (7 units) are the longest silences and no mark is that long.
/// If most of the longest intervals of a reading are marks, the reading has
/// press and release the wrong way round (possible when the two key sounds
/// are alike): pair each release with the next press instead.
fn orient_marks(marks: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    if marks.len() < 4 {
        return marks;
    }
    let mut iv: Vec<(f64, bool)> = marks.iter().map(|m| (m.1 - m.0, true)).collect();
    iv.extend(marks.windows(2).map(|w| (w[1].0 - w[0].1, false)));
    iv.sort_by(|a, b| b.0.total_cmp(&a.0));
    let top = (iv.len() / 30).max(3);
    let as_marks = iv[..top].iter().filter(|x| x.1).count();
    if 2 * as_marks <= top {
        return marks;
    }
    marks.windows(2).map(|w| (w[0].1, w[1].0)).collect()
}

/// Weights of the segmental search, set on a separate seed of the taps
/// matrix (`m5-matrix.json` is the check).
struct DpParams {
    /// Evidence per noise sigma of the matched level, and its zero point.
    a: f64,
    b: f64,
    /// Weight and clamp of the press/release class log-likelihood ratio.
    c: f64,
    k: f64,
    /// A typical click is rescaled to this many sigmas.
    zref: f32,
    /// Log-normal spread of mark and gap lengths around 1, 3, 7 units.
    sigma: f64,
    /// Most a pause (gap over 7 units) costs.
    pause: f64,
    /// Lowest candidate level, sigmas.
    floor: f32,
    /// Rounds of re-learning templates, class model and unit.
    iters: usize,
}

impl Default for DpParams {
    fn default() -> Self {
        Self { a: 1.0, b: 4.5, c: 1.0, k: 3.0, zref: 20.0, sigma: 0.15, pause: 4.0, floor: 1.5, iters: 2 }
    }
}

/// What the labelled onsets say about the two key sounds: the typical
/// matched level of each class (to rescale clicks far above the noise) and
/// a Gaussian over ln(z_release / z_press), which tells the classes apart
/// independently of loudness.
struct ClassModel {
    level: [f32; 2],
    mu: [f64; 2],
    sigma: f64,
}

fn log_ratio(zp: f32, zr: f32) -> f64 {
    (zr.max(0.5) as f64 / zp.max(0.5) as f64).ln()
}

impl ClassModel {
    fn fit(onsets: &[Onset], labels: &[TapLabel]) -> Option<Self> {
        let mut xs: [Vec<f64>; 2] = [vec![], vec![]];
        let mut lv: [Vec<f32>; 2] = [vec![], vec![]];
        for (o, l) in onsets.iter().zip(labels) {
            let c = match l {
                TapLabel::Press => 0,
                TapLabel::Release => 1,
                TapLabel::Spurious => continue,
            };
            let (zp, zr) = (o.class_strength[0] * ONSET_SIGMA, o.class_strength[1] * ONSET_SIGMA);
            xs[c].push(log_ratio(zp, zr));
            lv[c].push(if c == 0 { zp } else { zr });
        }
        if xs[0].len() < 8 || xs[1].len() < 8 {
            return None;
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let mu = [mean(&xs[0]), mean(&xs[1])];
        let var = (xs[0].iter().map(|x| (x - mu[0]).powi(2)).sum::<f64>() + xs[1].iter().map(|x| (x - mu[1]).powi(2)).sum::<f64>()) / (xs[0].len() + xs[1].len()) as f64;
        Some(Self { level: [median(&mut lv[0]), median(&mut lv[1])], mu, sigma: var.sqrt().max(0.1) })
    }

    /// The model for the two matched fluxes exchanged (the first labelling
    /// had press and release the wrong way round).
    fn swapped(&self) -> Self {
        Self { level: [self.level[1], self.level[0]], mu: [-self.mu[1], -self.mu[0]], sigma: self.sigma }
    }

    fn fit_marks(d: &Detection, marks: &[(f64, f64)]) -> Option<Self> {
        let frame = |t: f64| ((t / d.hop_s - 0.5).round().max(0.0) as usize).min(d.zp.len() - 1);
        let mut onsets = Vec::with_capacity(2 * marks.len());
        let mut labels = Vec::with_capacity(2 * marks.len());
        for &(a, b) in marks {
            for (t, l) in [(a, TapLabel::Press), (b, TapLabel::Release)] {
                let f = frame(t);
                let cs = [d.zp[f] / ONSET_SIGMA, d.zr[f] / ONSET_SIGMA];
                onsets.push(Onset { t_s: t, strength: cs[0].max(cs[1]), class_strength: cs, persistence: 0.0, peak_share: 0.0, shape: [0.0; TAP_BANDS] });
                labels.push(l);
            }
        }
        Self::fit(&onsets, &labels)
    }

    /// log P(ratio | class c) / P(ratio | other class), clamped.
    fn class_llr(&self, c: usize, zp: f32, zr: f32) -> f64 {
        let x = log_ratio(zp, zr);
        let d = |m: f64| (x - m).powi(2) / (2.0 * self.sigma * self.sigma);
        (d(self.mu[1 - c]) - d(self.mu[c])).clamp(-10.0, 10.0)
    }
}

/// -log prior of an interval of `d` seconds: a mark (`from_press`) is 1 or
/// 3 units, a gap 1, 3 or 7 units (log-normal, `sigma`); a gap longer than
/// 7 units is a pause and costs at most `pause`.
fn dur_cost(d: f64, u: f64, from_press: bool, p: &DpParams) -> f64 {
    let x = (d / u).max(1e-6).ln();
    let k: &[f64] = if from_press { &[1.0, 3.0] } else { &[1.0, 3.0, 7.0] };
    let c = k.iter().map(|&k| (x - k.ln()).powi(2)).fold(f64::INFINITY, f64::min) / (2.0 * p.sigma * p.sigma);
    if !from_press && d > 7.0 * u {
        c.min(p.pause)
    } else {
        c
    }
}

/// Segmental search over the whole clip: an alternating sequence press,
/// release, press, ... chosen among low-threshold candidates (local maxima
/// of the matched flux, each class rescaled so a typical click sits at
/// `zref` sigmas). An event's evidence is `a * (level - b)` (level capped
/// at 1.5 `zref`) plus, for clear clicks, the class log-likelihood ratio
/// of ln(z_release / z_press); every mark and gap pays its duration cost in
/// units `u`. No onset has to pass a threshold first, and a weak release is
/// taken where the timing says it must be, so one missed click does not
/// swap marks and gaps after it.
fn segment_dp(d: &Detection, m: &ClassModel, u: f64, p: &DpParams) -> (Vec<(f64, f64)>, f64) {
    let g = [(m.level[0] / p.zref).max(1.0), (m.level[1] / p.zref).max(1.0)];
    let lvl: Vec<f32> = d.zp.iter().zip(&d.zr).map(|(&a, &b)| (a / g[0]).max(b / g[1])).collect();
    let half = ((0.004 / d.hop_s).round() as usize).max(1);
    let cand: Vec<(f64, usize)> = local_max(&lvl, half, p.floor).into_iter().map(|i| ((i as f64 + 0.5) * d.hop_s, i)).collect();
    if cand.len() < 2 {
        return (vec![], 0.0);
    }
    let ev: Vec<[f64; 2]> = cand
        .iter()
        .map(|&(_, f)| {
            let l = lvl[f].min(1.5 * p.zref) as f64;
            let w = ((l - 3.0) / 5.0).clamp(0.0, 1.0);
            let base = p.a * (l - p.b);
            [0, 1].map(|c| base + w * p.c * m.class_llr(c, d.zp[f], d.zr[f]).clamp(-p.k, p.k))
        })
        .collect();
    let (min_d, max_mark, max_gap) = (0.3 * u, 4.5 * u, 10.0 * u);
    let n = cand.len();
    let mut cp = vec![f64::INFINITY; n];
    let mut bp: Vec<Option<usize>> = vec![None; n];
    let mut cr = vec![f64::INFINITY; n];
    let mut br: Vec<Option<usize>> = vec![None; n];
    // best release older than the gap window (a pause before the press)
    let mut old_r = (f64::INFINITY, None::<usize>);
    let mut old_ptr = 0;
    for i in 0..n {
        let t = cand[i].0;
        while old_ptr < i && cand[old_ptr].0 < t - max_gap {
            if cr[old_ptr] < old_r.0 {
                old_r = (cr[old_ptr], Some(old_ptr));
            }
            old_ptr += 1;
        }
        let mut best_p = (0.0, None); // the first press
        if old_r.0 + p.pause < best_p.0 {
            best_p = (old_r.0 + p.pause, old_r.1);
        }
        let mut best_r = (f64::INFINITY, None);
        for k in (old_ptr..i).rev() {
            let dt = t - cand[k].0;
            if dt < min_d {
                continue;
            }
            let c = cr[k] + dur_cost(dt, u, false, p);
            if c < best_p.0 {
                best_p = (c, Some(k));
            }
            if dt <= max_mark {
                let c = cp[k] + dur_cost(dt, u, true, p);
                if c < best_r.0 {
                    best_r = (c, Some(k));
                }
            }
        }
        cp[i] = best_p.0 - ev[i][0];
        bp[i] = best_p.1;
        cr[i] = best_r.0 - ev[i][1];
        br[i] = best_r.1;
    }
    let Some((mut j, _)) = cr.iter().enumerate().filter(|(_, c)| c.is_finite()).min_by(|a, b| a.1.total_cmp(b.1)) else { return (vec![], 0.0) };
    let score = cr[j];
    if score >= 0.0 {
        return (vec![], 0.0);
    }
    let mut marks = Vec::new();
    while let Some(i) = br[j] {
        marks.push((cand[i].0, cand[j].0));
        match bp[i] {
            Some(k) => j = k,
            None => break,
        }
    }
    marks.reverse();
    (marks, score)
}

/// How much better (nats per character) the inverted reading must score.
const INVERT_MARGIN: f32 = 0.3;

/// Mean language-model log-probability per character of a result's text
/// under the active packs (best pack), with unknown groups as a heavy
/// penalty; no text scores lowest.
fn text_score(r: &DecodeResult, cfg: &DecoderConfig) -> f32 {
    if r.text.trim().is_empty() {
        return f32::NEG_INFINITY;
    }
    let n = r.text.chars().filter(|c| !c.is_whitespace()).count().max(1) as f32;
    let unknown = r.text.matches(crate::lookup::UNKNOWN).count() as f32;
    let lm = cfg.packs.packs().iter().filter_map(|p| p.score_text(&r.text)).fold(f32::NEG_INFINITY, f32::max);
    lm - 6.0 * unknown / n
}

/// Decode keyboard taps (straight-key mode). Press and release clicks can
/// sound alike, and then the segmental search may read the whole clip
/// inverted (gaps as marks): both orientations are decoded and the one the
/// language prior scores higher is kept (ties: the better segmental score).
pub fn decode_taps(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let pcm = &*crate::sanitize::finite_pcm(pcm);
    let (readings, snr) = tap_readings(pcm);
    let carrier = Carrier { freq_hz: 0.0, peak_db: snr, threshold_db: 0.0 };
    let mut best: Option<(f32, DecodeResult)> = None;
    for (i, (marks, _)) in readings.iter().enumerate() {
        if marks.len() < 2 {
            continue;
        }
        // the M12 net is trained on radio audio, not tap marks
        let r = decode_carrier(&tap_baseband(marks, pcm.duration_s() + 0.2), carrier, &DecoderConfig { neural: false, ..*cfg });
        let sc = text_score(&r, cfg) - if i == 0 { 0.0 } else { INVERT_MARGIN };
        if best.as_ref().is_none_or(|b| sc > b.0) {
            best = Some((sc, r));
        }
    }
    let Some((_, mut r)) = best else { return DecodeResult::no_signal(None) };
    r.carrier_hz = None;
    if r.status == Status::NoSignal {
        r.snr_db = Some(snr);
    }
    r
}

/// Long-term spectrum peak: (contrast over 150-300 Hz either side, dB;
/// half-power width, Hz).
fn tonal_peak(samples: &[f32], sr: u32) -> Option<(f32, f32)> {
    let sr = sr.max(1) as f64;
    let n = ((sr * 0.064) as usize).next_power_of_two().max(256);
    if samples.len() < n {
        return None;
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let win: Vec<f32> = (0..n).map(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos()) as f32).collect();
    let mut acc = vec![0.0f64; n / 2];
    let mut buf = vec![Complex::new(0.0f32, 0.0); n];
    let mut s = 0;
    while s + n <= samples.len() {
        for ((b, &x), &g) in buf.iter_mut().zip(&samples[s..s + n]).zip(&win) {
            *b = Complex::new(x * g, 0.0);
        }
        fft.process(&mut buf);
        for (a, b) in acc.iter_mut().zip(&buf[..n / 2]) {
            *a += b.norm_sqr() as f64;
        }
        s += n / 2;
    }
    let bin = sr / n as f64;
    let lo = ((150.0 / bin).ceil() as usize).max(1);
    let hi = ((0.45 * sr / bin) as usize).min(n / 2 - 1);
    let k = (lo..=hi).max_by(|&a, &b| acc[a].total_cmp(&acc[b]))?;
    let peak = acc[k];
    if peak <= 0.0 {
        return None;
    }
    let (o0, o1) = ((150.0 / bin).round() as usize, (300.0 / bin).round() as usize);
    let side: Vec<f64> = (o0..=o1).flat_map(|o| [k.checked_sub(o), Some(k + o)]).flatten().filter(|&j| (1..n / 2).contains(&j)).map(|j| acc[j]).collect();
    let side = side.iter().sum::<f64>() / side.len().max(1) as f64;
    let contrast = if side > 0.0 { 10.0 * (peak / side).log10() } else { 99.0 };
    let (mut a, mut b) = (k, k);
    while a > 1 && acc[a - 1] >= 0.5 * peak {
        a -= 1;
    }
    while b + 1 < n / 2 && acc[b + 1] >= 0.5 * peak {
        b += 1;
    }
    Some((contrast as f32, ((b - a + 1) as f64 * bin) as f32))
}

/// What `classify_medium` looked at.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct MediumEvidence {
    /// Strongest long-term spectral peak over the level 150-300 Hz either side, dB.
    pub peak_contrast_db: f32,
    /// Its half-power width, Hz.
    pub peak_width_hz: f32,
    /// Onsets at full detection level (`strength >= 1`).
    pub onsets: usize,
    /// Of those, the ones whose energy is gone 12 ms later (persistence < 0.25)
    /// and that are spread over the spectrum (strongest bin < 60 % of the energy).
    pub transients: usize,
    /// Transients at least `STRONG_TAP` times the detection level.
    #[serde(default)]
    pub strong_transients: usize,
}

/// A long-term peak this strong and narrow is a carrier.
const TONE_CONTRAST_DB: f32 = 15.0;
const TONE_WIDTH_HZ: f32 = 50.0;
/// Taps need at least this many broadband transients...
const MIN_TRANSIENTS: usize = 12;
/// ... at least this many times the detection level (16 noise sigmas).
/// Key clicks stand clear of the noise (12 dB taps: median strength 2-3.6,
/// 30-170 such clicks per clip); the flux peaks of stationary noise do
/// not, even through a narrow receiver filter whose correlated bins make
/// them heavy-tailed (400-900 Hz noise: at most 1.4, none at 2).
pub const STRONG_TAP: f32 = 2.0;
/// ...and they must be a good part of the onsets.
const TRANSIENT_SHARE: f32 = 0.4;

/// Measure the evidence for `classify_medium`. Stops after the spectrum
/// when it already shows a carrier.
pub fn medium_evidence(samples: &[f32], sr: u32) -> MediumEvidence {
    let mut ev = MediumEvidence::default();
    let samples = &*crate::sanitize::finite_samples(samples);
    // the spectrum as the tone path sees it (one huge outlier clipped)
    if let Some((c, w)) = tonal_peak(&crate::sanitize::clip_outliers(samples, sr), sr) {
        ev.peak_contrast_db = c;
        ev.peak_width_hz = w;
        if c >= TONE_CONTRAST_DB && w <= TONE_WIDTH_HZ {
            return ev;
        }
    }
    let on = onsets_of(samples, sr, 1.0);
    ev.onsets = on.len();
    let transient = |o: &&Onset| o.persistence < 0.25 && o.peak_share < 0.6;
    ev.transients = on.iter().filter(transient).count();
    ev.strong_transients = on.iter().filter(transient).filter(|o| o.strength >= STRONG_TAP).count();
    ev
}

/// Tone or taps: a strong, narrow long-term spectral peak is a tone;
/// otherwise at least `MIN_TRANSIENTS` broadband onsets whose energy dies
/// within 12 ms, at least `STRONG_TAP` times the detection level, and most
/// onsets like that, are taps; anything else (noise, band-filtered noise,
/// a drifting or fading tone) goes to the tone path.
pub fn classify_medium(samples: &[f32], sr: u32) -> Medium {
    let ev = medium_evidence(samples, sr);
    let tonal = ev.peak_contrast_db >= TONE_CONTRAST_DB && ev.peak_width_hz <= TONE_WIDTH_HZ;
    if !tonal && ev.strong_transients >= MIN_TRANSIENTS && ev.transients >= MIN_TRANSIENTS && ev.transients as f32 >= TRANSIENT_SHARE * ev.onsets as f32 {
        Medium::Taps
    } else {
        Medium::Tone
    }
}

/// Decode with the front end `mode` selects; returns the medium used.
pub fn decode_pcm_as(pcm: &Pcm, cfg: &DecoderConfig, mode: MediumMode) -> (Medium, DecodeResult) {
    let pcm = &*crate::sanitize::finite_pcm(pcm);
    let medium = match mode {
        MediumMode::Tone => Medium::Tone,
        MediumMode::Taps => Medium::Taps,
        MediumMode::Auto => classify_medium(&pcm.samples, pcm.sr),
    };
    let r = match medium {
        Medium::Tone => decode_tone(pcm, cfg),
        Medium::Taps => decode_taps(pcm, cfg),
    };
    (medium, r)
}
