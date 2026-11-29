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
    assert!(c.is_none_or(|c| !c.present()));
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

#[test]
fn carrier_search_chunked_matches_batch() {
    use morse_decoder::CarrierSearch;
    let (pcm, _) = render("CQ DE W1ABC K", 20.0, 700.0, Some(6.0), 8000);
    let want = find_carrier(&pcm).unwrap();
    let mut cs = CarrierSearch::new(pcm.sr, None);
    for c in pcm.samples.chunks(37) {
        cs.push(c);
    }
    let got = cs.current(2.0).unwrap();
    assert!((got.freq_hz - want.freq_hz).abs() < 1e-3, "{got:?} vs {want:?}");
    assert!((got.peak_db - want.peak_db).abs() < 1e-3, "{got:?} vs {want:?}");
    assert!((got.threshold_db - want.threshold_db).abs() < 1e-3);
}

#[test]
fn mixer_chunked_matches_baseband() {
    use morse_decoder::{baseband, Mixer};
    for sr in [8000u32, 44100] {
        let (pcm, _) = render("PARIS", 20.0, 700.0, Some(10.0), sr);
        let want = baseband(&pcm, 700.0);
        for chunk in [7usize, 4096] {
            let mut m = Mixer::new(sr, 700.0);
            let mut out = Vec::new();
            for c in pcm.samples.chunks(chunk) {
                m.push(c, &mut out);
            }
            assert_eq!(out, want.values, "sr={sr} chunk={chunk}");
        }
        assert!((want.rate_hz - sr as f64 / (sr as f64 / 1000.0).round()).abs() < 1e-9);
    }
}

#[test]
fn forgetting_search_finds_late_signal() {
    use morse_decoder::CarrierSearch;
    let noise = {
        let s = vec![morse_core::KeySpan { on: false, start_s: 0.0, dur_s: 60.0 }];
        let ch = morse_synth::ChannelParams { snr_db: Some(0.0), seed: 4, ..Default::default() };
        morse_synth::render_audio(&s, &morse_synth::ToneParams::default(), &ch, 8000, 0.0).unwrap()
    };
    let (sig, _) = render("PARIS PARIS PARIS", 20.0, 900.0, Some(0.0), 8000);
    let mut cs = CarrierSearch::new(8000, Some(4.0));
    cs.push(&noise);
    assert!(!cs.current(2.0).unwrap().present());
    let mut found_at = None;
    for (i, c) in sig.samples.chunks(800).enumerate() {
        cs.push(c);
        if let Some(c) = cs.current(2.0).filter(|c| c.present() && (c.freq_hz - 900.0).abs() < 5.0) {
            let _ = c;
            found_at = Some(i as f64 * 0.1);
            break;
        }
    }
    let t = found_at.expect("never found");
    assert!(t <= 3.0, "found after {t} s");
}

#[test]
fn envelope_bb_matches_envelope() {
    use morse_decoder::{baseband, envelope_bb};
    let (pcm, _) = render("PARIS", 20.0, 700.0, None, 8000);
    let a = envelope(&pcm, 700.0, 0.01);
    let b = envelope_bb(&baseband(&pcm, 700.0), 0.01);
    assert_eq!(a, b);
}
