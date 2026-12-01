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
        ..Default::default()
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

#[test]
fn flat_fading_keeps_mean_power_and_fades() {
    use morse_synth::FlatFading;
    let s = spans("TTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTT", 5.0);
    let tone = ToneParams::default();
    let x0 = render_audio(&s, &tone, &clean(), SR, 0.2).unwrap();
    let mut powers = vec![];
    for seed in 0..8 {
        let ch = ChannelParams { flat_fading: Some(FlatFading { doppler_hz: 1.0, k_db: None }), seed, ..Default::default() };
        let x = render_audio(&s, &tone, &ch, SR, 0.2).unwrap();
        powers.push(x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x0.iter().map(|v| (*v as f64).powi(2)).sum::<f64>());
        // the envelope over 0.2 s blocks spreads by well over 10 dB
        let blocks: Vec<f64> = x.chunks(1600).map(|c| c.iter().map(|v| (*v as f64).powi(2)).sum::<f64>()).filter(|p| *p > 1e-3).collect();
        let (lo, hi) = blocks.iter().fold((f64::INFINITY, 0.0f64), |(a, b), &p| (a.min(p), b.max(p)));
        assert!(10.0 * (hi / lo).log10() > 10.0, "seed {seed}: spread {:.1} dB", 10.0 * (hi / lo).log10());
    }
    let mean = powers.iter().sum::<f64>() / powers.len() as f64;
    assert!((0.5..1.6).contains(&mean), "mean power {mean}");
}

#[test]
fn rx_filter_and_agc() {
    use morse_synth::Agc;
    let s = spans("PARIS PARIS", 20.0);
    let tone = ToneParams { freq_hz: 700.0, ..Default::default() };
    let ch = ChannelParams { snr_db: Some(10.0), rx_filter_hz: Some(300.0), seed: 3, ..Default::default() };
    let x = render_audio(&s, &tone, &ch, SR, 0.5).unwrap();
    assert!(goertzel(&x, 700.0, SR) > 100.0 * goertzel(&x, 1500.0, SR));
    // AGC: the noise in the lead (no signal) comes up to the signal's level
    let plain = render_audio(&s, &tone, &ChannelParams { snr_db: Some(20.0), seed: 4, ..Default::default() }, SR, 1.0).unwrap();
    let agc = render_audio(&s, &tone, &ChannelParams { snr_db: Some(20.0), seed: 4, agc: Some(Agc::default()), ..Default::default() }, SR, 1.0).unwrap();
    let rms = |v: &[f32]| (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    let (n0, n1) = (rms(&plain[1000..7000]) / rms(&plain), rms(&agc[1000..7000]) / rms(&agc));
    assert!(n1 > 1.8 * n0, "lead noise relative to the whole: plain {n0:.4}, agc {n1:.4}");
}

#[test]
fn bug_fist_dits_regular_dahs_long() {
    use morse_synth::{apply_fist, Fist};
    let s = spans("TEST DE SM5XYZ SM5XYZ 599 5NN TU", 20.0);
    let f = apply_fist(&s, 20.0, &Fist { bug: true, seed: 1, ..Default::default() }).unwrap();
    assert_eq!(f.len(), s.len());
    let u = dit_s(20.0);
    let dits: Vec<f64> = f.iter().zip(&s).filter(|(_, o)| o.on && o.dur_s < 2.0 * u).map(|(n, _)| n.dur_s / u).collect();
    let dahs: Vec<f64> = f.iter().zip(&s).filter(|(_, o)| o.on && o.dur_s >= 2.0 * u).map(|(n, _)| n.dur_s / u).collect();
    let sd = |v: &[f64]| {
        let m = v.iter().sum::<f64>() / v.len() as f64;
        (m, (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / v.len() as f64).sqrt() / m)
    };
    let ((dm, ds), (hm, hs)) = (sd(&dits), sd(&dahs));
    assert!(dm < 0.95 && ds < 0.05, "dits mean {dm:.2} rel sd {ds:.3}");
    assert!(hm > 3.3 && hs > 0.06, "dahs mean {hm:.2} rel sd {hs:.3}");
    // contiguous from 0
    assert!(f.windows(2).all(|w| (w[0].start_s + w[0].dur_s - w[1].start_s).abs() < 1e-9));
    // weighting moves time from spaces to marks
    let w = apply_fist(&s, 20.0, &Fist { weight_dits: 0.3, ..Default::default() }).unwrap();
    assert!((w[0].dur_s - s[0].dur_s - 0.3 * u).abs() < 1e-9 && (w[1].dur_s - s[1].dur_s + 0.3 * u).abs() < 1e-9);
    let d = apply_fist(&s, 20.0, &Fist { drift_sd: 0.1, seed: 2, ..Default::default() }).unwrap();
    assert!(d.iter().zip(&s).any(|(a, b)| (a.dur_s / b.dur_s - 1.0).abs() > 0.02));
}
