mod common;
use common::render;
use morse_core::{encode, EncodeOpts};
use morse_decoder::{decode_file, decode_pcm, elements_to_text, DecoderConfig, Pcm, Status};

#[test]
fn lookup_roundtrip() {
    let e = encode("CQ DE W1ABC <SK>", EncodeOpts::default()).unwrap();
    let (text, raw) = elements_to_text(&e);
    assert_eq!(text, "CQ DE W1ABC <SK>");
    assert_eq!(raw[0], "-.-.");
    assert_eq!(raw[2], " ");
    let (t, _) = elements_to_text(
        &encode("E", EncodeOpts::default()).unwrap()[..1]
            .iter()
            .chain(
                [
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dit,
                    morse_core::Element::Gap1,
                    morse_core::Element::Dah,
                ]
                .iter(),
            )
            .copied()
            .collect::<Vec<_>>(),
    );
    assert_eq!(t, "*");
}

#[test]
fn decodes_clean_audio() {
    for wpm in [12.0, 20.0, 45.0] {
        let (pcm, _) = render("CQ DE W1ABC K", wpm, 700.0, None, 8000);
        let r = decode_pcm(&pcm, &DecoderConfig::default());
        assert_eq!(r.status, Status::Ok);
        assert_eq!(r.text, "CQ DE W1ABC K", "wpm {wpm}");
        assert!((r.wpm.unwrap() / wpm - 1.0).abs() < 0.05);
        assert!((r.carrier_hz.unwrap() - 700.0).abs() < 3.0);
    }
}

#[test]
fn decodes_44k_and_noisy() {
    let (pcm, _) = render("PARIS PARIS PARIS", 25.0, 900.0, Some(12.0), 44100);
    assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, "PARIS PARIS PARIS");
}

#[test]
fn silent_is_no_signal() {
    let r = decode_pcm(&Pcm { sr: 8000, samples: vec![0.0; 40000] }, &DecoderConfig::default());
    assert_eq!(r.status, Status::NoSignal);
    assert!(r.text.is_empty());
    let r = decode_pcm(&Pcm { sr: 8000, samples: vec![] }, &DecoderConfig::default());
    assert_eq!(r.status, Status::NoSignal);
}

#[test]
fn single_character() {
    let (pcm, _) = render("E", 20.0, 700.0, None, 8000);
    assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, "E");
}

#[test]
fn file_roundtrip() {
    let (pcm, _) = render("TEST", 18.0, 600.0, None, 8000);
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("t.wav");
    morse_synth::write_wav(&p, &pcm.samples, 8000).unwrap();
    assert_eq!(decode_file(&p, &DecoderConfig::default()).unwrap().text, "TEST");
}

#[test]
fn noise_floor_signal_is_low_confidence() {
    let (pcm, _) = render("CQ CQ DE W1ABC W1ABC K", 20.0, 700.0, Some(-6.0), 8000);
    let r = decode_pcm(&pcm, &DecoderConfig::default());
    assert_ne!(r.status, Status::Ok);
    assert!(r.text.is_empty());
    let r = decode_pcm(&pcm, &DecoderConfig { emit_low_confidence: true, ..Default::default() });
    assert!(r.status != Status::LowConfidence || !r.text.is_empty());
}

#[test]
fn tokens_match_batch_text_and_truth_times() {
    use morse_decoder::{analyse, baseband, find_carrier, tokens};
    let text = "CQ DE W1ABC K";
    let (pcm, spans) = common::render(text, 20.0, 700.0, Some(12.0), 8000);
    let batch = decode_pcm(&pcm, &DecoderConfig::default());
    let c = find_carrier(&pcm).unwrap();
    let a = analyse(&baseband(&pcm, c.freq_hz), &DecoderConfig::default(), None, false).unwrap();
    let toks = tokens(&a.events, &a.est, true);
    let joined: String = toks.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(joined, batch.text);
    // first mark of each character in the truth (shifted by the 0.5 s lead)
    let mut starts = vec![];
    let mut prev_off: Option<f64> = None;
    for s in &spans {
        if s.on && prev_off.is_none_or(|d| d > 2.0 * 0.06) {
            starts.push(s.start_s + 0.5);
        }
        prev_off = (!s.on).then_some(s.dur_s);
    }
    let chars: Vec<_> = toks.iter().filter(|t| t.text != " ").collect();
    assert_eq!(chars.len(), starts.len());
    for (t, s) in chars.iter().zip(&starts) {
        assert!((t.start_s - s).abs() < 0.03, "{} at {} vs {}", t.text, t.start_s, s);
        assert!(t.end_s > t.start_s);
    }
}

#[test]
fn open_trailing_character_needs_a_closed_gap() {
    use morse_decoder::{tokens, KeyEvent, TimingEstimate};
    let est = TimingEstimate { dit_s: 0.06, wpm: 20.0, mark_split_s: 0.1, char_split_s: 0.12, word_split_s: 0.3 };
    let ev = |v: &[(bool, f64)]| {
        let mut t = 0.0;
        v.iter()
            .map(|&(on, d)| {
                let e = KeyEvent { on, start_s: t, dur_s: d };
                t += d;
                e
            })
            .collect::<Vec<_>>()
    };
    let open = ev(&[(false, 0.5), (true, 0.06), (false, 0.06), (true, 0.18), (false, 0.05)]);
    assert!(tokens(&open, &est, false).is_empty());
    assert_eq!(tokens(&open, &est, true)[0].text, "A");
    let gap = ev(&[(false, 0.5), (true, 0.06), (false, 0.06), (true, 0.18), (false, 0.2)]);
    let t = tokens(&gap, &est, false);
    assert_eq!(t.len(), 1);
    assert_eq!((t[0].text.as_str(), t[0].raw.as_str()), ("A", ".-"));
    assert!((t[0].start_s - 0.5).abs() < 1e-9 && (t[0].end_s - 0.8).abs() < 1e-9);
    let words = ev(&[(true, 0.06), (false, 0.42), (true, 0.18), (false, 0.2)]);
    let t: Vec<String> = tokens(&words, &est, false).into_iter().map(|t| t.text).collect();
    assert_eq!(t, ["E", " ", "T"]);
}

#[test]
fn analyse_shifts_times_by_baseband_start() {
    use morse_decoder::{analyse, baseband, find_carrier};
    let (pcm, _) = common::render("PARIS PARIS", 20.0, 700.0, None, 8000);
    let c = find_carrier(&pcm).unwrap();
    let mut bb = baseband(&pcm, c.freq_hz);
    let a = analyse(&bb, &DecoderConfig::default(), None, false).unwrap();
    bb.start_s = 100.0;
    let b = analyse(&bb, &DecoderConfig::default(), None, false).unwrap();
    assert_eq!(a.events.len(), b.events.len());
    for (x, y) in a.events.iter().zip(&b.events) {
        assert!((y.start_s - x.start_s - 100.0).abs() < 1e-6);
    }
}

#[test]
fn deep_slow_fading_qsb() {
    use morse_synth::{render_audio, ChannelParams, ToneParams};
    let text = "CQ TEST DL1ABC DL1ABC CQ TEST DL1ABC DL1ABC TEST";
    for (wpm, hz) in [(20.0f32, 0.3f32), (30.0, 0.5)] {
        let s = common::spans(text, morse_core::TimingParams { wpm, ..Default::default() });
        // depth 0.6: amplitude swings between 1.0 and 0.4 (8 dB, the p90 of real
        // 40 m contest clips); 14 dB fades are left to the lattice decoder
        let ch = ChannelParams { snr_db: Some(20.0), fading_depth: 0.6, fading_hz: hz, seed: 3, ..Default::default() };
        let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ch, 8000, 0.5).unwrap() };
        let r = decode_pcm(&pcm, &DecoderConfig::default());
        assert_eq!(r.text, text, "wpm={wpm} fade {hz} Hz");
    }
}

fn with_digital_silence(gap_s: f32, snr: Option<f32>) -> Pcm {
    let (a, _) = render("CQ DE W1ABC K", 20.0, 700.0, snr, 8000);
    let (b, _) = render("TEST DE K1XYZ", 20.0, 700.0, snr, 8000);
    let mut s = a.samples.clone();
    s.extend(std::iter::repeat_n(0.0f32, (gap_s * 8000.0) as usize));
    s.extend_from_slice(&b.samples);
    Pcm { sr: 8000, samples: s }
}

#[test]
fn digital_silence_inside_a_clip_does_not_drop_the_rest() {
    for gap in [2.0f32, 4.0, 5.0, 6.0] {
        for snr in [None, Some(12.0)] {
            let r = decode_pcm(&with_digital_silence(gap, snr), &DecoderConfig::default());
            assert_eq!(r.text, "CQ DE W1ABC K TEST DE K1XYZ", "gap {gap} s, snr {snr:?}");
        }
    }
}
