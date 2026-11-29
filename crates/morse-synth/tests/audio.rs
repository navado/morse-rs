use morse_core::{dit_s, encode, timeline, EncodeOpts, KeySpan, TimingParams};
use morse_synth::{effective_rise, render_audio, ChannelParams, QrmTone, ToneParams};

const SR: u32 = 8000;

fn spans(text: &str, wpm: f32) -> Vec<KeySpan> {
    let p = TimingParams { wpm, ..Default::default() };
    timeline(&encode(text, EncodeOpts::default()).unwrap(), &p).unwrap()
}

fn goertzel(x: &[f32], f: f32, sr: u32) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f as f64 / sr as f64;
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &v in x {
        let s = v as f64 + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - c * s1 * s2
}

fn clean() -> ChannelParams {
    ChannelParams::default()
}

#[test]
fn tone_at_requested_frequency() {
    let tone = ToneParams { freq_hz: 700.0, ..Default::default() };
    let x = render_audio(&spans("PARIS", 20.0), &tone, &clean(), SR, 0.2).unwrap();
    assert!(goertzel(&x, 700.0, SR) > 1000.0 * goertzel(&x, 600.0, SR));
}

#[test]
fn length_includes_leads() {
    let s = spans("PARIS ", 20.0);
    let x = render_audio(&s, &ToneParams::default(), &clean(), SR, 0.5).unwrap();
    assert_eq!(x.len(), ((0.5 + 3.0 + 0.5) * SR as f64).round() as usize);
}

#[test]
fn envelope_follows_spans() {
    let tone = ToneParams { amplitude: 0.5, ..Default::default() };
    let lead = 0.2;
    let s = spans("CQ", 20.0);
    let x = render_audio(&s, &tone, &clean(), SR, lead).unwrap();
    let rise = effective_rise(tone.rise_s, &s) as f64;
    let win = (0.005 * SR as f64) as usize;
    for k in (0..x.len() - win).step_by(win) {
        let t = k as f64 / SR as f64 - lead as f64;
        let t_mid = t + 0.0025;
        let rms = (x[k..k + win].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / win as f64).sqrt();
        let amp = rms * 2f64.sqrt();
        let inside = s.iter().any(|sp| sp.on && t >= sp.start_s + rise && t + 0.005 <= sp.start_s + sp.dur_s - rise);
        let outside = s.iter().all(|sp| !sp.on || t + 0.005 <= sp.start_s || t >= sp.start_s + sp.dur_s);
        if inside {
            assert!(amp > 0.45, "t={t_mid} amp={amp}");
        }
        if outside {
            assert!(amp < 1e-6, "t={t_mid} amp={amp}");
        }
    }
}

#[test]
fn rise_is_shortened_at_high_speed() {
    let s = spans("EEE", 60.0);
    let r = effective_rise(0.005, &s) as f64;
    assert!(r <= dit_s(60.0) / 4.0 + 1e-9);
    let s = spans("EEE", 5.0);
    assert!((effective_rise(0.005, &s) - 0.005).abs() < 1e-9);
    assert!(render_audio(&s, &ToneParams::default(), &clean(), SR, 0.1).is_ok());
}

#[test]
fn noise_power_matches_snr_definition() {
    let silent = vec![KeySpan { on: false, start_s: 0.0, dur_s: 4.0 }];
    for snr in [-10.0f32, 10.0] {
        let tone = ToneParams { amplitude: 0.01, ..Default::default() };
        let ch = ChannelParams { snr_db: Some(snr), seed: 3, ..Default::default() };
        let x = render_audio(&silent, &tone, &ch, SR, 0.0).unwrap();
        let var = x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64;
        let a2 = (tone.amplitude as f64).powi(2);
        let want = (a2 / 2.0) / 10f64.powf(snr as f64 / 10.0) * (SR as f64 / 2.0) / 500.0;
        assert!((var / want - 1.0).abs() < 0.05, "snr={snr} var={var} want={want}");
    }
}

#[test]
fn seeded_and_bounded() {
    let s = spans("CQ DE K", 25.0);
    let tone = ToneParams { amplitude: 1.0, ..Default::default() };
    let ch = ChannelParams {
        snr_db: Some(-10.0),
        fading_depth: 0.5,
        fading_hz: 0.3,
        impulse_rate_hz: 5.0,
        qrm: vec![QrmTone { freq_hz: 900.0, rel_db: -3.0, wpm: 18.0, text: "TEST".into() }],
        seed: 11,
    };
    let a = render_audio(&s, &tone, &ch, SR, 0.3).unwrap();
    let b = render_audio(&s, &tone, &ch, SR, 0.3).unwrap();
    assert_eq!(a, b);
    assert!(a.iter().all(|v| v.abs() <= 1.0));
    let c = render_audio(&s, &tone, &ChannelParams { seed: 12, ..ch }, SR, 0.3).unwrap();
    assert_ne!(a, c);
}

#[test]
fn invalid_params_are_errors() {
    let s = spans("E", 20.0);
    let bad_freq = ToneParams { freq_hz: 5000.0, ..Default::default() };
    assert!(render_audio(&s, &bad_freq, &clean(), SR, 0.1).is_err());
    let bad_snr = ChannelParams { snr_db: Some(-40.0), ..Default::default() };
    assert!(render_audio(&s, &ToneParams::default(), &bad_snr, SR, 0.1).is_err());
}
