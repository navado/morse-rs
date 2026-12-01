//! S3/S4 with alternatives: a duration model fitted per clip, and a beam
//! search over element readings scored by timing likelihood plus a
//! character prior.
//!
//! Marks are dits or dahs, spaces are element (1), character (3) or word (7)
//! gaps. Each class is a Gaussian in duration with a spread proportional to
//! its mean (hand-keying jitter scales with the element), fitted by a few EM
//! rounds starting from the timing estimate. Unlike fixed thresholds at 2 and
//! 5 units, the class boundaries follow the measured spread: with 15 %
//! jitter the dit/dah and element/character boundaries sit near 1.5 units.

use std::collections::BTreeMap;

use morse_core::decode_code;

use crate::detector::KeyEvent;
use crate::lookup::{Token, UNKNOWN};
use crate::prior::{sym_of, Prior, SYMBOLS};
use crate::timing::TimingEstimate;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DurClass {
    pub mean_s: f64,
    pub weight: f64,
}

/// Per-clip duration model: classes ordered by length.
#[derive(Debug, Clone, PartialEq)]
pub struct DurationModel {
    pub marks: [DurClass; 2],
    pub spaces: [DurClass; 3],
    /// Pooled spread as a fraction of the class mean.
    pub rel_mark: f64,
    pub rel_space: f64,
}

const MIN_SIGMA_S: f64 = 0.0015;
const REL_RANGE: (f64, f64) = (0.04, 0.4);

fn interior(events: &[KeyEvent]) -> &[KeyEvent] {
    let a = events.iter().position(|e| e.on).unwrap_or(events.len());
    let b = events.iter().rposition(|e| e.on).map_or(a, |i| i + 1);
    &events[a..b]
}

/// Log-likelihoods of `d` under each class: Gaussian with sigma = rel * mean,
/// flat beyond the outer means (a very long gap is surely a word gap).
fn class_ll<const K: usize>(cls: &[DurClass; K], rel: f64, d: f64, out: &mut [f64; K]) {
    for (k, c) in cls.iter().enumerate() {
        let sigma = (rel * c.mean_s).max(MIN_SIGMA_S);
        let flat = (k == 0 && d < c.mean_s) || (k == K - 1 && d > c.mean_s);
        let z = if flat { 0.0 } else { (d - c.mean_s) / sigma };
        out[k] = c.weight.ln() - sigma.ln() - 0.5 * z * z;
    }
}

fn mean(xs: impl Iterator<Item = f64>) -> Option<f64> {
    let (s, n) = xs.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    (n > 0).then(|| s / n as f64)
}

/// EM on one set of durations; `init` means in order, adjacent means kept at
/// least `min_ratio` apart. Returns (classes, pooled relative spread).
fn em<const K: usize>(d: &[f64], init: [f64; K], min_ratio: f64) -> ([DurClass; K], f64) {
    let mut cls = init.map(|m| DurClass { mean_s: m, weight: 1.0 / K as f64 });
    let mut rel = 0.15;
    if d.is_empty() {
        return (cls, rel);
    }
    let mut ll = [0.0; K];
    for _ in 0..8 {
        let mut sw = [0.0f64; K];
        let mut sd = [0.0f64; K];
        let mut resp = Vec::with_capacity(d.len());
        for &x in d {
            class_ll(&cls, rel, x, &mut ll);
            let m = ll.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let mut g = ll.map(|l| (l - m).exp());
            let s: f64 = g.iter().sum();
            g.iter_mut().for_each(|v| *v /= s);
            for k in 0..K {
                sw[k] += g[k];
                sd[k] += g[k] * x;
            }
            resp.push(g);
        }
        let mut next = cls;
        for k in 0..K {
            if sw[k] >= 1.5 {
                // stay near the threshold-based start: in noise, biased
                // element gaps would otherwise drag the character-gap class down
                next[k].mean_s = (sd[k] / sw[k]).clamp(0.8 * init[k], 1.25 * init[k]);
            }
            next[k].weight = (sw[k] + 0.5) / (d.len() as f64 + 0.5 * K as f64);
        }
        if (1..K).any(|k| next[k].mean_s < min_ratio * next[k - 1].mean_s) {
            break;
        }
        let mut v = 0.0;
        for (x, g) in d.iter().zip(&resp) {
            for k in 0..K {
                // the flat tails carry no spread information
                let outer = (k == 0 && *x < next[k].mean_s) || (k == K - 1 && *x > next[k].mean_s);
                if !outer {
                    v += g[k] * ((x - next[k].mean_s) / next[k].mean_s).powi(2);
                }
            }
        }
        rel = (v / d.len() as f64).sqrt().clamp(REL_RANGE.0, REL_RANGE.1);
        cls = next;
    }
    (cls, rel)
}

impl DurationModel {
    pub fn fit(events: &[KeyEvent], est: &TimingEstimate) -> Self {
        let ev = interior(events);
        let u = est.dit_s;
        let marks: Vec<f64> = ev.iter().filter(|e| e.on).map(|e| e.dur_s).collect();
        // long pauses between overs carry no timing
        let pause = 2.5 * est.word_split_s.max(5.0 * u);
        let spaces: Vec<f64> = ev.iter().filter(|e| !e.on && e.dur_s < pause).map(|e| e.dur_s).collect();
        let dit = mean(marks.iter().copied().filter(|&d| d <= est.mark_split_s)).unwrap_or(u);
        let dah = mean(marks.iter().copied().filter(|&d| d > est.mark_split_s)).unwrap_or(3.0 * dit);
        let g1 = mean(spaces.iter().copied().filter(|&d| d <= est.char_split_s)).unwrap_or(u);
        let g3 = mean(spaces.iter().copied().filter(|&d| d > est.char_split_s && d <= est.word_split_s)).unwrap_or(3.0 * g1);
        let g7 = mean(spaces.iter().copied().filter(|&d| d > est.word_split_s)).unwrap_or(est.word_split_s.max(g3 * 1.6) * 1.3);
        let (m, rel_mark) = em(&marks, [dit, dah.max(1.6 * dit)], 1.6);
        let (s, rel_space) = em(&spaces, [g1, g3.max(1.6 * g1), g7.max(1.5 * g3.max(1.6 * g1))], 1.5);
        DurationModel { marks: m, spaces: s, rel_mark, rel_space }
    }

    pub fn mark_ll(&self, d: f64) -> [f64; 2] {
        let mut o = [0.0; 2];
        class_ll(&self.marks, self.rel_mark, d, &mut o);
        o
    }

    pub fn space_ll(&self, d: f64) -> [f64; 3] {
        let mut o = [0.0; 3];
        class_ll(&self.spaces, self.rel_space, d, &mut o);
        o
    }
}

/// Beam search settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LatticeConfig {
    /// Weight of the character prior's log-probability; 0 disables it.
    pub lm_weight: f32,
    pub beam: usize,
    /// Score penalty (nats) for a code group that is not in the table.
    pub invalid_penalty: f64,
    /// Share of uniform mixed into the prior: `P = (1 - u) P_lm + u / 38`.
    /// Keeps call signs and random groups, which the prior finds unlikely,
    /// from being "corrected" towards English.
    pub prior_uniform: f64,
}

impl Default for LatticeConfig {
    fn default() -> Self {
        Self { lm_weight: 0.0, beam: 32, invalid_penalty: 6.0, prior_uniform: 0.0 }
    }
}

const PRUNE_NATS: f64 = 9.0;
const MAX_GROUP: usize = 9;
const NONE: usize = usize::MAX;

struct Node {
    tok: Token,
    prev: usize,
}

#[derive(Clone)]
struct State {
    score: f64,
    ctx: (usize, usize),
    group: String,
    gstart: f64,
    gend: f64,
    last: usize,
    chars: bool,
}

struct Search<'a> {
    nodes: Vec<Node>,
    prior: Option<&'a Prior>,
    cfg: LatticeConfig,
}

impl Search<'_> {
    fn push(&mut self, prev: usize, tok: Token) -> usize {
        self.nodes.push(Node { tok, prev });
        self.nodes.len() - 1
    }

    fn lm(&self, ctx: (usize, usize), c: usize) -> f64 {
        match self.prior {
            Some(p) if self.cfg.lm_weight > 0.0 => {
                let lp = p.logp(ctx.0, ctx.1, c) as f64;
                let u = self.cfg.prior_uniform;
                let lp = if u > 0.0 { ((1.0 - u) * lp.exp() + u / SYMBOLS as f64).ln() } else { lp };
                self.cfg.lm_weight as f64 * lp
            }
            _ => 0.0,
        }
    }

    /// Close the current code group into a character token.
    fn flush(&mut self, s: &mut State) {
        if s.group.is_empty() {
            return;
        }
        let (text, valid) = match decode_code(&s.group) {
            Some(t) => (t, true),
            None => (UNKNOWN.to_string(), false),
        };
        let c = sym_of(&text);
        s.score += self.lm(s.ctx, c) - if valid { 0.0 } else { self.cfg.invalid_penalty };
        s.ctx = (s.ctx.1, c);
        let raw = std::mem::take(&mut s.group);
        s.last = self.push(s.last, Token { text, raw, start_s: s.gstart, end_s: s.gend });
        s.chars = true;
    }

    fn word(&mut self, s: &mut State, start_s: f64, end_s: f64) {
        if !s.chars {
            return;
        }
        s.score += self.lm(s.ctx, 0);
        s.ctx = (s.ctx.1, 0);
        s.last = self.push(s.last, Token { text: " ".into(), raw: " ".into(), start_s, end_s });
    }
}

/// Best state per (context, open group), then the `beam` best. Deterministic:
/// an ordered map, and the stable sort keeps the key order among equal
/// scores (a hash map here gave different text on each run of the same
/// input whenever scores tied).
fn keep_best(states: Vec<State>, beam: usize) -> Vec<State> {
    let mut best: BTreeMap<((usize, usize), String), State> = BTreeMap::new();
    for s in states {
        let k = (s.ctx, s.group.clone());
        match best.get(&k) {
            Some(b) if b.score >= s.score => {}
            _ => {
                best.insert(k, s);
            }
        }
    }
    let mut v: Vec<State> = best.into_values().collect();
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    v.truncate(beam.max(1));
    v
}

/// Best reading of `events` as tokens (same contract as `lookup::tokens`:
/// word breaks only between characters; the last character only once the
/// space after it reads as at least a character gap, or when `closed`).
///
/// Word gaps are left to the duration model alone. A floor tied to the
/// estimate's word threshold (0.85 of it) used to guard against collapsed
/// gap classes in noise; on held-out synthetic data it made no difference at
/// 3 dB and above, and on real contest traffic, where word gaps are often
/// 5-6 units, it merged call signs with their neighbours.
pub fn decode_lattice(events: &[KeyEvent], est: &TimingEstimate, prior: Option<&Prior>, cfg: LatticeConfig, closed: bool) -> Vec<Token> {
    let model = DurationModel::fit(events, est);
    decode_lattice_nbest(events, &model, prior, cfg, closed, 1).into_iter().next().map_or(vec![], |h| h.tokens)
}

/// One reading of the events with its score (log-likelihood plus prior).
#[derive(Debug, Clone, PartialEq)]
pub struct Hyp {
    pub score: f64,
    pub tokens: Vec<Token>,
}

/// The `n` best distinct end states of the beam, best first, read with a
/// given duration model (a streaming tail reuses the model of the last
/// full analysis). Empty when there is no mark.
pub fn decode_lattice_nbest(events: &[KeyEvent], model: &DurationModel, prior: Option<&Prior>, cfg: LatticeConfig, closed: bool, n: usize) -> Vec<Hyp> {
    let first = events.iter().position(|e| e.on).unwrap_or(events.len());
    let last = events.iter().rposition(|e| e.on).map_or(first, |i| i + 1);
    if first >= last {
        return vec![];
    }
    let mut search = Search { nodes: Vec::new(), prior, cfg };
    let mut states = vec![State { score: 0.0, ctx: (0, 0), group: String::new(), gstart: 0.0, gend: 0.0, last: NONE, chars: false }];
    for e in &events[first..last] {
        let end_s = e.start_s + e.dur_s;
        let mut next = Vec::with_capacity(states.len() * 3);
        if e.on {
            let ll = model.mark_ll(e.dur_s);
            let top = ll[0].max(ll[1]);
            for s in &states {
                for (k, &l) in ll.iter().enumerate() {
                    if l < top - PRUNE_NATS || s.group.len() >= MAX_GROUP {
                        continue;
                    }
                    let mut n = s.clone();
                    if n.group.is_empty() {
                        n.gstart = e.start_s;
                    }
                    n.group.push(if k == 0 { '.' } else { '-' });
                    n.gend = end_s;
                    n.score += l;
                    next.push(n);
                }
            }
        } else {
            let ll = model.space_ll(e.dur_s);
            let top = ll.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            for s in &states {
                for (k, &l) in ll.iter().enumerate() {
                    if l < top - PRUNE_NATS {
                        continue;
                    }
                    let mut n = s.clone();
                    n.score += l;
                    if k >= 1 {
                        search.flush(&mut n);
                    }
                    if k == 2 {
                        search.word(&mut n, e.start_s, end_s);
                    }
                    next.push(n);
                }
            }
        }
        if next.is_empty() {
            // every reading overflowed the longest code: start a new group
            next = states
                .into_iter()
                .map(|mut s| {
                    search.flush(&mut s);
                    s
                })
                .collect();
        }
        states = keep_best(next, cfg.beam);
    }
    let trailing = events.get(last).filter(|e| !e.on).map_or(0.0, |e| e.dur_s);
    let tl = model.space_ll(trailing);
    let flush_end = closed || (trailing > 0.0 && tl[0] < tl[1].max(tl[2]));
    if flush_end {
        for s in &mut states {
            search.flush(s);
        }
    }
    // best first; the stable sort keeps keep_best's deterministic order among ties
    states.sort_by(|a, b| b.score.total_cmp(&a.score));
    states
        .iter()
        .take(n.max(1))
        .map(|st| {
            let mut out = Vec::new();
            let mut i = st.last;
            while i != NONE {
                out.push(search.nodes[i].tok.clone());
                i = search.nodes[i].prev;
            }
            out.reverse();
            Hyp { score: st.score, tokens: out }
        })
        .collect()
}
