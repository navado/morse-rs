//! S1k keyboard taps: onsets, pairing, medium routing, acceptance.
mod common;

use morse_core::TimingParams;
use morse_decoder::{
    classify_medium, decode_pcm, decode_pcm_as, detect_onsets, label_onsets, pair_onsets, tap_marks, DecoderConfig, Medium, MediumMode, Onset, Pcm, TapLabel, TAP_BANDS,
};
use morse_synth::{expand_matrix, generate, render_audio, render_taps, tap_events, ChannelParams, Matrix, TapParams, ToneParams};

const CORPUS: &str = include_str!("../../../datasets/corpus/en.txt");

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

fn taps(text: &str, wpm: f32, jitter: f32, snr: Option<f32>, seed: u64) -> (Pcm, Vec<(f64, bool)>) {
    let sp = common::spans(text, TimingParams { wpm, jitter, seed, ..Default::default() });
    let lead = 0.5;
    let p = TapParams { seed, reverb_rt60_s: 0.15, ..Default::default() };
    let ch = ChannelParams { snr_db: snr, seed: seed + 1, ..Default::default() };
    let sr = 16000;
    let x = render_taps(&sp, &p, &ch, sr, lead).unwrap();
    (Pcm { sr, samples: x }, tap_events(&sp).into_iter().map(|(t, p)| (t + lead as f64, p)).collect())
}

fn hits(on: &[Onset], ev: &[(f64, bool)]) -> (usize, usize) {
    let found = ev.iter().filter(|e| on.iter().any(|o| (o.t_s - e.0).abs() < 0.006)).count();
    let false_alarms = on.iter().filter(|o| !ev.iter().any(|e| (o.t_s - e.0).abs() < 0.006)).count();
    (found, false_alarms)
}

#[test]
fn onsets_found_on_clean_and_20db_clicks() {
    for (snr, seed) in [(None, 1), (Some(20.0), 2)] {
        let (pcm, ev) = taps("CQ CQ DE TEST", 18.0, 0.0, snr, seed);
        let on = detect_onsets(&pcm);
        let (found, fa) = hits(&on, &ev);
        assert!(found as f64 >= 0.98 * ev.len() as f64, "{snr:?}: found {found} of {}", ev.len());
        assert!(fa <= 2, "{snr:?}: {fa} false onsets");
        assert!(on.iter().all(|o| o.strength >= 1.0 && o.persistence < 0.5));
    }
}

#[test]
fn no_onsets_in_plain_noise_or_silence() {
    let ch = ChannelParams { snr_db: Some(12.0), seed: 3, ..Default::default() };
    let x = render_taps(&[], &TapParams::default(), &ch, 8000, 5.0).unwrap();
    assert!(detect_onsets(&Pcm { sr: 8000, samples: x }).len() <= 2);
    assert!(detect_onsets(&Pcm { sr: 8000, samples: vec![0.0; 40_000] }).is_empty());
    assert!(detect_onsets(&Pcm { sr: 8000, samples: vec![0.0; 10] }).is_empty());
}

fn onset(t_s: f64, strength: f32, press: bool) -> Onset {
    let mut shape = [0.0f32; TAP_BANDS];
    shape[0] = if press { 1.0 } else { -1.0 };
    Onset { t_s, strength, class_strength: [strength; 2], persistence: 0.01, peak_share: 0.2, shape }
}

/// Onsets of `text` at `wpm`, press and release sounding different.
fn synthetic(text: &str, wpm: f32) -> (Vec<Onset>, Vec<(f64, f64)>) {
    let sp = common::spans(text, TimingParams { wpm, ..Default::default() });
    let marks: Vec<(f64, f64)> = sp.iter().filter(|s| s.on).map(|s| (s.start_s + 0.5, s.start_s + s.dur_s + 0.5)).collect();
    let on = marks.iter().flat_map(|&(a, b)| [onset(a, 3.0, true), onset(b, 2.0, false)]).collect();
    (on, marks)
}

#[test]
fn pairing_alternates_and_drops_weak_spurious_onsets() {
    let (mut on, marks) = synthetic("PARIS PARIS TEST", 20.0);
    let labels = label_onsets(&on);
    assert!(on.iter().zip(&labels).all(|(o, l)| *l == if o.shape[0] > 0.0 { TapLabel::Press } else { TapLabel::Release }));
    assert_eq!(pair_onsets(&on, &labels), marks);
    // weak noise onsets in the gaps are dropped
    let extra: Vec<Onset> = marks.windows(2).step_by(3).map(|w| onset(0.5 * (w[0].1 + w[1].0), 0.65, false)).collect();
    on.extend(extra);
    on.sort_by(|a, b| a.t_s.total_cmp(&b.t_s));
    let labels = label_onsets(&on);
    assert_eq!(pair_onsets(&on, &labels), marks);
}

#[test]
fn pairing_survives_a_missed_release() {
    let (mut on, marks) = synthetic("PARIS PARIS TEST", 20.0);
    on.remove(7); // a release
    let labels = label_onsets(&on);
    let got = pair_onsets(&on, &labels);
    // the damage stays local: one or two marks around the loss are wrong
    assert!(got.len().abs_diff(marks.len()) <= 1, "{} marks for {}", got.len(), marks.len());
    let exact = got.iter().filter(|g| marks.iter().any(|m| (m.0 - g.0).abs() < 1e-9 && (m.1 - g.1).abs() < 1e-9)).count();
    assert!(exact + 2 >= marks.len(), "{exact} of {} exact", marks.len());
}

#[test]
fn marks_from_clean_clicks_match_the_timeline() {
    let (pcm, ev) = taps("THE QUICK BROWN FOX", 15.0, 0.1, None, 7);
    let (marks, _) = tap_marks(&pcm);
    let truth: Vec<(f64, f64)> = ev.chunks(2).map(|c| (c[0].0, c[1].0)).collect();
    assert_eq!(marks.len(), truth.len());
    for (m, t) in marks.iter().zip(&truth) {
        assert!((m.0 - t.0).abs() < 0.004 && (m.1 - t.1).abs() < 0.004, "{m:?} vs {t:?}");
    }
}

#[test]
fn medium_routing_and_forcing() {
    let (pcm, _) = taps("PARIS PARIS", 20.0, 0.0, Some(20.0), 11);
    assert_eq!(classify_medium(&pcm.samples, pcm.sr), Medium::Taps);
    let (m, r) = decode_pcm_as(&pcm, &DecoderConfig::default(), MediumMode::Auto);
    assert_eq!((m, r.text.as_str()), (Medium::Taps, "PARIS PARIS"));
    assert_eq!(r.carrier_hz, None);
    assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, "PARIS PARIS");
    assert_eq!(decode_pcm_as(&pcm, &DecoderConfig::default(), MediumMode::Tone).0, Medium::Tone);
    let (tone, _) = common::render("PARIS PARIS", 20.0, 700.0, Some(12.0), 8000);
    assert_eq!(classify_medium(&tone.samples, tone.sr), Medium::Tone);
    let (m, r) = decode_pcm_as(&tone, &DecoderConfig::default(), MediumMode::Auto);
    assert_eq!((m, r.text.as_str()), (Medium::Tone, "PARIS PARIS"));
    assert_eq!("taps".parse::<MediumMode>(), Ok(MediumMode::Taps));
    assert!("video".parse::<MediumMode>().is_err());
}

#[test]
fn tone_with_drift_and_static_crashes_stays_tone() {
    let sp = common::spans("CQ CQ DE W1ABC W1ABC K", TimingParams { wpm: 18.0, jitter: 0.1, seed: 4, ..Default::default() });
    for (snr, rate) in [(Some(12.0), 2.0), (Some(0.0), 4.0), (None, 1.0)] {
        let tone = ToneParams { drift_hz_per_s: 2.0, ..Default::default() };
        let ch = ChannelParams { snr_db: snr, impulse_rate_hz: rate, fading_depth: 0.5, fading_hz: 0.2, seed: 5, ..Default::default() };
        let x = render_audio(&sp, &tone, &ch, 8000, 0.5).unwrap();
        assert_eq!(classify_medium(&x, 8000), Medium::Tone, "snr {snr:?} impulses {rate}/s");
    }
}

/// Every M1 tone case is routed to the tone path; every taps case of the
/// m5 matrix at >= 12 dB is routed to taps. (At 6 dB the clicks are below
/// the onset detector's floor and the input goes to the tone path, which
/// decodes nothing either.)
#[test]
fn classifier_m1_tone_and_m5_taps() {
    let m1: Matrix = serde_json::from_str(include_str!("../../../datasets/m1-matrix.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for c in expand_matrix(&Matrix { video_fps: vec![], ..m1 }, CORPUS).unwrap() {
        let t = generate(&c, dir.path()).unwrap();
        let pcm = morse_decoder::read_wav(&dir.path().join(&t.media[0])).unwrap();
        assert_eq!(classify_medium(&pcm.samples, pcm.sr), Medium::Tone, "{}", c.id);
        std::fs::remove_file(dir.path().join(&t.media[0])).unwrap();
    }
    let m5: Matrix = serde_json::from_str(include_str!("../../../datasets/m5-matrix.json")).unwrap();
    for c in expand_matrix(&Matrix { repeats: 1, ..m5 }, CORPUS).unwrap() {
        if c.channel.snr_db.is_some_and(|s| s < 12.0) {
            continue;
        }
        let t = generate(&c, dir.path()).unwrap();
        let pcm = morse_decoder::read_wav(&dir.path().join(&t.media[0])).unwrap();
        assert_eq!(classify_medium(&pcm.samples, pcm.sr), Medium::Taps, "{}", c.id);
        std::fs::remove_file(dir.path().join(&t.media[0])).unwrap();
    }
}

/// M5 acceptance on synthetic taps: clean and 20 dB, jitter 0 and 0.15,
/// 5-30 WPM, two repeats (the m5 matrix seed). The gate is the mean (under
/// 0.5 %); a single case may lose one short word (rand 0.10 draws: one 5 WPM
/// case at 20 dB, jitter 0.15, reads ONE as T TNE, 7 % on that case).
#[test]
fn m5_acceptance_clean_and_20db() {
    let m5: Matrix = serde_json::from_str(include_str!("../../../datasets/m5-matrix.json")).unwrap();
    let m = Matrix { snr_db: vec![None, Some(20.0)], ..m5 };
    let dir = tempfile::tempdir().unwrap();
    let cases = expand_matrix(&m, CORPUS).unwrap();
    let mut total = 0.0;
    for c in &cases {
        let t = generate(c, dir.path()).unwrap();
        let r = morse_decoder::decode_file(&dir.path().join(&t.media[0]), &DecoderConfig::default()).unwrap();
        let e = cer(&t.text, &r.text);
        assert!(e < 0.10, "{}: {e:.3} | {} | {}", c.id, t.text, r.text);
        total += e;
    }
    let mean = total / cases.len() as f64;
    assert!(mean < 0.005, "mean CER {mean:.4} over {} cases", cases.len());
}

/// The 12 dB cell of the m5 matrix (click peak 4 noise sigmas; 21 dB on
/// the tone path's 500 Hz scale at 16 kHz). Not at the 1 % target: a
/// regression gate at the measured 12.6 % with margin.
#[test]
fn m5_12db_regression() {
    let m5: Matrix = serde_json::from_str(include_str!("../../../datasets/m5-matrix.json")).unwrap();
    let m = Matrix { snr_db: vec![Some(12.0)], ..m5 };
    let dir = tempfile::tempdir().unwrap();
    let cases = expand_matrix(&m, CORPUS).unwrap();
    let mut total = 0.0;
    for c in &cases {
        let t = generate(c, dir.path()).unwrap();
        let r = decode_pcm_as(&morse_decoder::read_wav(&dir.path().join(&t.media[0])).unwrap(), &DecoderConfig::default(), MediumMode::Taps).1;
        total += cer(&t.text, &r.text);
    }
    let mean = total / cases.len() as f64;
    assert!(mean < 0.18, "mean CER {mean:.4} over {} cases", cases.len());
}

/// White noise through a brick-wall filter (`lo..=hi` Hz, `stop_db` outside).
fn band_noise(seed: u64, secs: f64, lo: f64, hi: f64, stop_db: f64) -> Pcm {
    use rustfft::{num_complex::Complex, FftPlanner};
    let sr = 8000u32;
    let n = (secs * sr as f64) as usize;
    let mut st = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut uni = || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f64 / (1u64 << 53) as f64
    };
    let mut buf: Vec<Complex<f64>> = (0..n).map(|_| Complex::new((-2.0 * uni().max(1e-12).ln()).sqrt() * (2.0 * std::f64::consts::PI * uni()).cos(), 0.0)).collect();
    let mut planner = FftPlanner::<f64>::new();
    planner.plan_fft_forward(n).process(&mut buf);
    let stop = 10f64.powf(stop_db / 20.0);
    for (k, b) in buf.iter_mut().enumerate() {
        let f = k.min(n - k) as f64 * sr as f64 / n as f64;
        *b *= if (lo..=hi).contains(&f) { 1.0 } else { stop };
    }
    planner.plan_fft_inverse(n).process(&mut buf);
    let rms = (buf.iter().map(|c| c.re * c.re).sum::<f64>() / n as f64).sqrt();
    Pcm { sr, samples: buf.iter().map(|c| (0.1 * c.re / rms) as f32).collect() }
}

#[test]
fn band_filtered_noise_is_not_taps() {
    for (seed, (lo, hi, stop)) in [(400.0, 900.0, -60.0), (575.0, 825.0, -40.0), (300.0, 2700.0, -60.0), (400.0, 900.0, -30.0)].into_iter().enumerate() {
        let p = band_noise(seed as u64 + 1, 60.0, lo, hi, stop);
        assert_eq!(classify_medium(&p.samples, p.sr), Medium::Tone, "{lo}-{hi} Hz at {stop} dB");
        assert_eq!(decode_pcm(&p, &DecoderConfig::default()).text, "", "{lo}-{hi} Hz at {stop} dB");
        // forced through the tap front end: still no text
        assert_eq!(morse_decoder::decode_taps(&p, &DecoderConfig::default()).text, "", "taps forced, {lo}-{hi} Hz at {stop} dB");
    }
}
