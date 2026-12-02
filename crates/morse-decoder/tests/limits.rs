//! Low and odd sample rates and out-of-range settings: no panics in the
//! library, clear errors from `validate`.

use morse_decoder::{check_carrier, check_sample_rate, decode_pcm, decode_pcm_as, CarrierSearch, DecoderConfig, MediumMode, Pcm, StreamConfig, StreamDecoder};

#[test]
fn low_sample_rates_do_not_panic() {
    for sr in [1u32, 2, 3, 50, 100, 300, 500, 999] {
        let samples: Vec<f32> = (0..(sr as usize * 3).max(4000)).map(|i| ((i as f32) * 0.37).sin() * 0.5).collect();
        let pcm = Pcm { sr, samples: samples.clone() };
        let _ = decode_pcm(&pcm, &DecoderConfig::default());
        for mode in [MediumMode::Auto, MediumMode::Taps] {
            let _ = decode_pcm_as(&pcm, &DecoderConfig::default(), mode);
        }
        let mut s = StreamDecoder::new(sr, StreamConfig::default());
        s.push(&samples);
        let _ = s.flush();
        let mut c = CarrierSearch::new(sr, Some(2.0));
        c.push(&samples);
        let _ = (c.current(2.0), c.peaks(2.0, 40.0), c.level_db_at(700.0));
    }
}

#[test]
fn sample_rate_and_carrier_checks() {
    assert!(check_sample_rate(8000).is_ok() && check_sample_rate(384_000).is_ok());
    for sr in [0, 1, 999, 384_001, u32::MAX] {
        assert!(check_sample_rate(sr).unwrap_err().contains("out of range"));
    }
    assert!(check_carrier("pin_hz", 700.0, 8000).is_ok());
    for f in [0.0, -700.0, 4000.0, 1e9, f32::NAN, f32::INFINITY] {
        assert!(check_carrier("pin_hz", f, 8000).unwrap_err().contains("pin_hz"));
    }
}

#[test]
fn validate_rejects_out_of_range_settings() {
    assert!(StreamConfig::default().validate().is_ok());
    assert!(DecoderConfig::default().validate().is_ok());
    let bad_stream = [
        StreamConfig { analysis_hop_s: 0.0, ..Default::default() },
        StreamConfig { analysis_hop_s: -1.0, ..Default::default() },
        StreamConfig { analysis_hop_s: 1e-12, ..Default::default() },
        StreamConfig { history_s: 1e300, ..Default::default() },
        StreamConfig { history_s: f64::NAN, ..Default::default() },
        StreamConfig { full_every_s: 0.0, ..Default::default() },
    ];
    for c in bad_stream {
        assert!(c.validate().is_err(), "{c:?}");
    }
    let bad = [
        DecoderConfig { smooth_stages: 1_000_000_000, ..Default::default() },
        DecoderConfig { refine_passes: 1 << 40, ..Default::default() },
        DecoderConfig { beam: 0, ..Default::default() },
        DecoderConfig { lm_weight: f32::NAN, ..Default::default() },
        DecoderConfig { first_pass_smooth_s: [0.0; 4], ..Default::default() },
        DecoderConfig { prior_uniform: 5.0, ..Default::default() },
    ];
    for c in bad {
        let e = c.validate().unwrap_err();
        assert!(e.contains("out of range"), "{e}");
    }
    let e = StreamConfig { decoder: DecoderConfig { beam: 0, ..Default::default() }, ..Default::default() }.validate().unwrap_err();
    assert!(e.contains("`beam`"), "{e}");
}

#[test]
fn checked_entry_points_refuse_bad_input() {
    use morse_decoder::{decode_pcm_channels, decode_pcm_with_priors, try_decode_pcm, DecodeError, Priors, Status};
    let tone: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.55).sin() * 0.5).collect();
    let bad_cfg = DecoderConfig { beam: 0, ..Default::default() };
    for (sr, cfg) in [(0u32, DecoderConfig::default()), (999, DecoderConfig::default()), (384_001, DecoderConfig::default()), (u32::MAX, DecoderConfig::default()), (8000, bad_cfg)]
    {
        let pcm = Pcm { sr, samples: tone.clone() };
        let e = try_decode_pcm(&pcm, &cfg).unwrap_err();
        assert!(matches!(e, DecodeError::Unsupported(_)), "{sr}: {e}");
        // the unchecked call gives an empty result with the reason
        let r = decode_pcm(&pcm, &cfg);
        assert_eq!((r.status, r.text.as_str()), (Status::NoSignal, ""), "{sr}");
        assert_eq!(r.warnings, [e.to_string()]);
        let p = decode_pcm_with_priors(&pcm, &cfg, &Priors { wpm: Some(20.0), ..Default::default() });
        assert_eq!(p.warnings, [e.to_string()]);
        assert!(decode_pcm_channels(&pcm, &cfg).is_empty());
        // streams: try_new refuses, new decodes nothing
        let scfg = StreamConfig { decoder: cfg, ..Default::default() };
        assert!(matches!(StreamDecoder::try_new(sr, scfg), Err(DecodeError::Unsupported(_))));
        let mut s = StreamDecoder::new(sr, scfg);
        s.push(&tone);
        assert!(s.poll().is_empty() && s.flush().is_empty() && s.text().is_empty());
    }
    assert!(try_decode_pcm(&Pcm { sr: 8000, samples: tone.clone() }, &DecoderConfig::default()).is_ok());
    let e = StreamDecoder::try_new(8000, StreamConfig { analysis_hop_s: 0.0, ..Default::default() }).err().unwrap();
    assert!(e.to_string().contains("analysis_hop_s"), "{e}");
    assert!(StreamDecoder::try_new(8000, StreamConfig::default()).is_ok());
    assert!(StreamDecoder::try_pinned(8000, StreamConfig::default(), 700.0).is_ok());
    assert!(StreamDecoder::try_pinned(8000, StreamConfig::default(), 4000.0).is_err());
}
