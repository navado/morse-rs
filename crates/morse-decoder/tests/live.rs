//! Live session (M9) on synthetic sources: chunks with simulated capture
//! clocks, jitter, dropouts and repeats; audio, video and both.
mod common;

use common::spans;
use morse_core::{KeySpan, TimingParams};
use morse_decoder::live::{LiveConfig, LiveEvent, LiveSession, LiveText, RedecodeReason, Source};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};
use morse_synth::{render_audio, render_frames, ChannelParams, ToneParams, VideoParams};

const SR: u32 = 8000;
const LEAD: f32 = 0.5;

fn audio(text: &str, wpm: f32, snr: Option<f32>) -> (Vec<f32>, Vec<KeySpan>) {
    let s = spans(text, TimingParams { wpm, ..Default::default() });
    let ch = ChannelParams { snr_db: snr, seed: 5, ..Default::default() };
    (render_audio(&s, &ToneParams::default(), &ch, SR, LEAD).unwrap(), s)
}

/// Deterministic jitter in [-1, 1).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    }
}

struct Run {
    host: LiveText,
    evs: Vec<LiveEvent>,
}

impl Run {
    fn new() -> Self {
        Self { host: LiveText::default(), evs: vec![] }
    }
    fn take(&mut self, evs: Vec<LiveEvent>) {
        self.host.apply(&evs);
        self.evs.extend(evs);
    }
    fn redecodes(&self) -> Vec<(Source, RedecodeReason, bool, String)> {
        self.evs.iter().filter_map(|e| if let LiveEvent::Redecode { source, reason, ok, text, .. } = e { Some((*source, *reason, *ok, text.clone())) } else { None }).collect()
    }
}

/// Push `x` in `chunk`-sample chunks stamped `origin + i / SR` plus jitter
/// of up to `jitter_s`; chunks for which `drop(t)` holds are not delivered.
fn feed(s: &mut LiveSession, run: &mut Run, x: &[f32], origin: f64, chunk: usize, jitter_s: f64, drop: impl Fn(f64) -> bool) {
    let mut rng = Lcg(7);
    for (k, c) in x.chunks(chunk).enumerate() {
        let t = origin + (k * chunk) as f64 / SR as f64;
        let j = jitter_s * rng.next();
        if drop(t - origin) {
            continue;
        }
        s.push_audio(t + j, c, SR);
        run.take(s.poll());
    }
}

fn inline() -> LiveConfig {
    LiveConfig { background: false, ..Default::default() }
}

const MSG: &str = "CQ CQ DE W1ABC W1ABC PSE K";

#[test]
fn audio_with_jitter_decodes_like_the_stream_decoder() {
    let (x, _) = audio(MSG, 20.0, Some(15.0));
    // the plain stream decoder on the same audio
    let mut d = StreamDecoder::new(SR, StreamConfig::default());
    for c in x.chunks(160) {
        d.push(c);
        d.poll();
    }
    d.flush();
    assert_eq!(d.final_text(), MSG);
    for background in [false, true] {
        let mut s = LiveSession::new(LiveConfig { background, ..Default::default() });
        let mut run = Run::new();
        feed(&mut s, &mut run, &x, 1000.0, 160, 0.01, |_| false);
        run.take(s.finish());
        assert_eq!(run.host.final_text, MSG, "background={background}");
        assert!(run.host.partial.is_empty());
        let rd = run.redecodes();
        assert!(rd.iter().any(|r| r.0 == Source::Audio && r.1 == RedecodeReason::Lock && r.2), "{rd:?}");
        assert!(!run.evs.iter().any(|e| matches!(e, LiveEvent::Gap { .. })), "jitter is not a gap");
    }
}

#[test]
fn resampled_input_decodes() {
    let s0 = spans("TEST 48K", TimingParams { wpm: 22.0, ..Default::default() });
    let x = render_audio(&s0, &ToneParams::default(), &ChannelParams::default(), 48_000, LEAD).unwrap();
    let mut s = LiveSession::new(inline());
    let mut run = Run::new();
    for (k, c) in x.chunks(960).enumerate() {
        s.push_audio(k as f64 * 0.02, c, 48_000);
        run.take(s.poll());
    }
    run.take(s.finish());
    assert_eq!(run.host.final_text, "TEST 48K");
}

#[test]
fn words_sit_on_the_shared_clock_across_a_dropout() {
    // two overs with a 4 s pause; 2 s of the pause never arrive
    let p = TimingParams { wpm: 20.0, ..Default::default() };
    let a = spans("CQ DE W1ABC", p);
    let (xa, xb) = (render_audio(&a, &ToneParams::default(), &ChannelParams::default(), SR, LEAD).unwrap(), audio("TEST K", 20.0, None).0);
    // a receiver's noise floor in the pause (digital silence is not what a mic gives)
    let mut rng = Lcg(9);
    let pause: Vec<f32> = (0..4 * SR as usize).map(|_| 0.002 * rng.next() as f32).collect();
    let x: Vec<f32> = xa.iter().chain(&pause).chain(&xb).copied().collect();
    let gap_at = xa.len() as f64 / SR as f64 + 1.0;
    let origin = 5000.0;
    let mut s = LiveSession::new(inline());
    let mut run = Run::new();
    let mut seen_words = vec![];
    let mut rng = Lcg(3);
    for (k, c) in x.chunks(200).enumerate() {
        let t = k as f64 * 200.0 / SR as f64;
        if (gap_at..gap_at + 2.0).contains(&t) {
            continue;
        }
        s.push_audio(origin + t + 0.008 * rng.next(), c, SR);
        run.take(s.poll());
        seen_words = s.words();
    }
    let ws = seen_words;
    run.take(s.finish());
    assert_eq!(run.host.final_text, "CQ DE W1ABC TEST K");
    let gaps: Vec<f64> = run.evs.iter().filter_map(|e| if let LiveEvent::Gap { gap_s, .. } = e { Some(*gap_s) } else { None }).collect();
    assert_eq!(gaps.len(), 1, "{gaps:?}");
    assert!((gaps[0] - 2.0).abs() < 0.05, "{gaps:?}");
    // first mark of each over, on the shared clock
    let first = origin + LEAD as f64 + a[0].start_s;
    let second = origin + (xa.len() + pause.len()) as f64 / SR as f64 + LEAD as f64;
    let w0 = ws.iter().find(|w| w.text == "CQ").expect("CQ");
    let w3 = ws.iter().find(|w| w.text == "TEST").expect("TEST");
    assert!((w0.start_s - first).abs() < 0.03, "{} vs {first}", w0.start_s);
    assert!((w3.start_s - second).abs() < 0.03, "{} vs {second}", w3.start_s);
}

#[test]
fn repeated_chunks_are_dropped() {
    let (x, _) = audio("REPEAT TEST", 20.0, None);
    let mut s = LiveSession::new(inline());
    let mut run = Run::new();
    let chunk = 400;
    for (k, c) in x.chunks(chunk).enumerate() {
        let t = (k * chunk) as f64 / SR as f64;
        s.push_audio(t, c, SR);
        if k == 20 {
            // the host delivers the last two chunks again
            s.push_audio(t - 0.05, &x[(k - 1) * chunk..(k + 1) * chunk], SR);
        }
        run.take(s.poll());
    }
    run.take(s.finish());
    assert_eq!(run.host.final_text, "REPEAT TEST");
    assert!(run.evs.iter().any(|e| matches!(e, LiveEvent::Gap { gap_s, .. } if *gap_s < 0.0)));
}

#[test]
fn text_older_than_the_window_is_final() {
    // a 10 s window over ~40 s of text: finals come out while it runs, and a
    // re-decode requested at the end touches only the last 10 s
    let msg = "VVV DE W1ABC THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 73 SK";
    let (x, _) = audio(msg, 18.0, Some(20.0));
    let cfg = LiveConfig { window_s: 10.0, background: false, ..Default::default() };
    let mut s = LiveSession::new(cfg);
    let mut run = Run::new();
    let mut final_before = String::new();
    for (k, c) in x.chunks(160).enumerate() {
        s.push_audio(k as f64 * 0.02, c, SR);
        run.take(s.poll());
        if (k + 1) * 160 >= x.len() - SR as usize {
            final_before = run.host.final_text.clone();
            break;
        }
    }
    assert!(final_before.len() > msg.len() / 2, "finals while running: {final_before:?}");
    assert!(msg.starts_with(&final_before), "{final_before:?}");
    s.request_redecode();
    run.take(s.poll());
    let rd = run.redecodes();
    let last = rd.last().unwrap();
    assert_eq!(last.1, RedecodeReason::Request);
    assert!(last.2 && msg.contains(last.3.trim()), "{last:?}");
    // the window holds at most 10 s of audio
    assert!(s.stats().audio_ring <= 10 * SR as usize);
    let rest = &x[x.len() - SR as usize..];
    s.push_audio((x.len() - rest.len()) as f64 / SR as f64, rest, SR);
    run.take(s.finish());
    assert!(run.host.final_text.starts_with(&final_before));
    assert_eq!(run.host.final_text, msg);
}

#[test]
fn memory_stays_bounded_over_an_hour() {
    // an hour: a 6 s message every 90 s, silence (with a little noise) between
    let (msg, _) = audio("CQ DE W1ABC K", 25.0, Some(20.0));
    let cfg = LiveConfig { background: false, stream: StreamConfig { analysis_hop_s: 0.1, ..Default::default() }, ..Default::default() };
    let mut s = LiveSession::new(cfg);
    let mut host = LiveText::default();
    let chunk = 800usize; // 0.1 s
    let period = 90 * SR as usize;
    let mut rng = Lcg(11);
    let mut buf = vec![0.0f32; chunk];
    let mut max_bytes = 0;
    let mut max_tokens = 0;
    for k in 0..(3600 * SR as usize / chunk) {
        let i0 = k * chunk;
        for (j, v) in buf.iter_mut().enumerate() {
            let p = (i0 + j) % period;
            *v = msg.get(p).copied().unwrap_or(0.0) + 0.001 * rng.next() as f32;
        }
        s.push_audio(i0 as f64 / SR as f64, &buf, SR);
        host.apply(&s.poll());
        if k % 600 == 0 {
            let st = s.stats();
            assert!(st.audio_ring <= st.audio_ring_cap && st.audio_ring_cap == 30 * SR as usize);
            max_bytes = max_bytes.max(st.approx_bytes);
            max_tokens = max_tokens.max(st.tokens);
            assert!(st.audio_stream.unwrap().baseband_len <= 31 * 1000 + 64, "{st:?}");
        }
    }
    host.apply(&s.finish());
    assert!(max_bytes < 2_000_000, "{max_bytes}");
    assert!(max_tokens < 200, "{max_tokens}");
    assert_eq!(host.final_text.matches("CQ DE W1ABC K").count(), 40, "{}", host.final_text);
}

// ---------------------------------------------------------------- video

fn frames(text: &str, wpm: f32, p: &VideoParams) -> Vec<Vec<u8>> {
    render_frames(&spans(text, TimingParams { wpm, ..Default::default() }), p, LEAD).unwrap()
}

#[test]
fn video_finds_the_light_and_keeps_only_its_trace() {
    let p = VideoParams { noise_std: 2.0, ..Default::default() };
    let msg = "CQ DE M9 K";
    let f = frames(msg, 12.0, &p);
    let mut s = LiveSession::new(inline());
    let mut run = Run::new();
    let mut rng = Lcg(5);
    let mut max_frames = 0;
    for (k, fr) in f.iter().enumerate() {
        let t = 200.0 + (k as f64 + 0.5) / 30.0 + 0.004 * rng.next();
        s.push_frame(t, fr, 160, 120);
        run.take(s.poll());
        max_frames = max_frames.max(s.stats().video_frames);
    }
    let st = s.stats();
    assert_eq!(st.video_frames, 0, "grid frames dropped once the light is found");
    assert!(st.video_trace > 0);
    assert!(max_frames <= 30 * 31);
    let (roi, _) = s.light().expect("light");
    // synthetic light at 70,50 20x20
    assert!(roi[0] <= 72 && roi[0] + roi[2] >= 88 && roi[1] <= 52 && roi[1] + roi[3] >= 68, "{roi:?}");
    run.take(s.finish());
    assert_eq!(run.host.final_text, msg);
    assert!(run.redecodes().iter().any(|r| r.0 == Source::Video && r.1 == RedecodeReason::Light && r.2), "{:?}", run.redecodes());
}

#[test]
fn fusion_fills_an_audio_dropout_from_the_light() {
    let msg = "CQ CQ DE W1ABC W1ABC K";
    let wpm = 14.0;
    let (x, _) = audio(msg, wpm, Some(12.0));
    let p = VideoParams { noise_std: 2.0, ..Default::default() };
    let f = frames(msg, wpm, &p);
    let lag = 0.12; // camera latency: video timestamps late
    let drop = 5.0..7.5; // audio missing here (inside "W1ABC")
    let run_session = |with_video: bool| {
        let mut s = LiveSession::new(inline());
        let mut run = Run::new();
        let chunk = 320;
        let (mut ia, mut iv) = (0usize, 0usize);
        loop {
            let ta = (ia * chunk) as f64 / SR as f64;
            let tv = (iv as f64 + 0.5) / 30.0 + lag;
            let a_left = ia * chunk < x.len();
            let v_left = with_video && iv < f.len();
            if !a_left && !v_left {
                break;
            }
            if a_left && (!v_left || ta <= tv) {
                if !drop.contains(&ta) {
                    s.push_audio(ta, &x[ia * chunk..((ia + 1) * chunk).min(x.len())], SR);
                }
                ia += 1;
            } else {
                s.push_frame(tv, &f[iv], 160, 120);
                iv += 1;
            }
            run.take(s.poll());
        }
        // let the decoders see some silence after the message, as a live host would
        let end = x.len() as f64 / SR as f64;
        let quiet = vec![0.0f32; 2 * SR as usize];
        s.push_audio(end, &quiet, SR);
        run.take(s.finish());
        (run, s.lag_s())
    };
    let (alone, _) = run_session(false);
    assert_ne!(alone.host.final_text, msg, "the dropout must cost the audio something");
    let (fused, got_lag) = run_session(true);
    let got = got_lag.expect("aligned");
    assert!((got - lag).abs() < 0.03, "lag {got}");
    assert_eq!(fused.host.final_text, msg);
}

#[test]
fn redecode_window_matches_batch_decode() {
    let (x, _) = audio(MSG, 25.0, Some(10.0));
    let pcm = Pcm { sr: SR, samples: x };
    let batch = decode_pcm(&pcm, &DecoderConfig::default()).text;
    let r = morse_decoder::live::redecode_window(&pcm, 42.0, None, &DecoderConfig::default()).unwrap();
    let text: String = r.tokens.iter().map(|t| t.text.as_str()).collect();
    // the open end leaves out at most the last character
    assert!(batch.starts_with(&text) && batch.len() - text.len() <= 1, "{text:?} vs {batch:?}");
    assert!(r.tokens[0].start_s >= 42.0 + LEAD as f64 - 0.02);
}

#[test]
fn slow_light_at_low_frame_rate_recovers_its_polarity() {
    // 8 WPM at 15 fps: the first search window holds a single word gap and
    // reads the light as dark; the trace's word gaps must flip it back
    let p = VideoParams { fps: 15.0, noise_std: 4.0, exposure_drift: 0.05, seed: 1000, roi: (50, 40, 12, 12), ..Default::default() };
    let msg = "CQ CQ DE DL1ABC DL1ABC K CQ CQ DE DL1ABC DL1ABC K";
    let f = render_frames(&spans(msg, TimingParams { wpm: 8.0, ..Default::default() }), &p, 3.0).unwrap();
    let mut cfg = LiveConfig { sample_rate: 4000, redecode: false, background: false, fusion: false, ..Default::default() };
    cfg.video.grid_w = 32;
    let mut s = LiveSession::new(cfg);
    let mut run = Run::new();
    let mut pols = Vec::new();
    for (k, fr) in f.iter().enumerate() {
        s.push_frame((k as f64 + 0.5) / 15.0, fr, 160, 120);
        let evs = s.poll();
        pols.extend(evs.iter().filter_map(|e| if let LiveEvent::Light { polarity, .. } = e { Some(*polarity) } else { None }));
        run.take(evs);
    }
    run.take(s.finish());
    assert_eq!(pols.last(), Some(&morse_decoder::Polarity::Bright), "{pols:?}");
    assert_eq!(run.host.final_text, msg);
}
