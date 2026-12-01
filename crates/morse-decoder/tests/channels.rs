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

fn render_drift(text: &str, wpm: f32, freq: f32, drift: f32, snr: Option<f32>, seed: u64) -> Pcm {
    let s = common::spans(text, morse_core::TimingParams { wpm, ..Default::default() });
    let tone = morse_synth::ToneParams { freq_hz: freq, drift_hz_per_s: drift, ..Default::default() };
    let ch = morse_synth::ChannelParams { snr_db: snr, seed, ..Default::default() };
    Pcm { sr: 8000, samples: morse_synth::render_audio(&s, &tone, &ch, 8000, 0.5).unwrap() }
}

#[test]
fn two_stations_125_hz_apart_both_decode_exactly() {
    use morse_decoder::decode_pcm_channels;
    let ta = "CQ TEST DL1ABC DL1ABC";
    let tb = "TU 5NN 14 TEST 5NN 14 TU";
    for rel_db in [0.0f32, -20.0] {
        let (a, _) = render(ta, 30.0, 800.0, Some(25.0), 8000);
        let (b, _) = render(tb, 34.0, 925.0, None, 8000);
        // `a` is the weaker one by rel_db (b scaled up)
        let pcm = mix(&a, &b, 10f32.powf(-rel_db / 20.0));
        let r = decode_pcm_channels(&pcm, &DecoderConfig::default());
        let at = |f: f32| r.iter().find(|c| (c.channel.freq_hz - f).abs() < 10.0).map(|c| c.result.text.clone());
        assert_eq!(at(800.0).as_deref(), Some(ta), "rel {rel_db} dB: {r:?}");
        assert_eq!(at(925.0).as_deref(), Some(tb), "rel {rel_db} dB: {r:?}");
        let ids: Vec<usize> = r.iter().map(|c| c.channel.id).collect();
        assert_eq!(ids, (0..r.len()).collect::<Vec<_>>());
    }
}

#[test]
fn top_n_returns_the_two_strongest() {
    let (a, _) = render("PARIS", 20.0, 700.0, Some(25.0), 8000);
    let (b, _) = render("TEST", 20.0, 1000.0, None, 8000);
    let (c, _) = render("CQ", 20.0, 1400.0, None, 8000);
    let pcm = mix(&mix(&a, &b, 0.6), &c, 0.3);
    let ch = find_channels(&pcm, ChannelMode::TopN { n: 2, min_snr_db: 6.0 }, 2.0);
    let fs: Vec<f32> = ch.iter().map(|c| c.freq_hz).collect();
    assert_eq!(fs.len(), 2, "{fs:?}");
    assert!((fs[0] - 700.0).abs() < 5.0 && (fs[1] - 1000.0).abs() < 5.0, "{fs:?}");
}

const DRIFT_TEXT: &str = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 CQ DE SM5XYZ K \
GM OM TNX FER CALL UR RST 579 NAME LARS QTH UPPSALA HW CPY BK PSE QSL VIA BURO 73 ES GL SK";

#[test]
fn drift_of_2_hz_per_s_over_60_s_stays_tracked() {
    use morse_decoder::{decode_pcm, decode_pcm_channels};
    let pcm = render_drift(DRIFT_TEXT, 25.0, 640.0, 2.0, Some(12.0), 21);
    assert!(pcm.duration_s() > 55.0, "{}", pcm.duration_s());
    let r = decode_pcm(&pcm, &DecoderConfig::default());
    let e = cer(DRIFT_TEXT, &r.text);
    assert!(e < 0.01, "CER {e:.4}: {}", r.text);
    // without tracking the carrier leaves the filter
    let off = decode_pcm(&pcm, &DecoderConfig { track_drift: false, ..Default::default() });
    assert!(cer(DRIFT_TEXT, &off.text) > 0.2, "{}", off.text);
    // the smeared spectrum is decoded once, not once per peak
    let ch = decode_pcm_channels(&pcm, &DecoderConfig::default());
    let good: Vec<_> = ch.iter().filter(|c| !c.result.text.is_empty()).collect();
    assert_eq!(good.len(), 1, "{:?}", ch.iter().map(|c| (c.channel.freq_hz, c.result.text.clone())).collect::<Vec<_>>());
    let (lo, hi) = good[0].channel.freq_range_hz;
    assert!(hi - lo > 100.0, "{lo}..{hi}");
}

fn cer(r: &str, h: &str) -> f64 {
    let (r, h): (Vec<char>, Vec<char>) = (r.chars().collect(), h.chars().collect());
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for (i, a) in r.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, b) in h.iter().enumerate() {
            cur.push((prev[j] + (a != b) as usize).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len().max(1) as f64
}
