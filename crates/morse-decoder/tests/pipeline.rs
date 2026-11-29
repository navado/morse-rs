mod common;
use common::render;
use morse_decoder::{decode_file, decode_pcm, elements_to_text, DecoderConfig, Pcm, Status};
use morse_core::{encode, EncodeOpts};

#[test]
fn lookup_roundtrip() {
    let e = encode("CQ DE W1ABC <SK>", EncodeOpts::default()).unwrap();
    let (text, raw) = elements_to_text(&e);
    assert_eq!(text, "CQ DE W1ABC <SK>");
    assert_eq!(raw[0], "-.-.");
    assert_eq!(raw[2], " ");
    let (t, _) = elements_to_text(&encode("E", EncodeOpts::default()).unwrap()[..1].iter().chain([morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dit, morse_core::Element::Gap1, morse_core::Element::Dah].iter()).copied().collect::<Vec<_>>());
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
