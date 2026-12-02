//! Batch pipeline: S1a -> S2 -> S3 -> S4. `analyse` is shared with streaming.

use std::path::Path;

use crate::codes::{annotate, annotate_text};
use crate::detector::{detect_adaptive_levels, detect_levels, event_evidence, events_soft, fade_stats, floor_peak, merge_glitches, soft_levels, soft_window_s, KeyEvent};
use crate::frontend::{baseband, baseband_tracked, envelope_bb_k, find_keyed_carrier, Baseband, Carrier, Envelope};
use crate::ingest::read_wav;
use crate::lattice::{decode_lattice_soft, DurationModel, Hyp, FLIP_MAX_DITS};
use crate::lookup::{elements_to_text, tokens, Token};
use crate::pack::ActivePacks;
use crate::prior::Prior;
use crate::timing::{classify, estimate_with, fit_score, SpeedPrior, TimingEstimate};
use crate::types::{DecodeError, DecodeResult, DecoderConfig, Pcm, Segment, Status};

/// Output of the S2+S3 passes over a baseband.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// Key events in stream time (shifted by the baseband start).
    pub events: Vec<KeyEvent>,
    pub est: TimingEstimate,
    /// Mean timing misfit of the final pass.
    pub misfit: f32,
    /// Detector settings of the final pass (a streaming tail reuses them).
    pub det: DetectorParams,
    /// Soft evidence per event (nats, > 0: key down); empty unless
    /// `DecoderConfig::soft_flips`.
    pub evidence: Vec<f32>,
}

/// How the final pass of an analysis turned the envelope into events.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorParams {
    pub smooth_s: f32,
    pub stages: usize,
    pub glitch_s: f64,
    /// Fading-adaptive window, seconds (0 = one global threshold); with
    /// `soft`, the soft detector's level window.
    pub window_s: f64,
    /// Soft detector (P(key down), running levels) instead of thresholds.
    pub soft: bool,
    /// Noise floor and mark level of the envelope.
    pub floor: f32,
    pub peak: f32,
}

impl DetectorParams {
    /// Events of `env` (stream time from `t0_s`) with these settings.
    pub fn events(&self, env: &Envelope, t0_s: f64) -> Vec<KeyEvent> {
        let ev = if self.soft {
            events_soft(env, &soft_levels(env, self.window_s))
        } else if self.window_s > 0.0 {
            detect_adaptive_levels(env, self.window_s, self.floor, self.peak)
        } else {
            detect_levels(env, self.floor, self.peak)
        };
        let mut ev = merge_glitches(&ev, self.glitch_s);
        for e in &mut ev {
            e.start_s += t0_s;
        }
        ev
    }
}

fn pass(bb: &Baseband, smooth_s: f32, glitch_s: f64, stages: usize, window_s: f64, soft: bool) -> (Vec<KeyEvent>, DetectorParams) {
    pass_env(&envelope_bb_k(bb, smooth_s, stages), smooth_s, glitch_s, stages, window_s, soft)
}

fn pass_env(env: &Envelope, smooth_s: f32, glitch_s: f64, stages: usize, window_s: f64, soft: bool) -> (Vec<KeyEvent>, DetectorParams) {
    let (floor, peak) = if env.values.is_empty() { (0.0, 0.0) } else { floor_peak(&env.values) };
    let p = DetectorParams { smooth_s, stages, glitch_s, window_s, soft, floor, peak };
    (p.events(env, 0.0), p)
}

/// QSB gate of `DecoderConfig::soft_auto`: the soft detector's mark level
/// spreads by at least 5 dB (p90 over p10) at a median mark-to-noise ratio
/// of at least 4.5. On the held-out synthetic set (no fading) the spread
/// stays below 4 dB; fading of 6 dB or more at 6-12 dB SNR passes.
pub fn fading(env: &Envelope, est: &TimingEstimate) -> bool {
    fade_stats(&soft_levels(env, soft_window_s(Some(est)))).is_some_and(|(depth_db, ratio)| depth_db >= 5.0 && ratio >= 4.5)
}

/// Soft evidence of `events` (stream time) on the baseband, read with the
/// smoothing of `det` and level window of the timing estimate.
pub fn evidence_for(bb: &Baseband, events: &[KeyEvent], det: &DetectorParams, est: &TimingEstimate) -> Vec<f32> {
    let env = envelope_bb_k(bb, det.smooth_s, det.stages);
    if env.values.is_empty() {
        return vec![0.0; events.len()];
    }
    let lv = soft_levels(&env, soft_window_s(Some(est)));
    event_evidence(events, &env, bb.start_s, &lv, bb.start_s, det.smooth_s, FLIP_MAX_DITS * est.dit_s * 1.5)
}

/// Detect and time the keying. Without `warm`, the first pass tries several
/// smoothing widths and keeps the best timing fit; with `warm`, smoothing
/// starts from that estimate. Then refinement passes until the dit is stable.
/// With `open_end` (a live stream), a mark still in progress at the end is
/// left out of the timing fit: its length is not known yet.
pub fn analyse(bb: &Baseband, cfg: &DecoderConfig, warm: Option<TimingEstimate>, open_end: bool) -> Option<Analysis> {
    analyse_with(bb, cfg, warm, open_end, None)
}

/// `analyse` with a speed prior in every timing estimate (session priors).
pub fn analyse_with(bb: &Baseband, cfg: &DecoderConfig, warm: Option<TimingEstimate>, open_end: bool, prior: Option<&SpeedPrior>) -> Option<Analysis> {
    let estimate = |ev: &[KeyEvent]| estimate_with(ev, prior);
    let settled = |ev: &[KeyEvent]| -> Vec<KeyEvent> {
        let n = if open_end && ev.last().is_some_and(|e| e.on) { ev.len() - 1 } else { ev.len() };
        ev[..n].to_vec()
    };
    let (mut est, mut ev) = match warm {
        Some(w) => (w, None),
        None => {
            let mut first: Option<(f64, TimingEstimate, (Vec<KeyEvent>, DetectorParams))> = None;
            for &smooth in &cfg.first_pass_smooth_s {
                let w0 = 0.0; // speed search with one global threshold: robust to neighbours
                let (ev, p) = pass(bb, smooth, 0.5 * smooth as f64, cfg.smooth_stages, w0, false);
                let fit = settled(&ev);
                if let Some(est) = estimate(&fit) {
                    let score = fit_score(&fit, est.dit_s);
                    if first.as_ref().is_none_or(|f| score < f.0) {
                        first = Some((score, est, (ev, p)));
                    }
                }
            }
            let (_, est, ev) = first?;
            (est, Some(ev))
        }
    };
    // M12: the neural net's per-sample LLR, once per baseband
    let nn = cfg.neural.then(|| crate::neural::sample_llr(bb));
    // share of samples the net is unsure of (|LLR| < 2)
    let unsure = nn.as_ref().map_or(0.0, |l| l.iter().filter(|v| v.abs() < 2.0).count() as f32 / l.len().max(1) as f32);
    // fading clips stay with the soft detector (evidence and candidates)
    let mut faded = false;
    // smoothing matched to the current dit estimate, until stable
    let passes = if warm.is_some() { cfg.refine_passes.max(1) } else { cfg.refine_passes };
    for _ in 0..passes {
        let smooth = (est.dit_s * cfg.smooth_dits as f64).clamp(0.003, 0.06) as f32;
        let w = (cfg.adaptive_window_dits as f64 * est.dit_s).clamp(0.3, 4.0) * (cfg.adaptive_window_dits > 0.0) as u8 as f64;
        // global and fading-adaptive thresholds: keep the better Morse timing fit
        let env = envelope_bb_k(bb, smooth, cfg.smooth_stages);
        let mut e = pass_env(&env, smooth, 0.3 * est.dit_s, cfg.smooth_stages, 0.0, false);
        let mut next = estimate(&settled(&e.0)).unwrap_or(est);
        let use_soft = cfg.soft || (cfg.soft_auto && fading(&env, &est));
        faded = use_soft;
        if use_soft {
            // soft detector as a candidate; forced, it replaces the adaptive one
            let es = pass_env(&env, smooth, 0.3 * est.dit_s, cfg.smooth_stages, soft_window_s(Some(&est)), true);
            let ns = estimate(&settled(&es.0)).unwrap_or(est);
            if fit_score(&settled(&es.0), ns.dit_s) < fit_score(&settled(&e.0), next.dit_s) {
                (e, next) = (es, ns);
            }
        }
        if w > 0.0 && !cfg.soft {
            let ea = pass_env(&env, smooth, 0.3 * est.dit_s, cfg.smooth_stages, w, false);
            let na = estimate(&settled(&ea.0)).unwrap_or(est);
            if fit_score(&settled(&ea.0), na.dit_s) < fit_score(&settled(&e.0), next.dit_s) {
                (e, next) = (ea, na);
            }
        }
        if let Some(llr) = nn.as_ref().filter(|_| !use_soft && unsure / (1.0 + est.wpm / 20.0) >= NEURAL_MIN_UNC && unsure <= NEURAL_MAX_UNSURE) {
            let p = DetectorParams { smooth_s: smooth, stages: cfg.smooth_stages, glitch_s: 0.3 * est.dit_s, window_s: 0.0, soft: false, floor: e.1.floor, peak: e.1.peak };
            let en = (merge_glitches(&crate::neural::neural_events(llr, bb.rate_hz, NEURAL_HYST), p.glitch_s), p);
            let nn_est = estimate(&settled(&en.0)).unwrap_or(est);
            if fit_score(&settled(&en.0), nn_est.dit_s) < fit_score(&settled(&e.0), next.dit_s) {
                (e, next) = (en, nn_est);
            }
        }
        let stable = (next.dit_s / est.dit_s - 1.0).abs() < 0.02;
        est = next;
        ev = Some(e);
        if stable {
            break;
        }
    }
    let (mut events, det) = ev?;
    let misfit = fit_score(&settled(&events), est.dit_s) as f32;
    for e in &mut events {
        e.start_s += bb.start_s;
    }
    let evidence = match (nn.as_ref().filter(|_| !faded), cfg.soft_flips) {
        (_, false) => vec![],
        (Some(llr), true) => crate::neural::neural_evidence(&events, llr, bb.rate_hz, bb.start_s, NEURAL_CORR, FLIP_MAX_DITS * est.dit_s * 1.5),
        (None, true) => evidence_for(bb, &events, &det, &est),
    };
    Some(Analysis { events, est, misfit, det, evidence })
}

/// Net LLR samples per independent value in the neural evidence
/// (tuning seed, 0 dB: 4 -> 31.8, 16 -> 31.5, 32 -> 31.7 %).
const NEURAL_CORR: f32 = 16.0;

/// Hysteresis of the neural events, nats (tuning seed: 0.3 vs 1.0 lowers
/// 0 dB CER by 0.8 pp).
const NEURAL_HYST: f32 = 0.3;

/// The net's events are a candidate only when the clip is noisy for the
/// net: the share of samples with |LLR| < 2, over `1 + wpm / 20` (the
/// share grows with the number of edges). About 0.02-0.04 at 3-12 dB and
/// 0.06-0.08 at 0 dB on the tuning seed, whatever the jitter; heavy jitter
/// raises the timing misfit but not this, and there the net's events read
/// worse than the thresholds.
const NEURAL_MIN_UNC: f32 = 0.055;

/// Above this share of unsure samples (not normalised by speed) the clip
/// is below the net's training range (-3 dB): 0.25-0.39 at -3 dB,
/// 0.38-0.50 at -4.5 dB, 0.5-0.6 at -6 dB on the tuning seed. There the
/// net's events fit Morse timing better than noise thresholds do and
/// would pass the confidence check as garbage text.
const NEURAL_MAX_UNSURE: f32 = 0.45;

/// Characters and word breaks of an analysis, read as `cfg` says: the
/// lattice (duration model, beam, prior) or the fixed thresholds.
pub fn read_tokens(a: &Analysis, cfg: &DecoderConfig, closed: bool) -> Vec<Token> {
    read_hyp(a, cfg, closed).tokens
}

/// `read_tokens` with the alphabet of each token (lattice only; the fixed
/// thresholds read ITU Latin).
pub fn read_hyp(a: &Analysis, cfg: &DecoderConfig, closed: bool) -> Hyp {
    if cfg.lattice {
        let lc = cfg.lattice_config();
        let model = DurationModel::fit(&a.events, &a.est);
        let ev = (!a.evidence.is_empty()).then_some(a.evidence.as_slice());
        decode_lattice_soft(&a.events, ev, &model, Prior::builtin(), lc, closed, 1).into_iter().next().unwrap_or(Hyp { score: 0.0, tokens: vec![], alphas: vec![] })
    } else {
        let tokens = tokens(&a.events, &a.est, closed);
        Hyp { score: 0.0, alphas: vec![0; tokens.len()], tokens }
    }
}

/// Text and alphabet segments of a reading: tokens are grouped by
/// alphabet and each group's text composed by its pack (kana, Hangul,
/// Hanzi). Word breaks at a switch stay with the segment they end.
pub fn segments(h: &Hyp, packs: &ActivePacks) -> (String, Vec<Segment>) {
    let list = packs.packs();
    let mut segs: Vec<Segment> = vec![];
    let mut raw = String::new();
    let mut cur: Option<u8> = None;
    let close = |segs: &mut Vec<Segment>, raw: &mut String, alpha: Option<u8>| {
        if let Some(i) = alpha {
            let p = list[i as usize];
            let text = p.compose(raw.trim());
            if !text.is_empty() {
                if let Some(last) = segs.last_mut() {
                    last.text.push(' ');
                }
                segs.push(Segment { alphabet: p.id.clone(), table: p.table.id.clone(), text, start_s: 0.0, end_s: 0.0 });
            }
        }
        raw.clear();
    };
    let mut times: Vec<(f64, f64)> = vec![];
    for (t, &al) in h.tokens.iter().zip(&h.alphas) {
        if cur != Some(al) && t.text != " " {
            close(&mut segs, &mut raw, cur);
            cur = Some(al);
            times.push((t.start_s, t.end_s));
        }
        if t.text != " " {
            if let Some(x) = times.last_mut() {
                x.1 = t.end_s;
            }
        }
        raw.push_str(&t.text);
    }
    close(&mut segs, &mut raw, cur);
    // segments that composed to nothing were skipped: times follow the kept ones
    for (s, (a, b)) in segs.iter_mut().zip(times) {
        (s.start_s, s.end_s) = (a, b);
    }
    let text: String = segs.iter().map(|s| s.text.as_str()).collect::<String>().trim_end().to_string();
    if let Some(s) = segs.last_mut() {
        s.text = s.text.trim_end().to_string();
    }
    (text, segs)
}

/// Decode a recording, routing it to the tone or the tap front end by
/// `classify_medium` (see `decode_pcm_as` to force one).
///
/// Input it cannot decode safely is refused, never a panic: a sample rate
/// outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE` or a `cfg` that fails
/// `DecoderConfig::validate` gives an empty `NoSignal` result with the
/// reason in `warnings`. `try_decode_pcm` returns that as an error instead.
pub fn decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    try_decode_pcm(pcm, cfg).unwrap_or_else(|e| DecodeResult::refused(&e))
}

/// `decode_pcm` that checks its input first: `Err(DecodeError::Unsupported)`
/// for a sample rate outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE` or a `cfg`
/// that fails `DecoderConfig::validate`.
pub fn try_decode_pcm(pcm: &Pcm, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError> {
    crate::types::check_input(pcm.sr, cfg)?;
    Ok(crate::taps::decode_pcm_as(pcm, cfg, crate::taps::MediumMode::Auto).1)
}

/// The tone path (S1a carrier search and baseband) without medium routing.
pub fn decode_tone(pcm: &Pcm, cfg: &DecoderConfig) -> DecodeResult {
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let Some(carrier) = find_keyed_carrier(pcm, cfg.min_peak_db) else {
        return DecodeResult::no_signal(None);
    };
    if !carrier.present() {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    }
    let bb = if cfg.track_drift { baseband_tracked(pcm, carrier.freq_hz).0 } else { baseband(pcm, carrier.freq_hz) };
    decode_carrier(&bb, carrier, cfg)
}

/// Decode the carrier at `freq_hz` (a pinned channel): no carrier search,
/// drift followed as in `decode_tone`. `snr_db` is the long-term level at
/// that frequency over the spectral floor.
pub fn decode_at(pcm: &Pcm, freq_hz: f32, cfg: &DecoderConfig) -> DecodeResult {
    let pcm = &*crate::sanitize::tone_pcm(pcm);
    let mut cs = crate::frontend::CarrierSearch::new(pcm.sr, None);
    cs.push(&pcm.samples);
    let Some(level) = cs.level_db_at(freq_hz) else {
        return DecodeResult::no_signal(None);
    };
    let carrier = Carrier { freq_hz, peak_db: level, threshold_db: f32::NEG_INFINITY };
    let bb = if cfg.track_drift { baseband_tracked(pcm, freq_hz).0 } else { baseband(pcm, freq_hz) };
    decode_carrier(&bb, carrier, cfg)
}

/// Keying that is clean but not Morse (random telegraph, other on/off
/// keyed modes). Among the events the soft detector is sure of (evidence
/// beyond 3 nats either way), the share of marks that fall between the dit and dah classes
/// (1.7-2.3 dit means) or beyond 4.2 is the feature: Morse with 25 %
/// jitter reached at most 0.18 on the held-out set (>= 3 dB), 45-baud OOK
/// about 0.32, random telegraph 0.16-0.23 with a timing misfit of 0.12 or
/// more (Morse at most 0.093). Not Morse when the share is at least 0.25,
/// or at least 0.12 with a misfit of at least 0.11.
///
/// The band assumes dahs of about three dits. Light keying (dahs of 2-2.5
/// dits) puts every dah in it, so when the clip's fitted dah is under
/// `LIGHT_RATIO` dits the band is taken between its own fitted dit and dah
/// means instead: 35-65 % of the way from one to the other, or beyond
/// 1.6 times their distance past the dit (the same points for a 3:1 ratio).
/// Random telegraph and 45-baud OOK fit ratios of 2.7-4.4 and keep the
/// fixed band.
pub fn non_morse(a: &Analysis) -> bool {
    non_morse_verdict(a, 20) == Some(true)
}

/// Below this fitted dah-to-dit ratio the non-Morse band follows the fit.
pub const LIGHT_RATIO: f64 = 2.6;

/// `non_morse`, or `None` while fewer than `min_marks` sure marks are known.
pub fn non_morse_verdict(a: &Analysis, min_marks: usize) -> Option<bool> {
    let first = a.events.iter().position(|e| e.on)?;
    let last = a.events.iter().rposition(|e| e.on)?;
    let m = DurationModel::fit(&a.events, &a.est);
    let (u, dah) = (m.marks[0].mean_s, m.marks[1].mean_s);
    let between = |d: f64| {
        if dah < LIGHT_RATIO * u {
            let x = (d - u) / (dah - u).max(1e-9);
            (0.35..0.65).contains(&x) || x > 1.6
        } else {
            let r = d / u;
            (1.7..2.3).contains(&r) || r > 4.2
        }
    };
    let (mut n, mut mid) = (0usize, 0usize);
    for (i, e) in a.events.iter().enumerate().take(last + 1).skip(first) {
        // long events (NaN: not computed) do not count: only short marks can sit
        // between the classes
        if !e.on || a.evidence.get(i).is_some_and(|v| v.is_nan() || v.abs() <= 3.0) {
            continue;
        }
        n += 1;
        if between(e.dur_s) {
            mid += 1;
        }
    }
    if n < min_marks {
        return None;
    }
    let share = mid as f64 / n as f64;
    Some(share >= 0.25 || (share >= 0.12 && a.misfit >= 0.11))
}

/// Keying faster than `MAX_WPM` (with margin): a fine pass (3 ms
/// smoothing) resolves marks the analysis merged, and their timing fits
/// Morse at a speed above the range better than the analysis did. Slower
/// than `MIN_WPM`: the analysis sits at the slow end of its range with a
/// poor fit, and a wider search fits well below it. Returns the speed.
pub fn speed_out_of_range(bb: &Baseband, a: &Analysis) -> Option<f32> {
    use morse_core::{MAX_WPM, MIN_WPM};
    let (hi, lo) = (MAX_WPM as f64 * 1.1, MIN_WPM as f64 * 0.9);
    let marks = a.events.iter().filter(|e| e.on).count();
    let (fine, _) = pass(bb, 0.003, 0.0015, 1, 0.0, false);
    let fine_marks = fine.iter().filter(|e| e.on).count();
    if fine_marks >= 8 && fine_marks as f64 >= 1.3 * marks as f64 {
        if let Some((u, score)) = crate::timing::wide_unit(&fine, 2.0, 250.0) {
            // the fine reading fits Morse well, and not clearly worse than
            // the analysis (noise read finely fits no speed this well)
            if 1.2 / u > hi && score < 0.1 && score < a.misfit as f64 + 0.04 {
                return Some((1.2 / u) as f32);
            }
        }
    }
    if a.est.wpm <= MIN_WPM * 1.05 && marks >= 4 {
        if let Some((u, score)) = crate::timing::wide_unit(&a.events, 1.0, 250.0) {
            if 1.2 / u < lo && score < 0.1 && score < a.misfit as f64 {
                return Some((1.2 / u) as f32);
            }
        }
    }
    None
}

/// Decode one carrier from its baseband.
pub fn decode_carrier(bb: &Baseband, carrier: Carrier, cfg: &DecoderConfig) -> DecodeResult {
    decode_carrier_with(bb, carrier, cfg, None)
}

/// A pause at least this long (seconds) may separate two overs.
pub const OVER_PAUSE_S: f64 = 0.6;
/// A pause this long, and at least `LONG_PAUSE_WORDS` word gaps, always
/// separates overs (each gets its own timing and levels).
pub const LONG_PAUSE_S: f64 = 2.5;
const LONG_PAUSE_WORDS: f64 = 3.0;
/// Marks each side of a split needs.
const OVER_MIN_MARKS: usize = 15;
/// Dit ratio between the two sides of a pause that counts as a speed change.
const SPEED_CHANGE: f64 = 1.35;
/// Timing misfit each side must stay under at its own speed.
const SIDE_MISFIT: f64 = 0.08;

/// Where to split a clip into overs: midpoints (stream time) of pauses
/// that are long (`LONG_PAUSE_S` and `LONG_PAUSE_WORDS` word gaps), or at
/// least `OVER_PAUSE_S` with the speed on either side (the timing estimate
/// of up to 40 marks each side, within the current over) differing by
/// `SPEED_CHANGE` or more. Both sides need `OVER_MIN_MARKS` marks.
pub fn over_splits(a: &Analysis, prior: Option<&SpeedPrior>) -> Vec<f64> {
    over_splits_min(a, prior, OVER_MIN_MARKS)
}

/// `over_splits` with `min_marks` marks needed after a split (the stream
/// re-times a new over sooner).
pub fn over_splits_min(a: &Analysis, prior: Option<&SpeedPrior>, min_marks: usize) -> Vec<f64> {
    let ev = &a.events;
    let marks_before: Vec<usize> = ev
        .iter()
        .scan(0usize, |n, e| {
            let m = *n;
            *n += e.on as usize;
            Some(m)
        })
        .collect();
    let total = ev.iter().filter(|e| e.on).count();
    let mut out = vec![];
    let mut seg_start = 0usize; // event index where the current over starts
    let first = ev.iter().position(|e| e.on).unwrap_or(ev.len());
    let last = ev.iter().rposition(|e| e.on).unwrap_or(0);
    for i in first..last {
        let e = &ev[i];
        if e.on || e.dur_s < OVER_PAUSE_S {
            continue;
        }
        let left_marks = marks_before[i] - marks_before[seg_start];
        let right_marks = total - marks_before[i];
        if left_marks < OVER_MIN_MARKS || right_marks < min_marks {
            continue;
        }
        let long = e.dur_s >= LONG_PAUSE_S && e.dur_s >= LONG_PAUSE_WORDS * a.est.word_split_s;
        let change = !long && {
            // up to 40 marks either side, the left side within this over
            let take = |range: &mut dyn Iterator<Item = usize>| {
                let mut k = 0;
                let mut end = i;
                for j in range {
                    end = j;
                    k += ev[j].on as usize;
                    if k >= 40 {
                        break;
                    }
                }
                end
            };
            let l0 = take(&mut (seg_start..i).rev());
            let r1 = take(&mut (i + 1..ev.len()));
            let (l, r) = (estimate_with(&ev[l0..i], prior), estimate_with(&ev[i + 1..=r1.max(i + 1).min(ev.len() - 1)], prior));
            // both sides must look like clean Morse at their own speed
            // (fades and noise also move a local estimate)
            let (le, re) = (&ev[l0..i], &ev[i + 1..=r1.max(i + 1).min(ev.len() - 1)]);
            l.zip(r).is_some_and(|(l, r)| {
                let q = l.dit_s / r.dit_s;
                (q >= SPEED_CHANGE || q <= 1.0 / SPEED_CHANGE) && fit_score(le, l.dit_s) < SIDE_MISFIT && fit_score(re, r.dit_s) < SIDE_MISFIT
            })
        };
        if long || change {
            out.push(e.start_s + 0.5 * e.dur_s);
            seg_start = i + 1;
        }
    }
    out
}

/// `bb` from stream time `t0` to `t1`.
pub(crate) fn slice_bb(bb: &Baseband, t0: f64, t1: f64) -> Baseband {
    let idx = |t: f64| (((t - bb.start_s) * bb.rate_hz).round().max(0.0) as usize).min(bb.values.len());
    let (a, b) = (idx(t0), idx(t1));
    Baseband { rate_hz: bb.rate_hz, start_s: bb.start_s + a as f64 / bb.rate_hz, values: bb.values[a..b].to_vec() }
}

/// `decode_carrier` with a speed prior (session priors). A clip with
/// several overs at different speeds, or separated by long pauses
/// (`over_splits`), is decoded over by over, each with its own timing.
pub fn decode_carrier_with(bb: &Baseband, carrier: Carrier, cfg: &DecoderConfig, prior: Option<&SpeedPrior>) -> DecodeResult {
    let Some(a) = analyse_with(bb, cfg, None, false, prior) else {
        return DecodeResult::no_signal(Some(carrier.peak_db));
    };
    let splits = over_splits(&a, prior);
    if splits.is_empty() {
        return decode_analysed(bb, a, carrier, cfg);
    }
    let end = bb.start_s + bb.values.len() as f64 / bb.rate_hz;
    let bounds: Vec<f64> = std::iter::once(bb.start_s).chain(splits).chain(std::iter::once(end)).collect();
    let parts: Vec<(DecodeResult, f64)> = bounds
        .windows(2)
        .map(|w| {
            let part = slice_bb(bb, w[0], w[1]);
            let r = match analyse_with(&part, cfg, None, false, prior) {
                Some(a) => decode_analysed(&part, a, carrier, cfg),
                None => DecodeResult::no_signal(Some(carrier.peak_db)),
            };
            (r, w[1] - w[0])
        })
        .collect();
    let joined = join_overs(parts, &a, carrier);
    // the overs must fit their timing better than the clip did as a whole
    if joined.timing_misfit.is_some_and(|m| m <= a.misfit) || a.misfit > cfg.max_misfit {
        joined
    } else {
        decode_analysed(bb, a, carrier, cfg)
    }
}

/// One result from the overs' results: texts joined by a space, the speed
/// of the longest over that has one, misfit weighted by duration.
fn join_overs(parts: Vec<(DecodeResult, f64)>, whole: &Analysis, carrier: Carrier) -> DecodeResult {
    let mut out = DecodeResult { status: Status::NoSignal, carrier_hz: Some(carrier.freq_hz), snr_db: Some(carrier.peak_db), ..DecodeResult::no_signal(Some(carrier.peak_db)) };
    let (mut mis, mut mis_w, mut best_len) = (0.0f64, 0.0f64, 0.0f64);
    for (r, len) in parts {
        out.status = match (out.status, r.status) {
            (Status::Ok, _) | (_, Status::Ok) => Status::Ok,
            (Status::LowConfidence, _) | (_, Status::LowConfidence) => Status::LowConfidence,
            _ => Status::NoSignal,
        };
        if let Some(m) = r.timing_misfit {
            mis += m as f64 * len;
            mis_w += len;
        }
        if r.wpm.is_some() && len > best_len {
            best_len = len;
            out.wpm = r.wpm;
        }
        if !r.text.is_empty() {
            if !out.text.is_empty() {
                out.text.push(' ');
                out.raw.push(" ".into());
                if let Some(s) = out.segments.last_mut() {
                    s.text.push(' ');
                }
            }
            out.text.push_str(&r.text);
            out.raw.extend(r.raw);
            out.segments.extend(r.segments);
            out.tokens.extend(r.tokens);
        }
        for w in r.warnings {
            if !out.warnings.contains(&w) {
                out.warnings.push(w);
            }
        }
    }
    out.timing_misfit = if mis_w > 0.0 { Some((mis / mis_w) as f32) } else { Some(whole.misfit) };
    if out.wpm.is_none() {
        out.wpm = Some(whole.est.wpm);
    }
    out
}

/// Decode one over from its analysis.
fn decode_analysed(bb: &Baseband, a: Analysis, carrier: Carrier, cfg: &DecoderConfig) -> DecodeResult {
    // the gate is tuned on the soft detector's evidence
    let gate = |a: &Analysis| if cfg.neural && cfg.soft_flips { non_morse(&Analysis { evidence: evidence_for(bb, &a.events, &a.det, &a.est), ..a.clone() }) } else { non_morse(a) };
    if cfg.non_morse_gate && gate(&a) {
        return DecodeResult {
            status: Status::LowConfidence,
            wpm: Some(a.est.wpm),
            carrier_hz: Some(carrier.freq_hz),
            timing_misfit: Some(a.misfit),
            ..DecodeResult::no_signal(Some(carrier.peak_db))
        };
    }
    let codes = cfg.codes.set();
    let (mut text, raw, segs, mut toks) = if cfg.lattice {
        let h = read_hyp(&a, cfg, true);
        let (text, segs) =
            if cfg.packs.is_empty() { (h.tokens.iter().map(|t| t.text.as_str()).collect::<String>().trim_end().to_string(), vec![]) } else { segments(&h, &cfg.packs) };
        let toks = codes.map(|c| annotate(&h.tokens, c)).unwrap_or_default();
        (text, h.tokens.into_iter().map(|t| t.raw).collect(), segs, toks)
    } else {
        let (t, r) = elements_to_text(&classify(&a.events, &a.est));
        let toks = codes.map(|c| annotate_text(&t, c)).unwrap_or_default();
        (t, r, vec![], toks)
    };
    let mut warnings = vec![];
    if let Some(w) = speed_out_of_range(bb, &a) {
        warnings.push(format!("keying at about {w:.0} WPM is outside the supported {:.0}-{:.0} WPM; the text is not reliable", morse_core::MIN_WPM, morse_core::MAX_WPM));
    }
    let status = if text.is_empty() || a.misfit > cfg.max_misfit || !warnings.is_empty() { Status::LowConfidence } else { Status::Ok };
    if status == Status::LowConfidence && !cfg.emit_low_confidence {
        text.clear();
        toks.clear();
    }
    DecodeResult {
        status,
        text,
        raw,
        carrier_hz: Some(carrier.freq_hz),
        wpm: Some(a.est.wpm),
        snr_db: Some(carrier.peak_db),
        timing_misfit: Some(a.misfit),
        segments: if status == Status::LowConfidence && !cfg.emit_low_confidence { vec![] } else { segs },
        tokens: toks,
        warnings,
    }
}

/// Decode a WAV file, or a `.y4m` video through the video front end (S1v).
pub fn decode_file(path: &Path, cfg: &DecoderConfig) -> Result<DecodeResult, DecodeError> {
    if crate::video::is_y4m(path) {
        return Ok(crate::video::decode_y4m_file(path, cfg)?.result);
    }
    Ok(decode_pcm(&read_wav(path)?, cfg))
}
