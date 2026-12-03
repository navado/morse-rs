//! One source (audio, or the light's synthesised tone) of a live session:
//! its stream decoder, the live tokens on the shared clock, the latest
//! re-decode of the window and the re-decode triggers.

use std::collections::BTreeMap;

use super::redecode::Redecoded;
use super::{LiveConfig, LiveEvent, RedecodeReason, Source};
use crate::stream::{StreamDecoder, StreamEvent};
use crate::types::Status;

/// A character or word break on the shared clock.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Tok {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// From a re-decode (not the live decoder).
    pub redecoded: bool,
}

impl Tok {
    fn mid(&self) -> f64 {
        0.5 * (self.start + self.end)
    }
    fn space(&self) -> bool {
        self.text == " "
    }
}

/// A word of the session's text.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
    pub source: Source,
    /// Timing misfit of the source's analysis behind this word.
    pub misfit: f32,
    /// The word overlaps a dropout of its source (input missing).
    pub damaged: bool,
}

impl Word {
    /// Decoded characters (not `*`).
    pub fn valid_chars(&self) -> usize {
        self.text.chars().filter(|&c| c != '*').count()
    }
    pub fn unknown_chars(&self) -> usize {
        self.text.chars().filter(|&c| c == '*').count()
    }
}

/// Misfit assumed for a source before its first re-decode.
const DEFAULT_MISFIT: f32 = 0.1;

pub(crate) struct Track {
    pub source: Source,
    pub dec: StreamDecoder,
    /// Shared time of stream sample 0.
    pub origin: f64,
    pub n: u64,
    sr: u32,
    live: BTreeMap<u64, Tok>,
    finals: Vec<Tok>,
    ov: Option<(Vec<Tok>, f32)>,
    pub status: Option<Status>,
    pub carrier: Option<f32>,
    pub wpm: Option<f32>,
    ever_locked: bool,
    pending: Option<(f64, RedecodeReason)>,
    last_redecode: f64,
    redecode_at: Option<(Option<f32>, Option<f32>)>,
    pub misfit: f32,
    /// Dropouts (shared time) not yet committed.
    gaps: Vec<(f64, f64)>,
}

impl Track {
    pub fn new(source: Source, sr: u32, cfg: &LiveConfig, origin: f64) -> Self {
        Self {
            source,
            dec: StreamDecoder::new(sr, cfg.stream),
            origin,
            n: 0,
            sr,
            live: BTreeMap::new(),
            finals: Vec::new(),
            ov: None,
            status: None,
            carrier: None,
            wpm: None,
            ever_locked: false,
            pending: None,
            last_redecode: f64::NEG_INFINITY,
            redecode_at: None,
            misfit: DEFAULT_MISFIT,
            gaps: Vec::new(),
        }
    }

    /// A fresh decoder from shared time `origin` (the light was found
    /// again); tokens decoded so far stay.
    pub fn restart(&mut self, cfg: &LiveConfig, origin: f64, out: &mut Vec<LiveEvent>) {
        let evs = self.dec.flush();
        self.apply(evs, cfg, out);
        self.dec = StreamDecoder::new(self.sr, cfg.stream);
        self.origin = origin;
        self.n = 0;
        self.status = None;
    }

    /// A fresh decoder from shared time `origin`, dropping what the old
    /// one read from there on (it read the light in the wrong polarity).
    pub fn reset_from(&mut self, cfg: &LiveConfig, origin: f64) {
        self.dec = StreamDecoder::new(self.sr, cfg.stream);
        self.live.clear();
        self.finals.retain(|x| x.end < origin);
        self.ov = None;
        self.origin = origin;
        self.n = 0;
        self.status = None;
    }

    pub fn now(&self) -> f64 {
        self.origin + self.n as f64 / self.sr as f64
    }

    pub fn push(&mut self, x: &[f32], cfg: &LiveConfig, out: &mut Vec<LiveEvent>) {
        if x.is_empty() {
            return;
        }
        self.dec.push(x);
        self.n += x.len() as u64;
        let evs = self.dec.poll();
        self.apply(evs, cfg, out);
    }

    pub fn flush(&mut self, cfg: &LiveConfig, out: &mut Vec<LiveEvent>) {
        let evs = self.dec.flush();
        self.apply(evs, cfg, out);
    }

    /// Host side of the stream decoder's event contract, with times moved
    /// to the shared clock; meta events drive the re-decode triggers.
    pub fn apply(&mut self, evs: Vec<StreamEvent>, cfg: &LiveConfig, out: &mut Vec<LiveEvent>) {
        let o = self.origin;
        for e in evs {
            match e {
                StreamEvent::Partial { seg, text, start_s, end_s, .. } => {
                    self.live.insert(seg, Tok { text, start: o + start_s, end: o + end_s, redecoded: false });
                }
                StreamEvent::Revise { seg, text, .. } => {
                    if text.is_empty() {
                        self.live.remove(&seg);
                    } else if let Some(t) = self.live.get_mut(&seg) {
                        t.text = text;
                    }
                }
                StreamEvent::Final { seg, text, .. } => {
                    let tok = self.live.remove(&seg).map(|mut t| {
                        t.text = text.clone();
                        t
                    });
                    let tok = tok.unwrap_or_else(|| {
                        // a separator without a partial (new message after a reset)
                        let at = self.finals.last().map_or(self.now(), |t| t.end);
                        Tok { text, start: at, end: at, redecoded: false }
                    });
                    self.finals.push(tok);
                }
                StreamEvent::Meta { status, carrier_hz, wpm, snr_db } => {
                    let now = self.now();
                    self.meta(status, carrier_hz, wpm, now, cfg);
                    out.push(LiveEvent::Meta { t: now, source: self.source, status, carrier_hz, wpm, snr_db });
                }
                // code-pack meanings of final words: the live text is unchanged
                StreamEvent::Code { .. } => {}
            }
        }
    }

    fn meta(&mut self, status: Status, carrier: Option<f32>, wpm: Option<f32>, now: f64, cfg: &LiveConfig) {
        let was_ok = self.status == Some(Status::Ok);
        self.status = Some(status);
        if carrier.is_some() {
            self.carrier = carrier;
        }
        if wpm.is_some() {
            self.wpm = wpm;
        }
        if status != Status::Ok {
            if status == Status::NoSignal {
                self.pending = None;
            }
            return;
        }
        if !was_ok {
            let r = if self.ever_locked { RedecodeReason::Relock } else { RedecodeReason::Lock };
            self.ever_locked = true;
            self.schedule(now + cfg.lock_delay_s, r);
            return;
        }
        let Some((rc, rw)) = self.redecode_at else {
            return;
        };
        if let (Some(c), Some(rc)) = (carrier, rc) {
            if (c - rc).abs() > cfg.carrier_change_hz {
                self.schedule(now + cfg.lock_delay_s, RedecodeReason::Carrier);
            }
        }
        if let (Some(w), Some(rw)) = (wpm, rw) {
            if (w / rw - 1.0).abs() > cfg.speed_change {
                self.schedule(now + cfg.lock_delay_s, RedecodeReason::Speed);
            }
        }
    }

    fn schedule(&mut self, at: f64, r: RedecodeReason) {
        if self.pending.is_none() {
            self.pending = Some((at, r));
        }
    }

    /// A re-decode trigger that is due now.
    pub fn due(&mut self, cfg: &LiveConfig) -> Option<RedecodeReason> {
        let now = self.now();
        let (at, r) = self.pending?;
        if now < at || now < self.last_redecode + cfg.min_redecode_gap_s || self.status != Some(Status::Ok) {
            return None;
        }
        self.pending = None;
        self.fired(now);
        Some(r)
    }

    /// A re-decode was started now (trigger or request).
    pub fn fired(&mut self, now: f64) {
        self.last_redecode = now;
        self.redecode_at = Some((self.carrier, self.wpm));
    }

    /// Install a re-decode of the window.
    pub fn set_override(&mut self, r: &Redecoded) {
        let toks = r.tokens.iter().map(|t| Tok { text: t.text.clone(), start: t.start_s, end: t.end_s, redecoded: true }).collect();
        self.ov = Some((toks, r.misfit));
        self.misfit = r.misfit;
    }

    /// Live tokens with the re-decoded window laid over them: inside the
    /// span of the re-decoded characters (first start to last end) only the
    /// re-decode counts; outside it the live tokens stay. Live tokens keep
    /// the stream decoder's order (finals, then the shown segments).
    pub fn compose(&self) -> Vec<Tok> {
        let mut all: Vec<Tok> = self.finals.iter().chain(self.live.values()).cloned().collect();
        if let Some((ov, _)) = &self.ov {
            let chars = || ov.iter().filter(|t| !t.space());
            if let (Some(a), Some(b)) = (chars().next(), chars().next_back()) {
                let (a, b) = (a.start - 1e-6, b.end + 1e-6);
                all.retain(|t| t.mid() < a || t.mid() > b);
                let at = all.iter().position(|t| t.mid() > b).unwrap_or(all.len());
                all.splice(at..at, ov.iter().filter(|t| t.mid() >= a && t.mid() <= b).cloned());
            }
        }
        all
    }

    /// Take a trigger that has not fired yet (end of input).
    pub fn take_pending(&mut self) -> Option<RedecodeReason> {
        let r = self.pending.take()?.1;
        self.fired(self.now());
        Some(r)
    }

    /// The composed tokens as words. Words end at word breaks, and where
    /// live and re-decoded tokens meet with a word-sized gap between.
    pub fn words(&self) -> Vec<Word> {
        let dit = 1.2 / self.wpm.unwrap_or(20.0).max(5.0) as f64;
        let mut out: Vec<Word> = Vec::new();
        let mut cur: Option<Word> = None;
        let mut prev: Option<Tok> = None;
        for t in self.compose() {
            if t.space() {
                out.extend(cur.take());
                continue;
            }
            if let (Some(p), Some(_)) = (&prev, &cur) {
                if p.redecoded != t.redecoded && t.start - p.end > 5.0 * dit {
                    out.extend(cur.take());
                }
            }
            match &mut cur {
                Some(w) => {
                    w.text.push_str(&t.text);
                    w.end_s = w.end_s.max(t.end);
                }
                None => cur = Some(Word { text: t.text.clone(), start_s: t.start, end_s: t.end, source: self.source, misfit: self.misfit, damaged: false }),
            }
            prev = Some(t);
        }
        out.extend(cur);
        for w in &mut out {
            w.damaged = self.gaps.iter().any(|&(a, b)| w.start_s < b && w.end_s > a);
        }
        out
    }

    /// Input was missing from `a` to `b` (shared time).
    pub fn note_gap(&mut self, a: f64, b: f64) {
        self.gaps.push((a, b));
    }

    /// Forget tokens that ended before `t` (committed text).
    pub fn prune(&mut self, t: f64) {
        self.gaps.retain(|g| g.1 >= t);
        self.finals.retain(|x| x.end >= t);
        if let Some((ov, _)) = &mut self.ov {
            ov.retain(|x| x.end >= t);
            if ov.is_empty() {
                self.ov = None;
            }
        }
    }

    pub fn tokens_held(&self) -> usize {
        self.finals.len() + self.live.len() + self.ov.as_ref().map_or(0, |o| o.0.len())
    }

    #[cfg(test)]
    pub fn test_new(source: Source) -> Self {
        Self::new(source, 8000, &LiveConfig::default(), 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::Token;

    fn tok(text: &str, a: f64, b: f64) -> Token {
        Token { text: text.into(), raw: String::new(), start_s: a, end_s: b }
    }

    /// Live: "AB CD EF GH" (one letter per second); re-decode of 2.5..6.5 s
    /// reads "XD EY": only the letters inside its span change.
    #[test]
    fn redecode_replaces_only_its_span() {
        let mut t = Track::test_new(Source::Audio);
        t.wpm = Some(20.0);
        let mut evs = vec![];
        let letters = ["A", "B", " ", "C", "D", " ", "E", "F", " ", "G", "H"];
        let mut s = 0.0;
        for (i, l) in letters.iter().enumerate() {
            let (a, b) = if *l == " " { (s - 0.3, s - 0.1) } else { (s, s + 0.4) };
            evs.push(StreamEvent::Partial { seg: i as u64, text: l.to_string(), raw: String::new(), start_s: a, end_s: b });
            if *l != " " {
                s += 1.0;
            }
        }
        // the first word is already final
        evs.push(StreamEvent::Final { seg: 0, text: "A".into(), raw: String::new() });
        evs.push(StreamEvent::Final { seg: 1, text: "B".into(), raw: String::new() });
        let cfg = LiveConfig::default();
        t.apply(evs, &cfg, &mut vec![]);
        let text = |t: &Track| t.words().iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(text(&t), "AB CD EF GH");
        let r = Redecoded {
            tokens: vec![tok("X", 2.0, 2.4), tok("D", 3.0, 3.4), tok(" ", 3.7, 3.9), tok("E", 4.0, 4.4), tok("Y", 5.0, 5.4)],
            carrier_hz: 700.0,
            wpm: 20.0,
            misfit: 0.05,
        };
        t.set_override(&r);
        assert_eq!(text(&t), "AB XD EY GH");
        // later live revisions inside the span do not show; outside they do
        t.apply(
            vec![StreamEvent::Revise { seg: 3, text: "Q".into(), raw: String::new() }, StreamEvent::Revise { seg: 10, text: "I".into(), raw: String::new() }],
            &cfg,
            &mut vec![],
        );
        assert_eq!(text(&t), "AB XD EY GI");
        // pruning committed tokens keeps the rest
        t.prune(2.0);
        assert_eq!(text(&t), "XD EY GI");
    }

    #[test]
    fn seam_gap_splits_words() {
        let mut t = Track::test_new(Source::Audio);
        t.wpm = Some(20.0);
        t.apply(vec![StreamEvent::Partial { seg: 0, text: "K".into(), raw: String::new(), start_s: 9.0, end_s: 9.3 }], &LiveConfig::default(), &mut vec![]);
        t.set_override(&Redecoded { tokens: vec![tok("C", 1.0, 1.3), tok("Q", 1.4, 1.7)], carrier_hz: 700.0, wpm: 20.0, misfit: 0.05 });
        let w: Vec<String> = t.words().into_iter().map(|w| w.text).collect();
        assert_eq!(w, ["CQ", "K"]);
    }
}
