mod common;
use common::render;
use morse_decoder::{envelope, find_carrier, Pcm};

#[test]
fn finds_carrier_clean_and_noisy() {
    for f in [700.0f32, 1234.0] {
        for snr in [None, Some(0.0), Some(-6.0)] {
            let (pcm, _) = render("CQ CQ DE W1ABC W1ABC K", 20.0, f, snr, 8000);
            let c = find_carrier(&pcm).unwrap();
            assert!((c.freq_hz - f).abs() < 3.0, "f={f} snr={snr:?} got {}", c.freq_hz);
            assert!(c.present(), "f={f} snr={snr:?} peak {} thr {}", c.peak_db, c.threshold_db);
        }
    }
}

#[test]
fn finds_carrier_at_44k() {
    let (pcm, _) = render("PARIS PARIS", 25.0, 650.0, Some(10.0), 44100);
    assert!((find_carrier(&pcm).unwrap().freq_hz - 650.0).abs() < 3.0);
}

#[test]
fn noise_only_is_not_present() {
    let (mut pcm, _) = render("E", 20.0, 700.0, Some(0.0), 8000);
    // replace with pure noise of same kind: render silence
    let s = vec![morse_core::KeySpan { on: false, start_s: 0.0, dur_s: 10.0 }];
    let ch = morse_synth::ChannelParams { snr_db: Some(0.0), seed: 4, ..Default::default() };
    pcm.samples = morse_synth::render_audio(&s, &morse_synth::ToneParams::default(), &ch, 8000, 0.0).unwrap();
    assert!(!find_carrier(&pcm).unwrap().present());
}

#[test]
fn too_short_or_silent() {
    assert!(find_carrier(&Pcm { sr: 8000, samples: vec![0.0; 100] }).is_none());
    let c = find_carrier(&Pcm { sr: 8000, samples: vec![0.0; 80000] });
    assert!(c.map_or(true, |c| !c.present()));
}

#[test]
fn envelope_tracks_keying() {
    let (pcm, spans) = render("PARIS", 20.0, 700.0, None, 8000);
    let env = envelope(&pcm, 700.0, 0.005);
    assert!((env.rate_hz - 1000.0).abs() < 1e-3);
    let at = |t: f64| env.values[((t + 0.5) * env.rate_hz as f64) as usize];
    for s in &spans {
        let mid = s.start_s + s.dur_s / 2.0;
        if s.on {
            assert!(at(mid) > 0.4, "on at {mid}: {}", at(mid));
        } else {
            assert!(at(mid) < 0.05, "off at {mid}: {}", at(mid));
        }
    }
}
