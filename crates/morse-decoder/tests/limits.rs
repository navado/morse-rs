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
