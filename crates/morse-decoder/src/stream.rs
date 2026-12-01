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

use crate::frontend::{carrier_offset, envelope_bb_k, Baseband, Carrier, CarrierSearch, Envelope, Mixer};
use crate::detector::{event_evidence, soft_levels, soft_window_s, SoftLevels};
use crate::lattice::{decode_lattice_soft, DurationModel, FLIP_MAX_DITS};
use crate::lookup::{tokens, Token};
use crate::pipeline::{analyse, evidence_for, non_morse_verdict, DetectorParams};
use crate::prior::Prior;
use crate::timing::TimingEstimate;
use crate::types::{DecoderConfig, Status};

/// Hypotheses compared before a segment is final.
/// Every this many full analyses a cold speed search checks the warm one.
const COLD_CHECK_EVERY: u64 = 3;
/// For this long after a lock every full analysis also runs a cold search.
const YOUNG_S: f64 = 20.0;
/// A lock younger than this may switch to a stronger carrier, seconds.
const SWITCH_WINDOW_S: f64 = 10.0;
/// How much stronger, dB.
const SWITCH_DB: f32 = 3.0;
/// Full analyses between two non-Morse checks.
const NON_MORSE_EVERY: u64 = 4;
/// Sure marks the stream's non-Morse gate needs for a verdict.
const STREAM_GATE_MARKS: usize = 40;
const AGREE_HYPS: usize = 4;
/// Only hypotheses within this many nats of the best must agree.
const AGREE_NATS: f64 = 6.0;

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
    /// Stream time between full re-analyses of the history (speed, levels,
    /// duration model), seconds. In between, each hop re-reads only the
    /// tail since the last final segment, with those settings.
    pub full_every_s: f64,
    /// Final segments need the beam's top hypotheses (within a margin) to
    /// agree on them, besides the look-ahead.
    pub final_needs_agreement: bool,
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
            full_every_s: 2.0,
            final_needs_agreement: true,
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
    /// A final word recognised by the active code packs, with its meaning.
    Code { token: crate::codes::TokenInfo },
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
    /// Settings of the last full analysis; `None` before the first.
    full: Option<Full>,
    /// Stream time of the last full analysis.
    full_t: f64,
    /// Full analyses so far.
    fulls: u64,
    /// Last verdict of the non-Morse gate.
    non_morse: Option<bool>,
    morse_votes: u32,
    /// Another carrier may still take over (no final yet, young lock).
    switchable: bool,
    /// Current mixing frequency (follows drift) and when it last moved.
    freq: f32,
    retune_t: f64,
    /// Stream time of the lock.
    lock_t: f64,
    /// The last two full analyses agreed on the speed.
    stable: bool,
    /// Envelope of `bb` with `full.det`'s smoothing, same indexing as
    /// `bb.values`; entries below `env_valid` no longer depend on new input.
    env: Vec<f32>,
    env_valid: usize,
    env_smooth: (f32, usize),
}

#[derive(Clone)]
struct Full {
    det: DetectorParams,
    model: DurationModel,
    confident: bool,
    /// Soft detector levels over the history and their start time (with
    /// `soft_flips`); computed once the envelope cache is refreshed.
    levels: Option<(SoftLevels, f64)>,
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
    /// Start and end of the final word being collected (code packs).
    word_t: Option<(f64, f64)>,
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
            word_t: None,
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
            Some(l) => {
                l.mixer.push(s, &mut l.bb.values);
                if l.switchable {
                    self.search.push(s);
                }
            }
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
        if self.maybe_switch() {
            return;
        }
        let l = self.locked.as_ref().expect("locked");
        if self.now() - l.active_t > self.cfg.reset_silence_s && !self.keying_now() {
            self.update(true);
            self.reset(false);
            return;
        }
        self.trim();
    }

    /// A mark that began within the last few dits is still down at the end
    /// of the input: the onset of the next over. A silence reset now would
    /// close it as a short mark (a spurious `E`, or `T` split from its
    /// word), so the reset waits until the mark ends (and counts as
    /// activity) or has lasted too long to be one (a steady carrier).
    fn keying_now(&mut self) -> bool {
        let now = self.now();
        let Some(l) = self.locked.as_mut() else {
            return false;
        };
        let (Some(est), Some(det)) = (l.est, l.full.as_ref().filter(|f| f.confident).map(|f| f.det)) else {
            return false;
        };
        Self::refresh_envelope(l);
        let recent = (8.0 * est.dit_s).max(0.5);
        let rate = l.bb.rate_hz;
        let ts = l.env.len().saturating_sub(((recent + 0.5) * rate) as usize);
        let env = Envelope { rate_hz: rate as f32, values: l.env[ts..].to_vec() };
        let ev = det.events(&env, l.bb.start_s + ts as f64 / rate);
        ev.last().is_some_and(|e| e.on && e.start_s >= now - recent)
    }

    /// Early in a lock, before anything is final, a carrier that has become
    /// clearly stronger than the locked one (3 dB in the running spectrum,
    /// another channel) takes over: the first carrier heard is not always
    /// the wanted one (a fading station next to steady QRM). The recent raw
    /// audio is re-decoded on the new carrier; shown partials are retracted.
    fn maybe_switch(&mut self) -> bool {
        let now = self.now();
        let min_peak = self.cfg.decoder.min_peak_db;
        let Some(l) = self.locked.as_mut() else {
            return false;
        };
        if !l.switchable {
            return false;
        }
        if now - l.lock_t > SWITCH_WINDOW_S {
            l.switchable = false;
            return false;
        }
        let Some(c) = self.search.current(min_peak).filter(|c| c.present()) else {
            return false;
        };
        let ours = self.search.level_db_at(l.freq).unwrap_or(f32::NEG_INFINITY);
        if (c.freq_hz - l.freq).abs() < crate::channels::MIN_CHANNEL_SPACING_HZ || c.peak_db < ours + SWITCH_DB {
            return false;
        }
        for seg in self.shown.drain(..) {
            self.pending.push(StreamEvent::Revise { seg: seg.id, text: String::new(), raw: String::new() });
        }
        self.locked = None;
        self.try_lock(true);
        self.locked.is_none()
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
        self.locked = Some(Locked {
            carrier: c,
            mixer,
            bb,
            est: None,
            misfit: f32::INFINITY,
            marks: 0,
            active_t: self.now(),
            full: None,
            full_t: f64::NEG_INFINITY,
            fulls: 0,
            freq: c.freq_hz,
            switchable: self.pin.is_none(),
            non_morse: None,
            morse_votes: 0,
            retune_t: self.now(),
            lock_t: self.now(),
            stable: false,
            env: Vec::new(),
            env_valid: 0,
            env_smooth: (0.0, 0),
        });
    }

    /// Full re-analysis of the history: speed, detector levels and duration
    /// model. Returns false when there is no keying.
    fn full_analysis(&mut self, closed: bool) -> bool {
        let now = self.now();
        let cfg = self.cfg;
        let l = self.locked.as_mut().expect("locked");
        let warm = l.est.filter(|_| l.marks >= cfg.cold_marks && l.misfit <= cfg.decoder.max_misfit);
        // evidence is computed per hop on the tail, not here; the M12 net
        // is batch-only (the tail re-read has no neural path yet)
        let acfg = DecoderConfig { soft_flips: false, neural: false, ..cfg.decoder };
        let Some(mut a) = analyse(&l.bb, &acfg, warm, !closed) else {
            return false;
        };
        // a warm start can stay in a wrong speed (e.g. a noise reading at
        // 60 WPM): every few full analyses, and at the end, a cold search
        // runs too and the better timing fit wins
        l.fulls += 1;
        let young = now - l.lock_t < YOUNG_S;
        if warm.is_some() && (closed || young || l.fulls.is_multiple_of(COLD_CHECK_EVERY)) {
            if let Some(c) = analyse(&l.bb, &acfg, None, !closed) {
                if c.misfit < a.misfit {
                    a = c;
                }
            }
        }
        l.full_t = now;
        // the speed must hold across two full analyses before anything is final
        l.stable = l.est.is_some_and(|e| (a.est.dit_s / e.dit_s - 1.0).abs() < 0.1);
        l.marks = a.events.iter().filter(|e| e.on).count();
        l.est = Some(a.est);
        l.misfit = a.misfit;
        let mut confident = a.misfit <= cfg.decoder.max_misfit && l.marks > 0;
        if confident && cfg.decoder.non_morse_gate {
            // the keying's kind does not change quickly: check every few full analyses
            // a "not Morse" verdict sticks for the lock; finals wait for two
            // "Morse" verdicts in a row (the feature is noisy near its threshold)
            if l.non_morse != Some(true) && (l.morse_votes < 2 || l.fulls.is_multiple_of(NON_MORSE_EVERY)) {
                a.evidence = evidence_for(&l.bb, &a.events, &a.det, &a.est);
                match non_morse_verdict(&a, STREAM_GATE_MARKS) {
                    Some(true) => l.non_morse = Some(true),
                    Some(false) => {
                        l.non_morse = Some(false);
                        l.morse_votes += 1;
                    }
                    None => l.morse_votes = 0,
                }
            }
            confident = l.non_morse != Some(true);
        }
        if confident {
            if let Some(e) = a.events.iter().rev().find(|e| e.on) {
                l.active_t = l.active_t.max(e.start_s + e.dur_s);
            }
        }
        if cfg.decoder.track_drift && self.pin.is_none() && now - l.retune_t >= 1.0 {
            // follow drift: re-centre the mixer on the carrier of the last
            // second (all of it mixed since the previous re-centring)
            if let Some(off) = carrier_offset(&l.bb.values, l.bb.rate_hz).filter(|o| o.abs() >= 1.0) {
                l.freq += off.clamp(-10.0, 10.0);
                l.mixer.set_freq(self.sr, l.freq);
                l.retune_t = now;
            }
        }
        let model = DurationModel::fit(&a.events, &a.est);
        l.full = Some(Full { det: a.det, model, confident, levels: None });
        if cfg.decoder.soft_flips {
            Self::refresh_envelope(l);
            let env = Envelope { rate_hz: l.bb.rate_hz as f32, values: l.env.clone() };
            let lv = soft_levels(&env, soft_window_s(Some(&a.est)));
            l.full.as_mut().expect("just set").levels = Some((lv, l.bb.start_s));
        }
        true
    }

    /// Bring the cached envelope up to date with the baseband (only the
    /// samples that new input can still change are recomputed).
    fn refresh_envelope(l: &mut Locked) {
        let det = l.full.as_ref().expect("full analysis").det;
        if l.env_smooth != (det.smooth_s, det.stages) {
            l.env.clear();
            l.env_valid = 0;
            l.env_smooth = (det.smooth_s, det.stages);
        }
        let n = l.bb.values.len();
        let len = ((det.smooth_s as f64 * l.bb.rate_hz / (det.stages.max(1) as f64).sqrt()).round() as usize).max(1);
        let margin = det.stages.max(1) * len + 1;
        let from = l.env_valid.min(n);
        let a = from.saturating_sub(margin);
        let part = Baseband { rate_hz: l.bb.rate_hz, start_s: 0.0, values: l.bb.values[a..].to_vec() };
        let e = envelope_bb_k(&part, det.smooth_s, det.stages);
        l.env.truncate(from);
        l.env.extend_from_slice(&e.values[from - a..]);
        l.env_valid = n.saturating_sub(margin);
    }

    /// Re-read the tail since the last final segment (plus context) with
    /// the settings of the last full analysis; a full analysis runs every
    /// `full_every_s`, while the model is cold, and at the end. Diff against
    /// the shown segments and finalise.
    fn update(&mut self, closed: bool) {
        let now = self.now();
        let cfg = self.cfg;
        let need_full = {
            let l = self.locked.as_ref().expect("locked");
            closed || l.full.is_none() || l.marks < cfg.cold_marks || now - l.full_t >= cfg.full_every_s - 1e-9
        };
        if need_full && !self.full_analysis(closed) {
            return;
        }
        let final_t = self.final_t;
        let l = self.locked.as_mut().expect("locked");
        let Some(est) = l.est else {
            return;
        };
        let full = l.full.clone().expect("full analysis");
        let (status, carrier_hz, snr_db, wpm) = (if full.confident { Status::Ok } else { Status::LowConfidence }, l.freq, l.carrier.peak_db, est.wpm);
        if !full.confident {
            self.meta(status, Some(carrier_hz), Some(wpm), Some(snr_db));
            if closed {
                // nothing confirms the unconfirmed partials: retract them
                for seg in self.shown.drain(..) {
                    self.pending.push(StreamEvent::Revise { seg: seg.id, text: String::new(), raw: String::new() });
                }
            }
            return;
        }
        Self::refresh_envelope(l);
        let rate = l.bb.rate_hz;
        let ctx = (20.0 * est.dit_s).max(0.3);
        let ts = if final_t.is_finite() { (((final_t - ctx - l.bb.start_s) * rate).floor().max(0.0) as usize).min(l.env.len()) } else { 0 };
        let env = Envelope { rate_hz: rate as f32, values: l.env[ts..].to_vec() };
        let env_t0 = l.bb.start_s + ts as f64 / rate;
        let events = full.det.events(&env, env_t0);
        if let Some(e) = events.iter().rev().find(|e| e.on) {
            if e.start_s + e.dur_s < now - 1e-3 || closed {
                l.active_t = l.active_t.max(e.start_s + e.dur_s);
            }
        }
        self.meta(status, Some(carrier_hz), Some(wpm), Some(snr_db));
        // a mark cut by the start of the window is not a character
        let cut = events.first().filter(|e| e.on).map(|e| e.start_s);
        let keep = |t: &Token| 0.5 * (t.start_s + t.end_s) > final_t && cut.is_none_or(|c| (t.start_s - c).abs() > 1e-9);
        let hyps: Vec<Vec<Token>> = if cfg.decoder.lattice {
            let lc = cfg.decoder.lattice_config();
            let evidence = full.levels.as_ref().map(|(lv, lv_t0)| event_evidence(&events, &env, env_t0, lv, *lv_t0, full.det.smooth_s, FLIP_MAX_DITS * est.dit_s * 1.5));
            let nb = decode_lattice_soft(&events, evidence.as_deref(), &full.model, Prior::builtin(), lc, closed, AGREE_HYPS);
            let best = nb.first().map_or(0.0, |h| h.score);
            nb.into_iter().filter(|h| h.score >= best - AGREE_NATS).map(|h| h.tokens.into_iter().filter(keep).collect()).collect()
        } else {
            vec![tokens(&events, &est, closed).into_iter().filter(keep).collect()]
        };
        let fresh = hyps.first().cloned().unwrap_or_default();
        // leading tokens on which every close hypothesis agrees
        let same = |a: &Token, b: &Token| a.text == b.text && a.raw == b.raw && (a.start_s - b.start_s).abs() < 1e-6;
        let agree = if cfg.final_needs_agreement { hyps.iter().skip(1).map(|h| fresh.iter().zip(h).take_while(|(a, b)| same(a, b)).count()).min().unwrap_or(fresh.len()) } else { fresh.len() };
        self.diff(fresh);
        // nothing is final before the non-Morse gate has a verdict
        let mature = self.locked.as_ref().is_some_and(|l| l.marks >= cfg.cold_marks && l.stable && (!cfg.decoder.non_morse_gate || l.non_morse == Some(false) && l.morse_votes >= 2 || l.non_morse.is_none() && now - l.lock_t >= 0.8 * cfg.history_s));
        // age finalises too, but not while the non-Morse gate has no verdict
        let young = |l: &Locked| now - l.lock_t < 0.8 * cfg.history_s;
        let gated = cfg.decoder.non_morse_gate && self.locked.as_ref().is_some_and(|l| l.morse_votes < 2 && young(l));
        self.finalise(closed, mature, now, agree, gated);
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
                self.code_word();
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
    fn finalise(&mut self, closed: bool, mature: bool, now: f64, agree: usize, hold: bool) {
        let mut upto = 0; // number of leading segments to finalise
        if closed {
            upto = self.shown.len();
        } else {
            let breaks: Vec<usize> = self.shown.iter().enumerate().filter(|(_, s)| s.tok.text == " ").map(|(i, _)| i).collect();
            if mature && breaks.len() > self.cfg.final_lookahead_words {
                upto = breaks[breaks.len() - 1 - self.cfg.final_lookahead_words] + 1;
            }
            // only what the close hypotheses agree on, cut back to a word break
            if upto > agree {
                upto = breaks.iter().rev().map(|&b| b + 1).find(|&b| b <= agree).unwrap_or(0);
            }
            while !hold && upto < self.shown.len() && self.shown[upto].tok.start_s < now - self.cfg.max_partial_s {
                upto += 1;
            }
        }
        if upto > 0 {
            if let Some(l) = self.locked.as_mut() {
                l.switchable = false;
            }
        }
        let drained: Vec<Seg> = self.shown.drain(..upto).collect();
        for seg in drained {
            self.final_t = seg.tok.end_s;
            let space = seg.tok.text == " ";
            if space {
                self.code_word();
            } else {
                self.word_t = Some((self.word_t.map_or(seg.tok.start_s, |w| w.0), seg.tok.end_s));
            }
            self.final_text.push_str(&seg.tok.text);
            self.pending.push(StreamEvent::Final { seg: seg.id, text: seg.tok.text, raw: seg.tok.raw });
        }
        if closed {
            self.code_word();
        }
    }

    /// The final word just completed, as a `Code` event when the code packs
    /// recognise it.
    fn code_word(&mut self) {
        let Some((a, b)) = self.word_t.take() else { return };
        let Some(set) = self.cfg.decoder.codes.set() else { return };
        let word = self.final_text.rsplit(' ').next().unwrap_or("");
        if let Some((pack, kind, meaning, value)) = set.match_word(word) {
            let token = crate::codes::TokenInfo { text: word.to_string(), start_s: a, end_s: b, pack, kind, meaning, value };
            self.pending.push(StreamEvent::Code { token });
        }
    }

    fn trim(&mut self) {
        let l = self.locked.as_mut().expect("locked");
        let keep = (self.cfg.history_s * l.bb.rate_hz) as usize;
        if l.bb.values.len() > keep {
            let d = l.bb.values.len() - keep;
            l.bb.values.drain(..d);
            l.bb.start_s += d as f64 / l.bb.rate_hz;
            let de = d.min(l.env.len());
            l.env.drain(..de);
            l.env_valid = l.env_valid.saturating_sub(d);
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
