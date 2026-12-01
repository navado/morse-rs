//! Hostile or unusual input: non-finite samples, single huge outliers,
//! anti-phase stereo, steady tones stronger than the station, carriers at
//! the band edge, speeds outside the supported range, bad sample rates and
//! malformed video.

mod common;

use common::{render, spans};
use morse_core::TimingParams;
use morse_decoder::*;
use morse_synth::{render_audio, ChannelParams, ToneParams};

const TEXT: &str = "CQ CQ DE DL1ABC DL1ABC PSE K THE QUICK BROWN FOX 599 TU";

fn stream_text(pcm: &Pcm, chunk: usize) -> String {
    let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
    for c in pcm.samples.chunks(chunk) {
        d.push(c);
        let _ = d.poll();
    }
    d.flush();
    d.final_text().trim().to_string()
}

fn live_text(chunks: &[Vec<f32>], sr: u32) -> String {
    let mut ls = LiveSession::new(LiveConfig::default());
    let mut lt = LiveText::default();
    let mut t = 0.0;
    for c in chunks {
        ls.push_audio(t, c, sr);
        t += c.len() as f64 / sr as f64;
        lt.apply(&ls.poll());
    }
    lt.apply(&ls.finish());
    lt.text().trim().to_string()
}

#[test]
fn non_finite_samples_and_one_huge_outlier_do_not_kill_decoding() {
    let (clean, _) = render(TEXT, 22.0, 700.0, Some(12.0), 8000);
    let want = decode_pcm(&clean, &DecoderConfig::default()).text;
    assert_eq!(want, TEXT);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e6, -1e30] {
        let mut p = clean.clone();
        p.samples[30_000] = bad;
        assert_eq!(decode_pcm(&p, &DecoderConfig::default()).text, want, "batch with {bad}");
        assert_eq!(stream_text(&p, 160), want, "stream with {bad}");
        let chans = decode_pcm_channels(&p, &DecoderConfig::default());
        assert!(chans.iter().any(|c| c.result.text == want), "channels with {bad}");
    }
    // a stream that saw a NaN keeps decoding later transmissions
    let mut d = StreamDecoder::new(8000, StreamConfig::default());
    d.push(&clean.samples[..20_000]);
    d.push(&[f32::NAN]);
    d.push(&clean.samples[20_000..]);
    d.push(&clean.samples);
    d.flush();
    assert_eq!(d.final_text().trim(), format!("{TEXT} {TEXT}"));
    // the live session too
    let mut chunks: Vec<Vec<f32>> = clean.samples.chunks(160).map(|c| c.to_vec()).collect();
    chunks[100][0] = f32::NAN;
    chunks.extend(clean.samples.chunks(160).map(|c| c.to_vec()));
    let live = live_text(&chunks, 8000);
    assert!(live.starts_with(TEXT) && live.matches("PSE K").count() == 2, "live: {live}");
    // all-NaN input: no text, no panic
    let p = Pcm { sr: 8000, samples: vec![f32::NAN; 40_000] };
    assert_eq!(decode_pcm(&p, &DecoderConfig::default()).text, "");
    assert_eq!(stream_text(&p, 160), "");
}

#[test]
fn clipper_is_causal_and_chunk_independent() {
    let (p, _) = render(TEXT, 22.0, 700.0, Some(6.0), 8000);
    let mut x = p.samples.clone();
    x[12_345] = 500.0;
    let whole = clip_outliers(&x, 8000).into_owned();
    let mut c = Clipper::new(8000);
    let mut parts = vec![];
    for ch in x.chunks(37) {
        parts.extend_from_slice(&c.apply(ch));
    }
    assert_eq!(whole, parts);
    assert!(whole[12_345].abs() < 20.0 && whole[12_345] > 0.0);
    // ordinary keying and noise are left alone
    let mut y = p.samples.clone();
    assert!(matches!(clip_outliers(&y, 8000), std::borrow::Cow::Borrowed(_)));
    Clipper::new(8000).process(&mut y);
    assert_eq!(y, p.samples);
}

#[test]
fn anti_phase_stereo_uses_one_channel() {
    let (p, _) = render("CQ DE DL1ABC K", 20.0, 700.0, None, 8000);
    let anti: Vec<f32> = p.samples.iter().flat_map(|&v| [v, -v]).collect();
    let mono = downmix(&anti, 2);
    assert!(mono.iter().map(|v| v * v).sum::<f32>() > 0.9 * p.samples.iter().map(|v| v * v).sum::<f32>());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("anti.wav");
    let spec = hound::WavSpec { channels: 2, sample_rate: 8000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    for v in &anti {
        w.write_sample((v * 32767.0) as i16).unwrap();
    }
    w.finalize().unwrap();
    assert_eq!(decode_file(&path, &DecoderConfig::default()).unwrap().text, "CQ DE DL1ABC K");
    // in-phase and one-sided stereo still mix to the average
    let same: Vec<f32> = p.samples.iter().flat_map(|&v| [v, v]).collect();
    assert_eq!(downmix(&same, 2), p.samples);
    let left: Vec<f32> = p.samples.iter().flat_map(|&v| [v, 0.0]).collect();
    assert!(downmix(&left, 2).iter().zip(&p.samples).all(|(a, b)| (a - 0.5 * b).abs() < 1e-7));
}

/// CW at 700 Hz with a steady tone 10 dB stronger at `steady_hz`.
fn with_steady(steady_hz: f32, steady_amp: f32) -> Pcm {
    let s = spans(TEXT, TimingParams { wpm: 22.0, ..Default::default() });
    let mut x =
        render_audio(&s, &ToneParams { freq_hz: 700.0, amplitude: 0.1, ..Default::default() }, &ChannelParams { snr_db: Some(20.0), seed: 3, ..Default::default() }, 8000, 0.5)
            .unwrap();
    for (i, v) in x.iter_mut().enumerate() {
        *v += steady_amp * (2.0 * std::f32::consts::PI * steady_hz * i as f32 / 8000.0).sin();
    }
    Pcm { sr: 8000, samples: x }
}

#[test]
fn a_stronger_steady_tone_does_not_win_over_the_station() {
    for (hz, amp) in [(180.0f32, 0.3f32), (1000.0, 0.2)] {
        let p = with_steady(hz, amp);
        let r = decode_pcm(&p, &DecoderConfig::default());
        assert!((r.carrier_hz.unwrap() - 700.0).abs() < 5.0, "steady {hz} Hz: carrier {:?}", r.carrier_hz);
        assert_eq!(r.text, TEXT, "steady {hz} Hz");
        assert_eq!(stream_text(&p, 160), TEXT, "stream, steady {hz} Hz");
        assert!(keying_depth(&p.samples, 8000, hz) < 2.0);
        assert!(keying_depth(&p.samples, 8000, 700.0) > 2.0);
    }
    // a steady tone alone still gives no text
    let p = Pcm { sr: 8000, samples: (0..80_000).map(|i| 0.3 * (2.0 * std::f32::consts::PI * 180.0 * i as f32 / 8000.0).sin()).collect() };
    assert_eq!(decode_pcm(&p, &DecoderConfig::default()).text, "");
}

#[test]
fn a_carrier_above_the_band_gives_no_text() {
    // 3.7 kHz at 8 kHz: above the 0.45 sr search band; its skirt leaks in.
    // Hard keying, with the noise floor of 16-bit audio (rounding).
    let s = spans("CQ CQ DE DL1ABC DL1ABC K", TimingParams { wpm: 20.0, ..Default::default() });
    let end = s.last().map_or(0.0, |x| x.start_s + x.dur_s) + 1.0;
    let x: Vec<f32> = (0..(end * 8000.0) as usize)
        .map(|i| {
            let t = i as f64 / 8000.0 - 0.5;
            let on = s.iter().any(|k| k.on && t >= k.start_s && t < k.start_s + k.dur_s);
            let v = if on { 0.5 * (2.0 * std::f32::consts::PI * 3700.0 * i as f32 / 8000.0).sin() } else { 0.0 };
            (v * 32767.0).round() / 32767.0
        })
        .collect();
    let hi = Pcm { sr: 8000, samples: x };
    assert_eq!(decode_pcm(&hi, &DecoderConfig::default()).text, "");
    assert_eq!(stream_text(&hi, 160), "");
}

#[test]
fn speeds_outside_the_range_warn_instead_of_garbage() {
    let s = spans("CQ CQ DE DL1ABC DL1ABC K", TimingParams { wpm: 60.0, ..Default::default() });
    // render at 60 WPM, then play 1.4 / 2 times faster (84 / 120 WPM) by resampling the timeline
    for k in [1.4f64, 2.0] {
        let fast: Vec<morse_core::KeySpan> = s.iter().map(|x| morse_core::KeySpan { on: x.on, start_s: x.start_s / k, dur_s: x.dur_s / k }).collect();
        let x = render_audio(&fast, &ToneParams { rise_s: 0.001, ..Default::default() }, &ChannelParams::default(), 8000, 0.5).unwrap();
        let r = decode_pcm(&Pcm { sr: 8000, samples: x }, &DecoderConfig::default());
        assert_eq!(r.status, Status::LowConfidence, "x{k}: {r:?}");
        assert!(r.text.is_empty());
        assert!(r.warnings.iter().any(|w| w.contains("outside the supported")), "x{k}: {:?}", r.warnings);
        let j = serde_json::to_value(&r).unwrap();
        assert!(j["warnings"].is_array());
    }
    // in range: no warning, and the field is absent from the JSON
    for wpm in [5.0f32, 45.0, 60.0] {
        let (p, _) = render("CQ DE DL1ABC K", wpm, 700.0, Some(12.0), 8000);
        let r = decode_pcm(&p, &DecoderConfig::default());
        assert!(r.warnings.is_empty(), "{wpm} WPM: {:?}", r.warnings);
        assert!(serde_json::to_value(&r).unwrap().get("warnings").is_none());
    }
}

#[test]
fn live_session_ignores_bad_sample_rates() {
    let mut ls = LiveSession::new(LiveConfig::default());
    for sr in [0u32, 1, 100, 999, 400_000] {
        ls.push_audio(0.0, &vec![0.1; 20_000], sr);
    }
    assert!(ls.finish().iter().all(|e| !matches!(e, LiveEvent::Final { .. })));
    assert_eq!(ls.stats().audio_ring, 0);
}

#[test]
fn malformed_video_is_an_error_not_a_panic() {
    let mk = |hdr: &str, frames: usize, bytes: usize| {
        let mut v = hdr.as_bytes().to_vec();
        for i in 0..frames {
            v.extend(b"FRAME\n");
            v.extend(std::iter::repeat_n(if i % 2 == 0 { 30u8 } else { 200 }, bytes));
        }
        v
    };
    for hdr in [
        "YUV4MPEG2 W4000000 H4000000 F30:1 Cmono\n",
        "YUV4MPEG2 W4294967296 H4294967296 F30:1 C420\n",
        "YUV4MPEG2 W18446744073709551615 H3 F30:1 C444\n",
        "YUV4MPEG2 W8193 H2 F30:1 Cmono\n",
    ] {
        assert!(decode_y4m(&mk(hdr, 1, 100)[..], &DecoderConfig::default(), &VideoConfig::default()).is_err(), "{hdr}");
    }
    assert!(decode_y4m(&mk("YUV4MPEG2 W33 H17 F30:1 C420\n", 90, 33 * 17 + 2 * 17 * 9)[..], &DecoderConfig::default(), &VideoConfig::default()).is_ok());
    let vc = VideoConfig::default();
    let frames: Vec<Vec<u8>> = (0..50).map(|i| vec![(i % 2 * 200) as u8; 3]).collect();
    for (w, h) in [(0usize, 0usize), (0, 48), (64, 48), (100_000, 2)] {
        let r = decode_frames(frames.iter().map(|f| f.as_slice()), w, h, 30.0, &DecoderConfig::default(), &vc);
        assert_eq!(r.result.status, Status::NoSignal, "{w}x{h}");
    }
}

/// Two overs on one carrier at 12 dB: `w1` then `w2` WPM.
fn two_overs(w1: f32, w2: f32) -> (Pcm, String) {
    let (t1, t2) = ("CQ CQ DE DL1ABC DL1ABC PSE K", "DL1ABC DE SM5XYZ GM UR RST 579 579 NAME LARS BK");
    let mk = |t: &str, w: f32, seed: u64| {
        let s = spans(t, TimingParams { wpm: w, ..Default::default() });
        render_audio(&s, &ToneParams::default(), &ChannelParams { snr_db: Some(12.0), seed, ..Default::default() }, 8000, 0.5).unwrap()
    };
    let mut x = mk(t1, w1, 1);
    x.extend(mk(t2, w2, 2));
    (Pcm { sr: 8000, samples: x }, format!("{t1} {t2}"))
}

#[test]
fn batch_retimes_each_over() {
    for (w1, w2) in [(15.0, 30.0), (25.0, 12.0), (20.0, 26.0)] {
        let (p, want) = two_overs(w1, w2);
        let r = decode_pcm(&p, &DecoderConfig::default());
        assert_eq!(r.status, Status::Ok, "{w1}->{w2}");
        assert_eq!(r.text, want, "{w1}->{w2}");
    }
    // the stream re-times the new over too (a slower one only after a few
    // of its marks: the first letters may still be read at the old speed)
    let (p, want) = two_overs(15.0, 30.0);
    assert_eq!(stream_text(&p, 160), want);
}

#[test]
fn stream_gives_no_text_outside_the_speed_range() {
    let s = spans("CQ CQ DE DL1ABC DL1ABC K", TimingParams { wpm: 60.0, ..Default::default() });
    for k in [1.4f64, 2.0] {
        let fast: Vec<morse_core::KeySpan> = s.iter().map(|x| morse_core::KeySpan { on: x.on, start_s: x.start_s / k, dur_s: x.dur_s / k }).collect();
        let x = render_audio(&fast, &ToneParams { rise_s: 0.001, ..Default::default() }, &ChannelParams::default(), 8000, 0.5).unwrap();
        assert_eq!(stream_text(&Pcm { sr: 8000, samples: x }, 160), "", "x{k}");
    }
}
