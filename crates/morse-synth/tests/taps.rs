use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_synth::{expand_matrix, generate, render_taps, tap_events, taps_snr_ref_db, ChannelParams, Matrix, TapParams, Truth};

fn spans(text: &str, wpm: f32) -> Vec<morse_core::KeySpan> {
    timeline(&encode(text, EncodeOpts::default()).unwrap(), &TimingParams { wpm, ..Default::default() }).unwrap()
}

#[test]
fn clicks_sit_at_press_and_release() {
    let sp = spans("PARIS", 20.0);
    let sr = 16000;
    let lead = 0.3;
    let p = TapParams { bounce_prob: 0.0, ..Default::default() };
    let x = render_taps(&sp, &p, &ChannelParams::default(), sr, lead).unwrap();
    let end = sp.last().map(|s| s.start_s + s.dur_s).unwrap();
    assert_eq!(x.len(), ((2.0 * lead as f64 + end) * sr as f64).round() as usize);
    let ev = tap_events(&sp);
    assert_eq!(ev.len(), 2 * sp.iter().filter(|s| s.on).count());
    // energy in the 15 ms after each event vs the middle of each mark
    let e = |a: f64, b: f64| -> f64 {
        let (i, j) = (((lead as f64 + a) * sr as f64) as usize, ((lead as f64 + b) * sr as f64) as usize);
        x[i..j].iter().map(|v| (*v as f64).powi(2)).sum::<f64>()
    };
    for s in sp.iter().filter(|s| s.on) {
        let click = e(s.start_s, s.start_s + 0.015);
        let held = e(s.start_s + 0.025, (s.start_s + s.dur_s - 0.005).max(s.start_s + 0.026));
        assert!(click > 100.0 * held.max(1e-12), "press click {click} vs held {held}");
        assert!(e(s.start_s + s.dur_s, s.start_s + s.dur_s + 0.015) > 100.0 * held.max(1e-12));
    }
    assert!(x.iter().all(|v| v.abs() <= 1.0));
}

#[test]
fn snr_is_click_peak_over_noise_std_and_render_is_deterministic() {
    let sp = spans("E E", 20.0);
    let p = TapParams { seed: 3, ..Default::default() };
    let ch = ChannelParams { snr_db: Some(12.0), seed: 4, ..Default::default() };
    let x = render_taps(&sp, &p, &ch, 8000, 1.0).unwrap();
    // the first second is noise only
    let sd = (x[..7000].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / 7000.0).sqrt();
    let want = 0.5 / 10f64.powf(12.0 / 20.0);
    assert!((sd / want - 1.0).abs() < 0.05, "noise sd {sd} want {want}");
    assert_eq!(x, render_taps(&sp, &p, &ch, 8000, 1.0).unwrap());
    let other = render_taps(&sp, &TapParams { seed: 5, ..p }, &ch, 8000, 1.0).unwrap();
    assert_ne!(x, other, "the key colour follows the seed");
}

#[test]
fn bad_params_are_rejected() {
    let sp = spans("E", 20.0);
    let ch = ChannelParams::default();
    assert!(render_taps(&sp, &TapParams { amplitude: 0.0, ..Default::default() }, &ch, 8000, 0.1).is_err());
    assert!(render_taps(&sp, &TapParams { bounce_prob: 2.0, ..Default::default() }, &ch, 8000, 0.1).is_err());
    assert!(render_taps(&sp, &TapParams::default(), &ch, 1000, 0.1).is_err());
}

#[test]
fn matrix_taps_kind() {
    let m: Matrix = serde_json::from_str(
        r#"{"seed": 1, "words_per_case": [1, 2], "wpm": [10, 20], "snr_db": [null, 12], "jitter": [0.0],
            "audio": false, "sr": 8000, "lead_s": 0.2, "taps": {"reverb_rt60_s": 0.2}}"#,
    )
    .unwrap();
    let cases = expand_matrix(&m, "the quick brown fox").unwrap();
    assert_eq!(cases.len(), 4);
    assert!(cases.iter().all(|c| c.tags[0] == "kind=taps" && c.taps.is_some() && c.id.starts_with("k-")));
    assert!(cases.iter().all(|c| c.taps.unwrap().reverb_rt60_s <= 0.2));
    let dir = tempfile::tempdir().unwrap();
    let t = generate(&cases[0], dir.path()).unwrap();
    let back: Truth = serde_json::from_str(&std::fs::read_to_string(dir.path().join(format!("{}.truth.json", t.id))).unwrap()).unwrap();
    assert_eq!(back.taps, cases[0].taps);
    // with tone audio on as well, both kinds come out
    let both = expand_matrix(&Matrix { audio: true, ..m }, "the quick brown fox").unwrap();
    assert_eq!(both.len(), 8);
}

#[test]
fn snr_on_the_tone_scale() {
    assert!((taps_snr_ref_db(12.0, 16000) - 21.03).abs() < 0.01);
    assert!((taps_snr_ref_db(12.0, 8000) - 18.02).abs() < 0.01);
}
