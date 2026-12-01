mod common;
use std::collections::BTreeMap;

use common::render;
use morse_core::KeySpan;
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder, StreamEvent};
use morse_synth::{render_audio, ChannelParams, ToneParams};

/// Host side of the event contract.
#[derive(Default)]
struct Host {
    final_text: String,
    shown: BTreeMap<u64, String>,
}

impl Host {
    fn apply(&mut self, evs: &[StreamEvent]) {
        for e in evs {
            match e {
                StreamEvent::Partial { seg, text, .. } => {
                    assert!(self.shown.insert(*seg, text.clone()).is_none(), "partial reused seg {seg}");
                }
                StreamEvent::Revise { seg, text, .. } => {
                    let slot = self.shown.get_mut(seg).unwrap_or_else(|| panic!("revise of unknown seg {seg}"));
                    if text.is_empty() {
                        self.shown.remove(seg);
                    } else {
                        *slot = text.clone();
                    }
                }
                StreamEvent::Final { seg, text, .. } => {
                    self.shown.remove(seg);
                    self.final_text.push_str(text);
                }
                StreamEvent::Meta { .. } | StreamEvent::Code { .. } => {}
            }
        }
    }
    fn text(&self) -> String {
        self.final_text.clone() + &self.shown.values().cloned().collect::<String>()
    }
}

fn stream_all(pcm: &Pcm, chunk: usize, cfg: StreamConfig) -> (Vec<StreamEvent>, StreamDecoder) {
    let mut d = StreamDecoder::new(pcm.sr, cfg);
    let mut evs = vec![];
    for c in pcm.samples.chunks(chunk.max(1)) {
        d.push(c);
        evs.extend(d.poll());
    }
    evs.extend(d.flush());
    (evs, d)
}

const MSG: &str = "CQ CQ DE W1ABC W1ABC PSE K";

#[test]
fn host_replay_matches_and_final_equals_batch() {
    for wpm in [12.0, 20.0, 45.0] {
        for snr in [None, Some(12.0)] {
            let (pcm, _) = render(MSG, wpm, 700.0, snr, 8000);
            let batch = decode_pcm(&pcm, &DecoderConfig::default()).text;
            assert_eq!(batch, MSG);
            let mut d = StreamDecoder::new(8000, StreamConfig::default());
            let mut host = Host::default();
            for c in pcm.samples.chunks(160) {
                d.push(c);
                host.apply(&d.poll());
                assert_eq!(host.text(), d.text(), "wpm={wpm} snr={snr:?}");
            }
            host.apply(&d.flush());
            assert!(host.shown.is_empty());
            assert_eq!(host.final_text, batch, "wpm={wpm} snr={snr:?}");
            assert_eq!(d.final_text(), batch);
            assert_eq!(d.stats().shown, 0);
        }
    }
}

#[test]
fn events_do_not_depend_on_chunking() {
    let (pcm, _) = render(MSG, 25.0, 800.0, Some(12.0), 8000);
    let (base, _) = stream_all(&pcm, 160, StreamConfig::default());
    assert!(base.iter().any(|e| matches!(e, StreamEvent::Final { .. })));
    for chunk in [7, 4096, pcm.samples.len()] {
        let (evs, _) = stream_all(&pcm, chunk, StreamConfig::default());
        assert_eq!(evs, base, "chunk={chunk}");
    }
}

#[test]
fn push_everything_then_flush_equals_batch() {
    for sr in [8000u32, 44100] {
        let (pcm, _) = render(MSG, 18.0, 650.0, Some(12.0), sr);
        let mut d = StreamDecoder::new(sr, StreamConfig::default());
        d.push(&pcm.samples);
        let mut host = Host::default();
        host.apply(&d.flush());
        assert_eq!(host.final_text, decode_pcm(&pcm, &DecoderConfig::default()).text, "sr={sr}");
    }
}

fn noise(seconds: f64, seed: u64, sr: u32) -> Vec<f32> {
    let s = vec![KeySpan { on: false, start_s: 0.0, dur_s: seconds }];
    let ch = ChannelParams { snr_db: Some(12.0), seed, ..Default::default() };
    render_audio(&s, &ToneParams::default(), &ch, sr, 0.0).unwrap()
}

#[test]
fn noise_only_emits_no_text_and_stays_bounded() {
    let sr = 8000;
    let mut d = StreamDecoder::new(sr, StreamConfig::default());
    let mut max = d.stats();
    for k in 0..20 {
        // 10 minutes in 30 s blocks
        for c in noise(30.0, k, sr).chunks(800) {
            d.push(c);
            for e in d.poll() {
                assert!(!matches!(e, StreamEvent::Partial { .. } | StreamEvent::Final { .. }), "text from noise: {e:?}");
            }
            let s = d.stats();
            max.raw_len = max.raw_len.max(s.raw_len);
            max.baseband_len = max.baseband_len.max(s.baseband_len);
        }
    }
    assert!(max.raw_len <= 10 * sr as usize + 800, "{max:?}");
    assert!(max.baseband_len <= 31_000, "{max:?}");
    assert!(d.flush().iter().all(|e| matches!(e, StreamEvent::Meta { .. })));
}

#[test]
fn two_operators_after_silence() {
    let sr = 8000;
    let (a, _) = render("CQ DE W1ABC K", 20.0, 700.0, Some(20.0), sr);
    let (b, _) = render("W1ABC DE K9XYZ R", 32.0, 1100.0, Some(20.0), sr);
    let mut samples = a.samples.clone();
    samples.extend(noise(8.0, 3, sr).iter().map(|x| x * 0.0));
    samples.extend(&b.samples);
    let pcm = Pcm { sr, samples };
    let (evs, d) = stream_all(&pcm, 160, StreamConfig::default());
    let mut host = Host::default();
    host.apply(&evs);
    assert_eq!(host.final_text, "CQ DE W1ABC K W1ABC DE K9XYZ R");
    assert_eq!(d.final_text(), host.final_text);
    let wpms: Vec<f32> = evs.iter().filter_map(|e| if let StreamEvent::Meta { wpm: Some(w), .. } = e { Some(*w) } else { None }).collect();
    assert!(wpms.iter().any(|w| (w - 20.0).abs() < 1.5) && wpms.iter().any(|w| (w - 32.0).abs() < 2.0), "{wpms:?}");
}

#[test]
fn misuse_does_not_panic() {
    let mut d = StreamDecoder::new(8000, StreamConfig::default());
    assert!(d.poll().is_empty());
    d.push(&[]);
    assert!(d.flush().is_empty());
    assert!(d.flush().is_empty());
    let (pcm, _) = render("TEST", 20.0, 700.0, None, 8000);
    d.push(&pcm.samples);
    let mut host = Host::default();
    host.apply(&d.flush());
    assert_eq!(host.final_text, "TEST");
    assert!(d.flush().is_empty());
    let mut z = StreamDecoder::new(0, StreamConfig::default());
    z.push(&[0.0; 10]);
    let _ = z.flush();
}

#[test]
fn long_stream_is_bounded_and_correct() {
    let sr = 8000;
    let text = "VVV DE W1ABC TEST ".repeat(20);
    let (pcm, _) = render(text.trim(), 25.0, 700.0, Some(12.0), sr);
    let cfg = StreamConfig { history_s: 10.0, ..Default::default() };
    let mut d = StreamDecoder::new(sr, cfg);
    let mut host = Host::default();
    let (mut max_bb, mut max_shown) = (0, 0);
    for c in pcm.samples.chunks(400) {
        d.push(c);
        host.apply(&d.poll());
        max_bb = max_bb.max(d.stats().baseband_len);
        max_shown = max_shown.max(d.stats().shown);
    }
    host.apply(&d.flush());
    assert!(pcm.duration_s() > 120.0);
    assert!(max_bb <= 11_000, "baseband {max_bb}");
    assert!(max_shown <= 40, "shown {max_shown}");
    assert_eq!(host.final_text, text.trim());
}

#[test]
fn slow_long_words_keep_their_spaces() {
    // at 5 WPM characters are finalised by age (max_partial_s) mid-word;
    // the word gap that follows must still be emitted
    let text = "QTH IS NEAR BERLIN QRM HEAVY";
    let (pcm, _) = render(text, 5.0, 700.0, None, 8000);
    let (evs, d) = stream_all(&pcm, 160, StreamConfig::default());
    let mut host = Host::default();
    host.apply(&evs);
    assert_eq!(host.final_text, text);
    assert_eq!(d.final_text(), text);
}

#[test]
fn pinned_decoders_stream_each_station_of_a_band() {
    // the live band view: one pinned stream decoder per carrier the scanner found
    let (a, _) = render("CQ TEST DL1ABC DL1ABC", 26.0, 700.0, Some(20.0), 8000);
    let (b, _) = render("5NN 14 TU", 32.0, 1000.0, None, 8000);
    let n = a.samples.len().max(b.samples.len());
    let mix: Vec<f32> = (0..n).map(|i| a.samples.get(i).copied().unwrap_or(0.0) + 0.5 * b.samples.get(i).copied().unwrap_or(0.0)).collect();
    // the strong station alone would win an unpinned decoder; pin to each
    for (f, want) in [(700.0, "CQ TEST DL1ABC DL1ABC"), (1000.0, "5NN 14 TU")] {
        let mut d = StreamDecoder::pinned(8000, StreamConfig::default(), f);
        let mut host = Host::default();
        for c in mix.chunks(160) {
            d.push(c);
            host.apply(&d.poll());
        }
        host.apply(&d.flush());
        assert_eq!(host.text().trim(), want, "pinned at {f} Hz");
        assert_eq!(d.final_text().trim(), want);
    }
}

#[test]
fn pinned_decoder_on_an_empty_frequency_stays_silent() {
    let (a, _) = render("CQ TEST DL1ABC", 26.0, 700.0, Some(20.0), 8000);
    let mut d = StreamDecoder::pinned(8000, StreamConfig::default(), 1500.0);
    for c in a.samples.chunks(160) {
        d.push(c);
        d.poll();
    }
    d.flush();
    assert_eq!(d.final_text().trim(), "");
}

/// Two messages around `gap_s` of silence: exact digital zeros, or a
/// receiver's low noise floor (about -54 dB).
fn two_messages(gap_s: f32, snr: Option<f32>, zeros: bool) -> Pcm {
    let (a, _) = render("CQ DE W1ABC", 20.0, 700.0, snr, 8000);
    let (b, _) = render("TEST K", 20.0, 700.0, snr, 8000);
    let mut seed = 9u64;
    let gap = (0..(gap_s * 8000.0) as usize).map(|_| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        if zeros {
            0.0
        } else {
            0.002 * ((seed >> 11) as f64 / (1u64 << 52) as f64 - 1.0) as f32
        }
    });
    let mut s = a.samples;
    s.extend(gap);
    s.extend_from_slice(&b.samples);
    Pcm { sr: 8000, samples: s }
}

fn words(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn digital_silence_inside_a_stream_does_not_drop_the_rest() {
    for gap in [4.0f32, 6.0, 8.0] {
        for snr in [None, Some(12.0)] {
            let (_, d) = stream_all(&two_messages(gap, snr, true), 160, StreamConfig::default());
            assert_eq!(words(d.final_text()), "CQ DE W1ABC TEST K", "gap {gap} s, snr {snr:?}");
        }
    }
}

/// The silence reset (5 s after the last mark) used to fire while the
/// first mark of the next over was still down and finalise it as a short
/// mark: `CQ DE W1ABC E TEST K` or `... T EST K`.
#[test]
fn a_silence_reset_at_the_next_overs_onset_adds_no_character() {
    for gi in 0..8 {
        let gap = 3.7 + 0.1 * gi as f32;
        for snr in [Some(20.0), Some(6.0)] {
            for zeros in [false, true] {
                let (_, d) = stream_all(&two_messages(gap, snr, zeros), 200, StreamConfig::default());
                assert_eq!(words(d.final_text()), "CQ DE W1ABC TEST K", "gap {gap} s, snr {snr:?}, zeros {zeros}");
            }
        }
    }
}
