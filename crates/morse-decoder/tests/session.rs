//! M10 session state: snapshot / resume, priors, staleness, format and migration.

mod common;

use morse_decoder::{
    decay, decode_pcm, decode_pcm_with_priors, migrate_with, DecoderConfig, FrontEnd, Pcm, Priors, SessionError, SessionState, SnapshotOptions, StreamConfig, StreamDecoder,
    StreamEvent, SESSION_MAGIC, SESSION_VERSION,
};
use morse_synth::{render_audio, ChannelParams, QrmTone, ToneParams};
use serde_json::{json, Value};

const SR: u32 = 8000;
const FIXTURE: &str = include_str!("fixtures/session-v1.json");
const MINIMAL: &str = include_str!("fixtures/session-v1-minimal.json");

fn stream(d: &mut StreamDecoder, pcm: &Pcm) -> Vec<(f64, StreamEvent)> {
    let mut out = vec![];
    let mut n = 0;
    for c in pcm.samples.chunks(160) {
        d.push(c);
        n += c.len();
        out.extend(d.poll().into_iter().map(|e| (n as f64 / SR as f64, e)));
    }
    out.extend(d.flush().into_iter().map(|e| (n as f64 / SR as f64, e)));
    out
}

fn first_meta(ev: &[(f64, StreamEvent)]) -> Option<(f64, f32, f32)> {
    ev.iter().find_map(|(t, e)| match e {
        StreamEvent::Meta { carrier_hz: Some(c), wpm: Some(w), .. } => Some((*t, *c, *w)),
        _ => None,
    })
}

fn last_meta(ev: &[(f64, StreamEvent)]) -> Option<(f32, f32)> {
    ev.iter().rev().find_map(|(_, e)| match e {
        StreamEvent::Meta { carrier_hz: Some(c), wpm: Some(w), .. } => Some((*c, *w)),
        _ => None,
    })
}

/// A snapshot of a decoder that heard `text` from a station at `wpm`, `freq`.
fn learned(text: &str, wpm: f32, freq: f32) -> SessionState {
    let (pcm, _) = common::render(text, wpm, freq, Some(12.0), SR);
    let mut d = StreamDecoder::new(SR, StreamConfig::default());
    stream(&mut d, &pcm);
    d.snapshot()
}

#[test]
fn fixture_v1_keeps_loading() {
    let s = SessionState::from_json(FIXTURE).unwrap();
    assert_eq!(s.version, 1);
    assert_eq!(s.header.sample_rate, Some(8000));
    let c = &s.channels[0];
    assert_eq!(c.front_end, FrontEnd::Tone);
    assert_eq!(c.carrier_hz, Some(702.5));
    let t = c.timing.as_ref().unwrap();
    assert_eq!(t.wpm, 22.1);
    assert_eq!(t.space_means_s[2], 0.3811);
    assert_eq!(s.alphabet.current.as_deref(), Some("en"));
    assert_eq!(s.text_context.as_deref(), Some("DE W1ABC K"));
    // fresh: everything carried over, weakened only by the channel's 2.12 s of silence
    let p = Priors::from_session(&s, 0.0, 600.0);
    assert_eq!(p.wpm, Some(22.1));
    assert_eq!(p.carrier_hz, Some(702.5));
    assert_eq!(p.front_end, Some(FrontEnd::Tone));
    assert!((p.weight - 0.92 * decay(2.12, 600.0)).abs() < 1e-6, "{}", p.weight);
    assert!(p.lock_hz().is_some());
    // the minimal v1 file: only the header, every belief defaulted
    let m = SessionState::from_json(MINIMAL).unwrap();
    assert!(m.channels.is_empty() && m.text_context.is_none());
    assert!(Priors::from_session(&m, 0.0, 600.0).is_empty());
}

#[test]
fn versions_and_errors() {
    let mut v: Value = serde_json::from_str(FIXTURE).unwrap();
    v["version"] = json!(SESSION_VERSION + 1);
    let e = SessionState::from_value(v.clone()).unwrap_err();
    assert_eq!(e, SessionError::Newer { found: SESSION_VERSION + 1 });
    assert!(e.to_string().contains("newer than this decoder"), "{e}");
    v.as_object_mut().unwrap().remove("version");
    assert_eq!(SessionState::from_value(v).unwrap_err(), SessionError::NoVersion);
    assert!(matches!(SessionState::from_json("{"), Err(SessionError::Invalid(_))));
    assert_eq!(SessionState::from_bytes(b"XXXX\x00").unwrap_err(), SessionError::Magic);
    // unknown fields (a newer v1 writer) are ignored
    let mut v: Value = serde_json::from_str(FIXTURE).unwrap();
    v["channels"][0]["new_belief"] = json!(1);
    v["future"] = json!({"x": 1});
    assert!(SessionState::from_value(v).is_ok());
}

/// How a v2 schema would be added: one step per version in the chain; a
/// v1 file is upgraded on read and v1 fixtures keep loading.
#[test]
fn migration_chain_upgrades_v1() {
    fn v1_to_v2(mut v: Value) -> Result<Value, SessionError> {
        // e.g. v2 renames `text_context` to `context` and adds `channels[].id`
        let o = v.as_object_mut().ok_or(SessionError::Invalid("not an object".into()))?;
        if let Some(t) = o.remove("text_context") {
            o.insert("context".into(), t);
        }
        for (i, c) in o.get_mut("channels").and_then(Value::as_array_mut).into_iter().flatten().enumerate() {
            c["id"] = json!(i);
        }
        Ok(v)
    }
    let v: Value = serde_json::from_str(FIXTURE).unwrap();
    let up = migrate_with(v.clone(), &[v1_to_v2]).unwrap();
    assert_eq!(up["version"], json!(2));
    assert_eq!(up["context"], json!("DE W1ABC K"));
    assert_eq!(up["channels"][0]["id"], json!(0));
    // already current: untouched; newer than the chain: rejected
    let mut v2 = up.clone();
    assert_eq!(migrate_with(v2.clone(), &[v1_to_v2]).unwrap(), up);
    v2["version"] = json!(3);
    assert!(matches!(migrate_with(v2, &[v1_to_v2]), Err(SessionError::Newer { found: 3 })));
    // with today's (empty) chain a v1 file passes as is
    assert_eq!(morse_decoder::migrate(v.clone()).unwrap(), v);
}

#[test]
fn snapshot_holds_what_was_learned_and_round_trips() {
    let s = learned("CQ CQ DE W1ABC W1ABC K", 22.0, 650.0);
    assert_eq!(s.version, SESSION_VERSION);
    let c = &s.channels[0];
    assert!((c.carrier_hz.unwrap() - 650.0).abs() < 10.0, "{c:?}");
    let t = c.timing.as_ref().unwrap();
    assert!((t.wpm - 22.0).abs() < 2.0, "{t:?}");
    assert!((t.dah_ratio - 3.0).abs() < 0.4, "{t:?}");
    assert!(c.confidence > 0.5, "{c:?}");
    assert!(c.snr_db.is_some_and(|x| x > 6.0));
    assert!(c.detector.peak_level > c.detector.noise_floor);
    assert_eq!(s.alphabet.current.as_deref(), Some("en"));
    assert!(s.alphabet.posterior["en"] > 0.9);
    assert!(s.text_context.as_deref().is_some_and(|t| t.ends_with("W1ABC K")), "{:?}", s.text_context);
    // JSON and binary carry the same tree; binary is smaller
    let j = s.to_json();
    assert_eq!(SessionState::from_json(&j).unwrap(), s);
    let b = s.to_bytes();
    assert!(b.starts_with(SESSION_MAGIC));
    assert_eq!(SessionState::from_bytes(&b).unwrap(), s);
    assert_eq!(SessionState::from_bytes(j.as_bytes()).unwrap(), s);
    assert!(b.len() < j.len(), "{} vs {}", b.len(), j.len());
    assert!(j.len() < 4096, "a few KB per channel: {}", j.len());
}

#[test]
fn privacy_option_leaves_text_out() {
    let (pcm, _) = common::render("PARIS PARIS", 20.0, 700.0, None, SR);
    let mut d = StreamDecoder::new(SR, StreamConfig::default());
    stream(&mut d, &pcm);
    let s = d.snapshot_with(SnapshotOptions { text_context: false, now_unix_ms: Some(5) });
    assert!(s.text_context.is_none());
    assert_eq!(s.header.created_unix_ms, Some(5));
    assert!(!s.to_json().contains("PARIS"));
}

#[test]
fn fresh_snapshot_locks_at_once() {
    let s = learned("CQ CQ DE W1ABC W1ABC K", 22.0, 650.0);
    let text = "TEST DE W1ABC";
    let (pcm, _) = common::render(text, 22.0, 650.0, Some(6.0), SR);
    let mut cold = StreamDecoder::new(SR, StreamConfig::default());
    let ec = stream(&mut cold, &pcm);
    let now = s.header.created_unix_ms;
    let mut warm = StreamDecoder::resume_with(SR, StreamConfig::default(), &s, 600.0, now);
    let ew = stream(&mut warm, &pcm);
    let (tc, _, _) = first_meta(&ec).unwrap();
    let (tw, cw, _) = first_meta(&ew).unwrap();
    assert!(tw < tc, "resumed first meta at {tw}, cold at {tc}");
    assert!((cw - 650.0).abs() < 10.0);
    assert_eq!(warm.final_text(), text);
    // a resumed decoder's snapshot carries the station on
    let s2 = warm.snapshot();
    assert!((s2.channels[0].carrier_hz.unwrap() - 650.0).abs() < 10.0);
}

#[test]
fn stale_snapshot_is_ignored_and_empty_priors_change_nothing() {
    let s = learned("CQ CQ DE W1ABC K", 22.0, 650.0);
    let (pcm, _) = common::render("TEST DE K1XYZ", 30.0, 820.0, Some(6.0), SR);
    let mut cold = StreamDecoder::new(SR, StreamConfig::default());
    let ec = stream(&mut cold, &pcm);
    // two hours at a 10 min half-life: below MIN_WEIGHT, nothing is kept
    let later = s.header.created_unix_ms.map(|t| t + 7_200_000);
    let p = Priors::from_session(&s, s.elapsed_s(later).unwrap(), 600.0);
    assert!(p.is_empty(), "{p:?}");
    let mut stale = StreamDecoder::resume_with(SR, StreamConfig::default(), &s, 600.0, later);
    assert_eq!(stream(&mut stale, &pcm), ec);
    let mut empty = StreamDecoder::with_priors(SR, StreamConfig::default(), &Priors::default());
    assert_eq!(stream(&mut empty, &pcm), ec);
    let cfg = DecoderConfig::default();
    assert_eq!(decode_pcm_with_priors(&pcm, &cfg, &Priors::default()), decode_pcm(&pcm, &cfg));
}

#[test]
fn half_life() {
    assert_eq!(decay(0.0, 600.0), 1.0);
    assert!((decay(600.0, 600.0) - 0.5).abs() < 1e-6);
    assert!((decay(1200.0, 600.0) - 0.25).abs() < 1e-6);
    let s = SessionState::from_json(FIXTURE).unwrap();
    // half an hour at 10 min: weight 0.115, a hint, no immediate lock
    let p = Priors::from_session(&s, 1800.0, 600.0);
    assert!(p.weight < 0.5 && p.weight > 0.05, "{}", p.weight);
    assert!(p.lock_hz().is_none() && p.carrier_hz.is_some());
    assert!(p.speed().unwrap().strength < 2.0);
}

#[test]
fn wrong_speed_prior_is_outvoted() {
    let text = "CQ CQ DE W1ABC W1ABC K";
    let (pcm, _) = common::render(text, 20.0, 700.0, Some(12.0), SR);
    for wpm in [40.0, 10.0] {
        let p = Priors { wpm: Some(wpm), carrier_hz: Some(700.0), ..Default::default() };
        let mut d = StreamDecoder::with_priors(SR, StreamConfig::default(), &p);
        let ev = stream(&mut d, &pcm);
        let (_, w) = last_meta(&ev).unwrap();
        assert!((w - 20.0).abs() < 2.0, "prior {wpm}: ended at {w} WPM");
        assert_eq!(d.final_text(), text, "prior {wpm}");
    }
}

#[test]
fn wrong_carrier_prior_moves_to_the_signal() {
    let text = "CQ CQ DE W1ABC W1ABC K";
    let (pcm, _) = common::render(text, 20.0, 700.0, Some(12.0), SR);
    let p = Priors { wpm: Some(20.0), carrier_hz: Some(1000.0), ..Default::default() };
    let mut d = StreamDecoder::with_priors(SR, StreamConfig::default(), &p);
    let ev = stream(&mut d, &pcm);
    let (c, _) = last_meta(&ev).unwrap();
    assert!((c - 700.0).abs() < 10.0, "{c}");
    assert_eq!(d.final_text(), text);
}

fn with_qrm(text: &str, other: &str) -> Pcm {
    let p = morse_core::TimingParams { wpm: 20.0, ..Default::default() };
    let spans = morse_core::timeline(&morse_core::encode(text, morse_core::EncodeOpts::default()).unwrap(), &p).unwrap();
    let ch = ChannelParams { snr_db: Some(12.0), seed: 3, qrm: vec![QrmTone { freq_hz: 950.0, rel_db: 4.0, wpm: 26.0, text: other.into() }], ..Default::default() };
    Pcm { sr: SR, samples: render_audio(&spans, &ToneParams { freq_hz: 700.0, ..Default::default() }, &ch, SR, 0.5).unwrap() }
}

#[test]
fn carrier_prior_picks_the_wanted_station_under_qrm() {
    let text = "CQ DE W1ABC K";
    let pcm = with_qrm(text, "TEST TEST DE K9ZZZ K9ZZZ TEST");
    let cfg = DecoderConfig::default();
    let cold = decode_pcm(&pcm, &cfg);
    assert!((cold.carrier_hz.unwrap() - 950.0).abs() < 20.0, "cold picks the stronger station: {cold:?}");
    let p = Priors { carrier_hz: Some(700.0), ..Default::default() };
    let r = decode_pcm_with_priors(&pcm, &cfg, &p);
    assert_eq!(r.text, text, "{r:?}");
    let mut d = StreamDecoder::with_priors(SR, StreamConfig::default(), &p);
    stream(&mut d, &pcm);
    assert_eq!(d.final_text(), text);
}

#[test]
fn priors_json_and_alphabets() {
    let p: Priors = serde_json::from_str(r#"{"wpm":22,"alphabet":"latin"}"#).unwrap();
    assert_eq!(p.weight, 1.0);
    assert_eq!(p.wpm, Some(22.0));
    assert_eq!(p.pack_ids().unwrap(), vec!["en".to_string()]);
    let mut cfg = DecoderConfig::default();
    p.apply(&mut cfg).unwrap();
    assert!(cfg.packs.is_empty(), "latin alone is the default");
    let bad = Priors { alphabet: Some("klingon".into()), ..Default::default() };
    assert!(bad.pack_ids().unwrap_err().contains("klingon"));
    assert!(Priors { packs: vec!["xx".into()], ..Default::default() }.apply(&mut cfg).is_err());
}

#[test]
fn code_packs_carry_over() {
    let mut cfg = StreamConfig::default();
    cfg.decoder.codes = morse_decoder::ActiveCodes::from_ids(&["ham-q", "callsign"]).unwrap();
    let (pcm, _) = common::render("CQ DE W1ABC K", 22.0, 650.0, Some(12.0), SR);
    let mut d = StreamDecoder::new(SR, cfg);
    stream(&mut d, &pcm);
    let s = d.snapshot();
    assert_eq!(s.alphabet.active_codes, ["ham-q", "callsign"]);
    let p = Priors::from_session(&s, 0.0, 600.0);
    let mut c = DecoderConfig::default();
    p.apply(&mut c).unwrap();
    assert_eq!(c.codes, cfg.decoder.codes);
    // an explicit choice wins; the v1 fixture has no codes and still loads
    let mut own = DecoderConfig { codes: morse_decoder::ActiveCodes::from_ids(&["contest"]).unwrap(), ..Default::default() };
    p.apply(&mut own).unwrap();
    assert_eq!(own.codes.list().len(), 1);
    assert!(SessionState::from_json(FIXTURE).unwrap().alphabet.active_codes.is_empty());
    assert!(Priors { codes: vec!["nope".into()], ..Default::default() }.pack_ids().is_err());
}

#[test]
fn snapshot_from_batch_result() {
    let (pcm, _) = common::render("CQ DE W1ABC K", 25.0, 600.0, Some(12.0), SR);
    let cfg = DecoderConfig::default();
    let r = decode_pcm(&pcm, &cfg);
    let s = SessionState::from_result(&r, FrontEnd::Tone, &cfg);
    let p = Priors::from_session(&s, 0.0, 600.0);
    assert!((p.wpm.unwrap() - 25.0).abs() < 2.0);
    assert!((p.carrier_hz.unwrap() - 600.0).abs() < 10.0);
    assert_eq!(decode_pcm_with_priors(&pcm, &cfg, &p).text, r.text);
}
