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

use morse_core::{decode_code, TableKind, WABUN_SHIFT_IN, WABUN_SHIFT_OUT};

use crate::codes::{ActiveCodes, CodeSet};
use crate::detector::KeyEvent;
use crate::lookup::{Token, UNKNOWN};
use crate::pack::{ActivePacks, Pack};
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
    /// Base cost (nats) of reading a detected event as its opposite (a
    /// noise blip as part of a gap, a fade gap as part of a mark), on top of
    /// the event's own evidence; `None` disables flips.
    pub flip_base: Option<f64>,
    /// Alphabets (language packs) to read with; empty: ITU Latin with the
    /// prior passed to the search.
    pub packs: ActivePacks,
    /// Cost (nats) of switching alphabet at a word gap.
    pub switch_penalty: f64,
    /// Code packs: a word that reads as a complete code token or matches
    /// one of their patterns (call sign, contest number) earns
    /// `code_weight` nats times the token's boost.
    pub codes: ActiveCodes,
    pub code_weight: f64,
}

impl Default for LatticeConfig {
    fn default() -> Self {
        Self {
            lm_weight: 0.0,
            beam: 32,
            invalid_penalty: 6.0,
            prior_uniform: 0.0,
            flip_base: None,
            packs: ActivePacks::default(),
            switch_penalty: 3.0,
            codes: ActiveCodes::default(),
            code_weight: 0.0,
        }
    }
}

/// Only events shorter than this many dit-class means can be flipped.
pub(crate) const FLIP_MAX_DITS: f64 = 1.6;
/// Events whose evidence against a flip exceeds this (nats) are read as
/// detected (keeps the beam small at good SNR).
const FLIP_MAX_AGAINST: f64 = 6.0;
/// Only states within this many nats of the best may take a flip.
const FLIP_BEAM_NATS: f64 = 6.0;

const PRUNE_NATS: f64 = 9.0;
const MAX_GROUP: usize = 9;
const NONE: usize = usize::MAX;

struct Node {
    tok: Token,
    alpha: u8,
    prev: usize,
}

/// An open code group: up to 16 elements, bit set = dah. Orders like the
/// string of '-' and '.' it stands for ('-' < '.', a prefix first), so the
/// beam's tie order is the same as with strings.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Code {
    len: u8,
    bits: u16,
}

impl Code {
    fn is_empty(&self) -> bool {
        self.len == 0
    }
    fn len(&self) -> usize {
        self.len as usize
    }
    fn push(&mut self, dah: bool) {
        self.bits |= (dah as u16) << self.len;
        self.len += 1;
    }
    fn dah(&self, i: usize) -> bool {
        self.bits >> i & 1 == 1
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for i in 0..self.len() {
            f.write_str(if self.dah(i) { "-" } else { "." })?;
        }
        Ok(())
    }
}

impl Ord for Code {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        for i in 0..self.len().min(o.len()) {
            // '-' sorts before '.'
            match (self.dah(i), o.dah(i)) {
                (true, false) => return std::cmp::Ordering::Less,
                (false, true) => return std::cmp::Ordering::Greater,
                _ => {}
            }
        }
        self.len.cmp(&o.len)
    }
}

impl PartialOrd for Code {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

#[derive(Clone)]
struct State {
    score: f64,
    /// Alphabet (index into the search's packs).
    alpha: u8,
    ctx: (usize, usize),
    group: Code,
    gstart: f64,
    gend: f64,
    last: usize,
    chars: bool,
    /// The run read last and not classified yet (a flipped event merges
    /// into it): on, start, duration.
    open: (bool, f64, f64),
    /// Code-token automaton state of the current word (0 without codes).
    code: u32,
}

/// One alphabet of the search: a pack, read with its own table and model
/// (the built-in `en` with the compiled prior, exactly as without packs).
struct Alpha<'a> {
    pack: &'a Pack,
    /// Prior of the built-in pack.
    prior: Option<&'a Prior>,
    builtin: bool,
}

struct Search<'a> {
    nodes: Vec<Node>,
    alphas: Vec<Alpha<'a>>,
    /// The Wabun alphabet, if active, and the one `SN` returns to.
    wabun: Option<u8>,
    home: u8,
    cfg: LatticeConfig,
    codes: Option<&'static CodeSet>,
}

impl Search<'_> {
    fn push(&mut self, prev: usize, tok: Token, alpha: u8) -> usize {
        self.nodes.push(Node { tok, alpha, prev });
        self.nodes.len() - 1
    }

    fn lm(&self, alpha: u8, ctx: (usize, usize), c: usize) -> f64 {
        if self.cfg.lm_weight <= 0.0 {
            return 0.0;
        }
        let a = &self.alphas[alpha as usize];
        let (lp, n) = match (a.builtin, &a.pack.lm, a.prior) {
            (true, _, Some(p)) => (p.logp(ctx.0, ctx.1, c) as f64, SYMBOLS),
            (false, Some(lm), _) => (lm.logp(ctx.0, ctx.1, c) as f64, lm.symbols()),
            _ => return 0.0,
        };
        let u = self.cfg.prior_uniform;
        let lp = if u > 0.0 { ((1.0 - u) * lp.exp() + u / n as f64).ln() } else { lp };
        self.cfg.lm_weight as f64 * lp
    }

    fn sym(&self, alpha: u8, text: &str) -> usize {
        let a = &self.alphas[alpha as usize];
        match (&a.pack.lm, a.builtin) {
            (Some(lm), false) => lm.sym(text),
            _ => sym_of(text),
        }
    }

    /// Close the current code group into a character token. In Wabun's
    /// presence, `DO` switches any other alphabet to Wabun and `SN` leaves it.
    fn flush(&mut self, s: &mut State) {
        if s.group.is_empty() {
            return;
        }
        let raw = s.group.to_string();
        s.group = Code::default();
        if let Some(w) = self.wabun {
            let shift = if s.alpha != w && raw == WABUN_SHIFT_IN {
                Some(("<DO>", w))
            } else if s.alpha == w && raw == WABUN_SHIFT_OUT {
                Some(("<SN>", self.home))
            } else {
                None
            };
            if let Some((text, to)) = shift {
                let tok = Token { text: text.into(), raw, start_s: s.gstart, end_s: s.gend };
                if to == w {
                    s.alpha = to;
                    s.last = self.push(s.last, tok, to);
                } else {
                    s.last = self.push(s.last, tok, s.alpha);
                    s.alpha = to;
                }
                s.ctx = (0, 0);
                s.chars = true;
                if let Some(cs) = self.codes {
                    s.code = cs.step(s.code, text);
                }
                return;
            }
        }
        let a = &self.alphas[s.alpha as usize];
        let text = if a.builtin { decode_code(&raw) } else { a.pack.table.decode(&raw) };
        let (text, valid) = match text {
            Some(t) => (t, true),
            None => (UNKNOWN.to_string(), false),
        };
        let c = self.sym(s.alpha, &text);
        s.score += self.lm(s.alpha, s.ctx, c) - if valid { 0.0 } else { self.cfg.invalid_penalty };
        s.ctx = (s.ctx.1, c);
        if let Some(cs) = self.codes {
            s.code = cs.step(s.code, &text);
        }
        s.last = self.push(s.last, Token { text, raw, start_s: s.gstart, end_s: s.gend }, s.alpha);
        s.chars = true;
    }

    /// The word the state has read since its last word break.
    fn current_word(&self, s: &State) -> String {
        let mut parts = vec![];
        let mut i = s.last;
        while i != NONE && self.nodes[i].tok.text != " " {
            parts.push(self.nodes[i].tok.text.as_str());
            i = self.nodes[i].prev;
        }
        parts.reverse();
        parts.concat()
    }

    /// A word ends: the code bonus if it is a complete token, and the
    /// automaton restarts.
    fn end_word(&self, s: &mut State) {
        if let Some(cs) = self.codes {
            if cs.accepts(s.code) {
                let b = cs.word_boost(s.code, || self.current_word(s));
                s.score += self.cfg.code_weight * b as f64;
            }
            s.code = 0;
        }
    }

    fn word(&mut self, s: &mut State, start_s: f64, end_s: f64) {
        if !s.chars {
            return;
        }
        self.end_word(s);
        s.score += self.lm(s.alpha, s.ctx, 0);
        s.ctx = (s.ctx.1, 0);
        s.last = self.push(s.last, Token { text: " ".into(), raw: " ".into(), start_s, end_s }, s.alpha);
    }

    /// The state after a word gap read in each other alphabet (not into
    /// or out of Wabun, which only its shifts switch).
    fn switches(&self, s: &State, out: &mut Vec<State>) {
        if self.alphas.len() < 2 || !s.chars {
            return;
        }
        // Wabun is entered and left by its shifts only (DO / SN), as sent
        if self.wabun == Some(s.alpha) {
            return;
        }
        for j in 0..self.alphas.len() as u8 {
            if j != s.alpha && self.wabun != Some(j) {
                let mut n = s.clone();
                n.alpha = j;
                n.ctx = (0, 0);
                n.score -= self.cfg.switch_penalty;
                out.push(n);
            }
        }
    }
}

/// Best state per (context, open group), then the `beam` best. Deterministic:
/// an ordered map, and the stable sort keeps the key order among equal
/// scores (a hash map here gave different text on each run of the same
/// input whenever scores tied).
/// (alphabet, prior context, open group, open run polarity and length in 10 us).
type StateKey = (u8, (usize, usize), Code, (bool, i64), u32);

fn keep_best(states: Vec<State>, beam: usize) -> Vec<State> {
    let mut best: BTreeMap<StateKey, State> = BTreeMap::new();
    for s in states {
        let k = (s.alpha, s.ctx, s.group, (s.open.0, (s.open.2 * 1e5).round() as i64), s.code);
        match best.get(&k) {
            Some(b) if b.score >= s.score => {}
            _ => {
                best.insert(k, s);
            }
        }
    }
    let mut v: Vec<State> = best.into_values().collect();
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    // the beam is per alphabet, so a slower-starting alphabet survives
    let mut count = [0usize; 256];
    v.retain(|s| {
        count[s.alpha as usize] += 1;
        count[s.alpha as usize] <= beam.max(1)
    });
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
    /// Alphabet of each token: an index into `LatticeConfig::packs`
    /// (0 = the built-in `en` when no packs are set).
    pub alphas: Vec<u8>,
}

/// The `n` best distinct end states of the beam, best first, read with a
/// given duration model (a streaming tail reuses the model of the last
/// full analysis). Empty when there is no mark.
pub fn decode_lattice_nbest(events: &[KeyEvent], model: &DurationModel, prior: Option<&Prior>, cfg: LatticeConfig, closed: bool, n: usize) -> Vec<Hyp> {
    decode_lattice_soft(events, None, model, prior, cfg, closed, n)
}

/// `decode_lattice_nbest` with per-event evidence from the soft detector
/// (`evidence[i]` > 0: event `i` looks like key down, in nats). With
/// `cfg.flip_base`, a short event can be read as its opposite for
/// `flip_base` plus its evidence against the flip: a weak blip in a gap
/// joins the gap, a weak dip inside a fading mark joins the mark.
pub fn decode_lattice_soft(events: &[KeyEvent], evidence: Option<&[f32]>, model: &DurationModel, prior: Option<&Prior>, cfg: LatticeConfig, closed: bool, n: usize) -> Vec<Hyp> {
    let first = events.iter().position(|e| e.on).unwrap_or(events.len());
    let last = events.iter().rposition(|e| e.on).map_or(first, |i| i + 1);
    if first >= last {
        return vec![];
    }
    let packs = cfg.packs.packs();
    let alphas: Vec<Alpha> = packs.iter().map(|p| Alpha { pack: p, prior, builtin: p.is_builtin() }).collect();
    let wabun = packs.iter().position(|p| p.kind() == TableKind::Wabun).map(|i| i as u8);
    let home = packs.iter().position(|p| p.kind() != TableKind::Wabun).unwrap_or(0) as u8;
    let codes = if cfg.code_weight != 0.0 { cfg.codes.set() } else { None };
    let mut search = Search { nodes: Vec::new(), alphas, wabun, home, cfg, codes };
    let e0 = events[first];
    let states: Vec<State> = (0..search.alphas.len() as u8)
        .map(|alpha| State {
            score: 0.0,
            alpha,
            ctx: (0, 0),
            group: Code::default(),
            gstart: 0.0,
            gend: 0.0,
            last: NONE,
            chars: false,
            open: (true, e0.start_s, e0.dur_s),
            code: 0,
        })
        .collect();
    let mut states = states;
    let max_flip = FLIP_MAX_DITS * model.marks[0].mean_s;
    // close each state's open run into its readings; the new open run is `then`
    let close = |search: &mut Search, states: &[State], then: Option<(bool, f64, f64)>, out: &mut Vec<State>| {
        for s in states {
            let (on, start_s, dur_s) = s.open;
            let end_s = start_s + dur_s;
            if on {
                let ll = model.mark_ll(dur_s);
                let top = ll[0].max(ll[1]);
                for (k, &l) in ll.iter().enumerate() {
                    if l < top - PRUNE_NATS || s.group.len() >= MAX_GROUP {
                        continue;
                    }
                    let mut n = s.clone();
                    if n.group.is_empty() {
                        n.gstart = start_s;
                    }
                    n.group.push(k == 1);
                    n.gend = end_s;
                    n.score += l;
                    if let Some(t) = then {
                        n.open = t;
                    }
                    out.push(n);
                }
            } else {
                let ll = model.space_ll(dur_s);
                let top = ll.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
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
                        search.word(&mut n, start_s, end_s);
                    }
                    if let Some(t) = then {
                        n.open = t;
                    }
                    if k == 2 {
                        search.switches(&n, out);
                    }
                    out.push(n);
                }
            }
        }
    };
    for (i, e) in events.iter().enumerate().take(last).skip(first + 1) {
        let mut next = Vec::with_capacity(states.len() * 4);
        // read as detected: the open run (opposite polarity) is classified
        let (same, other): (Vec<State>, Vec<State>) = states.iter().cloned().partition(|s| s.open.0 == e.on);
        close(&mut search, &other, Some((e.on, e.start_s, e.dur_s)), &mut next);
        for mut s in same {
            // after a flip the open run already has this polarity
            s.open.2 += e.dur_s;
            next.push(s);
        }
        // read as the opposite: joins the open run (not the last mark)
        if let (Some(base), Some(ev)) = (cfg.flip_base, evidence) {
            if i + 1 < last && e.dur_s < max_flip {
                let against = if e.on { ev[i] } else { -ev[i] }.max(0.0) as f64; // NaN (long event) -> 0
                let flippable = if against < FLIP_MAX_AGAINST { states.as_slice() } else { &[] };
                // states are best first: only those near the best may flip
                let floor = flippable.first().map_or(0.0, |s| s.score) - FLIP_BEAM_NATS;
                for s in flippable.iter().filter(|s| s.open.0 != e.on && s.score >= floor) {
                    let mut f = s.clone();
                    f.open.2 += e.dur_s;
                    f.score -= base + against;
                    next.push(f);
                }
            }
        }
        if next.is_empty() {
            // every reading overflowed the longest code: start a new group
            next = states
                .into_iter()
                .map(|mut s| {
                    search.flush(&mut s);
                    s.open = (e.on, e.start_s, e.dur_s);
                    s
                })
                .collect();
        }
        states = keep_best(next, cfg.beam);
    }
    // the last mark
    let mut next = Vec::with_capacity(states.len() * 2);
    close(&mut search, &states, None, &mut next);
    if next.is_empty() {
        next = states
            .into_iter()
            .map(|mut s| {
                search.flush(&mut s);
                s
            })
            .collect();
    }
    let mut states = keep_best(next, cfg.beam);
    let trailing = events.get(last).filter(|e| !e.on).map_or(0.0, |e| e.dur_s);
    let tl = model.space_ll(trailing);
    let flush_end = closed || (trailing > 0.0 && tl[0] < tl[1].max(tl[2]));
    if flush_end {
        for s in &mut states {
            search.flush(s);
        }
    }
    if closed {
        for s in &mut states {
            search.end_word(s);
        }
    }
    // best first; the stable sort keeps keep_best's deterministic order among ties
    states.sort_by(|a, b| b.score.total_cmp(&a.score));
    states
        .iter()
        .take(n.max(1))
        .map(|st| {
            let mut out = Vec::new();
            let mut alphas = Vec::new();
            let mut i = st.last;
            while i != NONE {
                out.push(search.nodes[i].tok.clone());
                alphas.push(search.nodes[i].alpha);
                i = search.nodes[i].prev;
            }
            out.reverse();
            alphas.reverse();
            Hyp { score: st.score, tokens: out, alphas }
        })
        .collect()
}
