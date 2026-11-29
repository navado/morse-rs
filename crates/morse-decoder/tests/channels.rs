mod common;
use common::render;
use morse_decoder::{decode_channels, find_channels, ChannelMode, DecoderConfig, Pcm};

fn mix(a: &Pcm, b: &Pcm, gb: f32) -> Pcm {
    let n = a.samples.len().max(b.samples.len());
    let s = (0..n).map(|i| a.samples.get(i).copied().unwrap_or(0.0) + gb * b.samples.get(i).copied().unwrap_or(0.0)).collect();
    Pcm { sr: a.sr, samples: s }
}

#[test]
fn finds_and_decodes_two_stations() {
    let (a, _) = render("CQ TEST DL1ABC DL1ABC", 26.0, 700.0, Some(20.0), 8000);
    let (b, _) = render("5NN 14 TU", 32.0, 1000.0, None, 8000);
    let pcm = mix(&a, &b, 0.5);
    let ch = find_channels(&pcm, ChannelMode::All, 2.0);
    let fs: Vec<f32> = ch.iter().map(|c| c.freq_hz).collect();
    assert!(fs.iter().any(|f| (f - 700.0).abs() < 5.0) && fs.iter().any(|f| (f - 1000.0).abs() < 5.0), "{fs:?}");
    let r = decode_channels(&pcm, &DecoderConfig::default(), ChannelMode::TopN { n: 2, min_snr_db: 6.0 });
    let texts: Vec<&str> = r.iter().map(|(_, d)| d.text.as_str()).collect();
    assert_eq!(r.len(), 2, "{texts:?}");
    assert!(texts.contains(&"CQ TEST DL1ABC DL1ABC") && texts.contains(&"5NN 14 TU"), "{texts:?}");
    // strongest first
    assert!((r[0].0.freq_hz - 700.0).abs() < 5.0);
}

#[test]
fn strongest_mode_returns_one() {
    let (a, _) = render("PARIS", 20.0, 700.0, Some(20.0), 8000);
    let (b, _) = render("TEST", 20.0, 1200.0, None, 8000);
    let r = decode_channels(&mix(&a, &b, 0.3), &DecoderConfig::default(), ChannelMode::Strongest);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].1.text, "PARIS");
}

#[test]
fn noise_has_no_channels() {
    let s = vec![morse_core::KeySpan { on: false, start_s: 0.0, dur_s: 20.0 }];
    let ch = morse_synth::ChannelParams { snr_db: Some(0.0), seed: 5, ..Default::default() };
    let pcm = Pcm { sr: 8000, samples: morse_synth::render_audio(&s, &morse_synth::ToneParams::default(), &ch, 8000, 0.0).unwrap() };
    assert!(find_channels(&pcm, ChannelMode::All, 2.0).is_empty());
}

#[test]
fn weak_station_next_to_strong_one() {
    // wanted station 125 Hz from one 20 dB stronger (contest band spacing)
    let (weak, _) = render("CQ TEST DL1ABC DL1ABC", 30.0, 800.0, Some(25.0), 8000);
    let (strong, _) = render("TU 5NN 14 TEST 5NN 14 TU", 34.0, 925.0, None, 8000);
    let pcm = mix(&weak, &strong, 10.0);
    let r = decode_channels(&pcm, &DecoderConfig::default(), ChannelMode::All);
    let w = r.iter().find(|(c, _)| (c.freq_hz - 800.0).abs() < 10.0).expect("weak channel found");
    assert_eq!(w.1.text, "CQ TEST DL1ABC DL1ABC");
}
