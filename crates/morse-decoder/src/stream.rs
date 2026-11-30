//! Streaming decoder: PCM in chunks, `partial` / `revise` / `final` / `meta`
//! events out.
//!
//! Work happens on a fixed grid of `analysis_hop_s` in stream time, inside
//! `push`, so the event sequence does not depend on chunk sizes or on when
//! the host polls. `poll` only drains the queue.
//!
//! Host contract: keep `final_text` and a map `seg -> text` of non-final
//! segments; display `final_text + map values in seg order`. `partial` adds
//! a segment, `revise` replaces its text (empty = removed), `final` removes
//! it from the map and appends its text to `final_text`.

use serde::{Deserialize, Serialize};

use crate::frontend::{Baseband, Carrier, CarrierSearch, Mixer};
use crate::lookup::Token;
use crate::pipeline::{analyse, read_tokens};
use crate::timing::TimingEstimate;
use crate::types::{DecoderConfig, Status};

/// Raw PCM kept for re-acquisition, seconds.
const RAW_KEEP_S: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamConfig {
    pub decoder: DecoderConfig,
    /// Baseband look-back kept for re-analysis, seconds.
    pub history_s: f64,
    /// Stream time between analyses, seconds.
    pub analysis_hop_s: f64,
    /// Audio needed before the carrier may lock, seconds.
    pub min_acquire_s: f64,
    /// Time constant of the carrier search while acquiring, seconds.
    pub carrier_forget_s: f64,
    /// Complete words that must follow a segment before it is final.
    pub final_lookahead_words: usize,
    /// Segments older than this are final regardless of look-ahead, seconds.
    pub max_partial_s: f64,
    /// Silence after which everything is final and the model resets, seconds.
    pub reset_silence_s: f64,
    /// Below this many marks the speed search starts cold every analysis.
    pub cold_marks: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            decoder: DecoderConfig::default(),
            history_s: 30.0,
            analysis_hop_s: 0.05,
            min_acquire_s: 0.5,
            carrier_forget_s: 4.0,
            final_lookahead_words: 1,
            max_partial_s: 10.0,
            reset_silence_s: 5.0,
            cold_marks: 30,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StreamEvent {
    Partial { seg: u64, text: String, raw: String, start_s: f64, end_s: f64 },
    Revise { seg: u64, text: String, raw: String },
    Final { seg: u64, text: String, raw: String },
    Meta { status: Status, carrier_hz: Option<f32>, wpm: Option<f32>, snr_db: Option<f32> },
}

/// Buffer sizes, for tests and monitoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamStats {
    pub raw_len: usize,
    pub baseband_len: usize,
    pub shown: usize,
}

#[derive(Debug, Clone)]
struct Seg {
    id: u64,
    tok: Token,
}

struct Locked {
    carrier: Carrier,
    mixer: Mixer,
    bb: Baseband,
    est: Option<TimingEstimate>,
    misfit: f32,
    marks: usize,
    /// End of the last mark seen in a confident analysis (or the lock time).
    active_t: f64,
}

pub struct StreamDecoder {
    sr: u32,
    cfg: StreamConfig,
    hop: u64,
    /// Samples pushed since the start of the stream.
    n: u64,
    // acquisition
    search: CarrierSearch,
    /// Fixed carrier (band view): no search, lock as soon as audio arrives.
    pin: Option<f32>,
    raw: Vec<f32>,
    raw_start: u64,
    since_reset: u64,
    locked: Option<Locked>,
    // output
    final_t: f64,
    shown: Vec<Seg>,
    next_id: u64,
    final_text: String,
    last_meta: Option<(Status, Option<f32>, Option<f32>)>,
    pending: Vec<StreamEvent>,
    sep_pending: bool,
}

impl StreamDecoder {
    pub fn new(sr: u32, cfg: StreamConfig) -> Self {
        let sr = sr.max(1);
        Self {
            sr,
            cfg,
            hop: ((cfg.analysis_hop_s * sr as f64).round() as u64).max(1),
            n: 0,
            search: CarrierSearch::new(sr, Some(cfg.carrier_forget_s)),
            pin: None,
            raw: Vec::new(),
            raw_start: 0,
            since_reset: 0,
            locked: None,
            final_t: f64::NEG_INFINITY,
            shown: Vec::new(),
            next_id: 0,
            final_text: String::new(),
            last_meta: None,
            pending: Vec::new(),
            sep_pending: false,
        }
    }

    /// A decoder fixed to one carrier, for a band view where a scanner
    /// (`CarrierSearch::peaks`) finds the stations and each gets its own
    /// decoder. Silence and noise produce no text, as with `new`.
    pub fn pinned(sr: u32, cfg: StreamConfig, freq_hz: f32) -> Self {
        Self { pin: Some(freq_hz), ..Self::new(sr, cfg) }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sr
    }

    fn now(&self) -> f64 {
        self.n as f64 / self.sr as f64
    }

    /// Feed mono samples at the decoder's sample rate.
    pub fn push(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            let to_tick = (self.hop - self.n % self.hop) as usize;
            let take = to_tick.min(samples.len());
            self.ingest(&samples[..take]);
            samples = &samples[take..];
            if self.n.is_multiple_of(self.hop) {
                self.tick();
            }
        }
    }

    /// Events produced since the last call.
    pub fn poll(&mut self) -> Vec<StreamEvent> {
        std::mem::take(&mut self.pending)
    }

    /// End of input: finalise everything and reset (stream time continues).
    pub fn flush(&mut self) -> Vec<StreamEvent> {
        if self.locked.is_none() {
            self.try_lock(true);
        }
        if self.locked.is_some() {
            self.update(true);
        }
        self.reset(true);
        self.poll()
    }

    /// Final text followed by the current partial text.
    pub fn text(&self) -> String {
        let mut s = self.final_text.clone();
        self.shown.iter().for_each(|g| s.push_str(&g.tok.text));
        s
    }

    pub fn final_text(&self) -> &str {
        &self.final_text
    }

    pub fn stats(&self) -> StreamStats {
        StreamStats { raw_len: self.raw.len(), baseband_len: self.locked.as_ref().map_or(0, |l| l.bb.values.len()), shown: self.shown.len() }
    }

    fn ingest(&mut self, s: &[f32]) {
        self.n += s.len() as u64;
        self.since_reset += s.len() as u64;
        match &mut self.locked {
            Some(l) => l.mixer.push(s, &mut l.bb.values),
            None if self.pin.is_none() => self.search.push(s),
            None => {}
        }
        // raw ring: warm-up audio for a retroactive decode, also kept while
        // locked so a reset can re-acquire without losing the recent seconds
        self.raw.extend_from_slice(s);
        let cap = (RAW_KEEP_S * self.sr as f64) as usize;
        if self.raw.len() > cap + self.hop as usize {
            let d = self.raw.len() - cap;
            self.raw.drain(..d);
            self.raw_start += d as u64;
        }
    }

    fn tick(&mut self) {
        if self.locked.is_none() {
            self.try_lock(false);
        }
        if self.locked.is_none() {
            return;
        }
        self.update(false);
        let l = self.locked.as_ref().expect("locked");
        if self.now() - l.active_t > self.cfg.reset_silence_s {
            self.update(true);
            self.reset(false);
            return;
        }
        self.trim();
    }

    fn try_lock(&mut self, at_end: bool) {
        if !at_end && (self.since_reset as f64) < self.cfg.min_acquire_s * self.sr as f64 {
            return;
        }
        let found = match self.pin {
            Some(f) => Some(Carrier { freq_hz: f, peak_db: f32::NAN, threshold_db: f32::NAN }),
            None => self.search.current(self.cfg.decoder.min_peak_db).filter(|c| c.present()),
        };
        let Some(c) = found else {
            return;
        };
        let mut mixer = Mixer::new(self.sr, c.freq_hz);
        let mut values = Vec::with_capacity((self.cfg.history_s * 1000.0) as usize + 1024);
        mixer.push(&self.raw, &mut values);
        let bb = Baseband { rate_hz: Mixer::rate_hz(self.sr), start_s: self.raw_start as f64 / self.sr as f64, values };
        self.locked = Some(Locked { carrier: c, mixer, bb, est: None, misfit: f32::INFINITY, marks: 0, active_t: self.now() });
    }

    /// Re-analyse the history, diff against shown segments, finalise.
    fn update(&mut self, closed: bool) {
        let now = self.now();
        let cfg = self.cfg;
        let l = self.locked.as_mut().expect("locked");
        let warm = l.est.filter(|_| l.marks >= cfg.cold_marks && l.misfit <= cfg.decoder.max_misfit);
        let Some(a) = analyse(&l.bb, &cfg.decoder, warm, !closed) else {
            return;
        };
        l.marks = a.events.iter().filter(|e| e.on).count();
        l.est = Some(a.est);
        l.misfit = a.misfit;
        let confident = a.misfit <= cfg.decoder.max_misfit && l.marks > 0;
        if confident {
            if let Some(e) = a.events.iter().rev().find(|e| e.on) {
                l.active_t = l.active_t.max(e.start_s + e.dur_s);
            }
        }
        let status = if confident { Status::Ok } else { Status::LowConfidence };
        let (carrier_hz, snr_db, wpm) = (l.carrier.freq_hz, l.carrier.peak_db, a.est.wpm);
        self.meta(status, Some(carrier_hz), Some(wpm), Some(snr_db));
        if confident {
            // a mark cut by the start of the history window is not a character
            let cut = a.events.first().filter(|e| e.on).map(|e| e.start_s);
            let final_t = self.final_t;
            let fresh: Vec<Token> = read_tokens(&a, &cfg.decoder, closed)
                .into_iter()
                .filter(|t| 0.5 * (t.start_s + t.end_s) > final_t && cut.is_none_or(|c| (t.start_s - c).abs() > 1e-9))
                .collect();
            self.diff(fresh);
        }
        if !confident {
            if closed {
                // nothing confirms the unconfirmed partials: retract them
                for seg in self.shown.drain(..) {
                    self.pending.push(StreamEvent::Revise { seg: seg.id, text: String::new(), raw: String::new() });
                }
            }
            return;
        }
        let mature = self.locked.as_ref().is_some_and(|l| l.marks >= cfg.cold_marks);
        self.finalise(closed, mature, now);
    }

    fn diff(&mut self, fresh: Vec<Token>) {
        let common = self.shown.len().min(fresh.len());
        for (seg, tok) in self.shown.iter_mut().zip(&fresh) {
            if seg.tok.text != tok.text || seg.tok.raw != tok.raw {
                self.pending.push(StreamEvent::Revise { seg: seg.id, text: tok.text.clone(), raw: tok.raw.clone() });
            }
            seg.tok = tok.clone();
        }
        for seg in self.shown.drain(common..) {
            self.pending.push(StreamEvent::Revise { seg: seg.id, text: String::new(), raw: String::new() });
        }
        if fresh.len() > common && self.sep_pending {
            // new message after a reset: separate it from the earlier text
            self.sep_pending = false;
            if !self.final_text.is_empty() && !self.final_text.ends_with(' ') {
                let id = self.next_id;
                self.next_id += 1;
                self.final_text.push(' ');
                self.pending.push(StreamEvent::Final { seg: id, text: " ".into(), raw: " ".into() });
            }
        }
        for tok in fresh.into_iter().skip(common) {
            let id = self.next_id;
            self.next_id += 1;
            self.pending.push(StreamEvent::Partial { seg: id, text: tok.text.clone(), raw: tok.raw.clone(), start_s: tok.start_s, end_s: tok.end_s });
            self.shown.push(Seg { id, tok });
        }
    }

    /// Look-ahead finalisation waits for a `mature` estimate (enough marks);
    /// age and end of input finalise regardless.
    fn finalise(&mut self, closed: bool, mature: bool, now: f64) {
        let mut upto = 0; // number of leading segments to finalise
        if closed {
            upto = self.shown.len();
        } else {
            let breaks: Vec<usize> = self.shown.iter().enumerate().filter(|(_, s)| s.tok.text == " ").map(|(i, _)| i).collect();
            if mature && breaks.len() > self.cfg.final_lookahead_words {
                upto = breaks[breaks.len() - 1 - self.cfg.final_lookahead_words] + 1;
            }
            while upto < self.shown.len() && self.shown[upto].tok.start_s < now - self.cfg.max_partial_s {
                upto += 1;
            }
        }
        for seg in self.shown.drain(..upto) {
            self.final_t = seg.tok.end_s;
            self.final_text.push_str(&seg.tok.text);
            self.pending.push(StreamEvent::Final { seg: seg.id, text: seg.tok.text, raw: seg.tok.raw });
        }
    }

    fn trim(&mut self) {
        let l = self.locked.as_mut().expect("locked");
        let keep = (self.cfg.history_s * l.bb.rate_hz) as usize;
        if l.bb.values.len() > keep {
            let d = l.bb.values.len() - keep;
            l.bb.values.drain(..d);
            l.bb.start_s += d as f64 / l.bb.rate_hz;
        }
    }

    fn meta(&mut self, status: Status, carrier_hz: Option<f32>, wpm: Option<f32>, snr_db: Option<f32>) {
        let changed = match self.last_meta {
            None => true,
            Some((s, c, w)) => {
                let moved = |a: Option<f32>, b: Option<f32>, tol: f32| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() > tol,
                    (a, b) => a.is_some() != b.is_some(),
                };
                s != status || moved(c, carrier_hz, 2.0) || moved(w, wpm, 1.0)
            }
        };
        if changed {
            self.last_meta = Some((status, carrier_hz, wpm));
            self.pending.push(StreamEvent::Meta { status, carrier_hz, wpm, snr_db });
        }
    }

    /// Back to acquisition; final text and segment ids carry on. Raw audio
    /// after the last confident mark (or after a false lock) is re-searched,
    /// so a signal that started meanwhile is decoded retroactively. Text
    /// before `final_t` is never emitted twice.
    fn reset(&mut self, end_of_input: bool) {
        let keep_from = match self.locked.take() {
            Some(l) => {
                self.sep_pending = true;
                self.meta(Status::NoSignal, None, None, None);
                // 2 s margin: a new station may have started while the old
                // channel still looked active; final text is never repeated
                ((l.active_t - 2.0).max(0.0) * self.sr as f64) as u64
            }
            None => self.raw_start,
        };
        let drop = if end_of_input { self.raw.len() } else { (keep_from.saturating_sub(self.raw_start) as usize).min(self.raw.len()) };
        self.raw.drain(..drop);
        self.raw_start += drop as u64;
        self.search.reset();
        if self.pin.is_none() {
            self.search.push(&self.raw);
        }
        self.since_reset = self.raw.len() as u64;
        if end_of_input {
            self.final_t = self.now();
        }
    }
}
