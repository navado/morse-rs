//! M6 video front end: Y4M ingest, ROI discovery, polarity, moving light,
//! frame-rate limit.
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_frames, decode_y4m, decode_y4m_file, DecoderConfig, Polarity, Status, VideoConfig, VideoDecode};
use morse_synth::{render_frames, write_y4m, VideoParams};

fn frames(text: &str, wpm: f32, p: &VideoParams) -> Vec<Vec<u8>> {
    let spans = timeline(&encode(text, EncodeOpts::default()).unwrap(), &TimingParams { wpm, seed: 3, ..Default::default() }).unwrap();
    render_frames(&spans, p, 0.5).unwrap()
}

fn decode(f: &[Vec<u8>], p: &VideoParams) -> VideoDecode {
    decode_frames(f.iter().map(|x| x.as_slice()), p.width as usize, p.height as usize, p.fps, &DecoderConfig::default(), &VideoConfig::default())
}

fn base() -> VideoParams {
    VideoParams { noise_std: 2.0, seed: 5, ..Default::default() }
}

/// The found box overlaps the light's box by at least half of the light.
fn overlaps(roi: [usize; 4], light: (u16, u16, u16, u16)) -> bool {
    let (lx, ly, lw, lh) = (light.0 as usize, light.1 as usize, light.2 as usize, light.3 as usize);
    let ix = (roi[0] + roi[2]).min(lx + lw).saturating_sub(roi[0].max(lx));
    let iy = (roi[1] + roi[3]).min(ly + lh).saturating_sub(roi[1].max(ly));
    2 * ix * iy >= lw * lh
}

#[test]
fn y4m_file_mono_decodes_with_metadata() {
    let p = base();
    let f = frames("CQ TEST DE M6", 12.0, &p);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.y4m");
    write_y4m(&path, &f, &p).unwrap();
    let r = decode_y4m_file(&path, &DecoderConfig::default()).unwrap();
    assert_eq!(r.result.text, "CQ TEST DE M6");
    assert_eq!(r.result.status, Status::Ok);
    let v = &r.video;
    assert_eq!((v.width, v.height, v.frames), (160, 120, f.len()));
    assert!((v.fps - 30.0).abs() < 1e-6 && (v.max_wpm - 18.0).abs() < 1e-6);
    assert_eq!(v.polarity, Some(Polarity::Bright));
    assert!(!v.speed_exceeds_frame_rate);
    assert!(overlaps(v.roi.unwrap(), p.roi), "{:?}", v.roi);
    assert!(r.result.carrier_hz.is_none());
}

#[test]
fn y4m_420_stream_reads_the_luma_plane() {
    let p = base();
    let f = frames("PARIS PARIS", 12.0, &p);
    let mut b = format!("YUV4MPEG2 W{} H{} F30000:1000 It A1:1 C420jpeg XYSCSS=420JPEG\n", p.width, p.height).into_bytes();
    for x in &f {
        b.extend_from_slice(b"FRAME\n");
        b.extend_from_slice(x);
        b.extend(std::iter::repeat_n(128u8, 2 * (p.width as usize / 2) * (p.height as usize / 2)));
    }
    let r = decode_y4m(&b[..], &DecoderConfig::default(), &VideoConfig::default()).unwrap();
    assert_eq!(r.result.text, "PARIS PARIS");
    assert!((r.video.fps - 30.0).abs() < 1e-6);
}

#[test]
fn roi_found_among_steady_lamp_and_blinker() {
    // a bigger steady lamp and a brighter, bigger periodic blinker elsewhere
    let p = VideoParams {
        roi: (20, 80, 12, 12),
        on_level: 200,
        steady_light: Some((100, 10, 40, 30)),
        blinker: Some((110, 70, 30, 30, 0.7, 0.35)),
        ..base()
    };
    let f = frames("THE QUICK FOX", 12.0, &p);
    let r = decode(&f, &p);
    assert_eq!(r.result.text, "THE QUICK FOX");
    assert!(overlaps(r.video.roi.unwrap(), p.roi), "{:?}", r.video.roi);
}

#[test]
fn only_distractors_give_no_text() {
    let p = VideoParams { steady_light: Some((100, 10, 40, 30)), blinker: Some((20, 70, 20, 20, 0.6, 0.4)), flicker_hz: 100.0, flicker_depth: 0.3, exposure_s: 0.004, ..base() };
    // an empty timeline: the light never comes on
    let f = render_frames(&[morse_core::KeySpan { on: false, start_s: 0.0, dur_s: 12.0 }], &p, 0.5).unwrap();
    let r = decode(&f, &p);
    assert_eq!(r.result.text, "", "{:?}", r.result);
    assert_ne!(r.result.status, Status::Ok);
}

#[test]
fn inverted_polarity_is_detected() {
    let p = VideoParams { invert: true, ..base() };
    let f = frames("SOS DE TEST", 12.0, &p);
    let r = decode(&f, &p);
    assert_eq!(r.result.text, "SOS DE TEST");
    assert_eq!(r.video.polarity, Some(Polarity::Dark));
    let p = VideoParams { invert: false, ..p };
    let r = decode(&frames("SOS DE TEST", 12.0, &p), &p);
    assert_eq!(r.video.polarity, Some(Polarity::Bright));
}

#[test]
fn moving_light_is_followed() {
    let p = VideoParams { motion_px_s: (14.0, 9.0), ..base() };
    let f = frames("MOVING LIGHT TEST", 12.0, &p);
    let r = decode(&f, &p);
    assert_eq!(r.result.text, "MOVING LIGHT TEST");
    assert!(r.video.moved_px > 40.0, "moved {}", r.video.moved_px);
}

#[test]
fn auto_exposure_and_rolling_flicker_are_detrended() {
    let p = VideoParams {
        roi: (50, 30, 50, 50),
        exposure_drift: 0.3,
        ae_react: 0.8,
        flicker_hz: 120.0,
        flicker_depth: 0.3,
        exposure_s: 0.004,
        rolling_shutter: true,
        ..base()
    };
    let f = frames("EXPOSURE TEST", 12.0, &p);
    assert_eq!(decode(&f, &p).result.text, "EXPOSURE TEST");
}

#[test]
fn frame_rate_limit_is_reported() {
    let p = VideoParams { fps: 15.0, ..base() };
    let r = decode(&frames("FAST TEXT SENT HERE AT TWENTY WPM", 20.0, &p), &p);
    assert!((r.video.max_wpm - 9.0).abs() < 1e-6);
    assert!(r.video.speed_exceeds_frame_rate, "{:?}", r.video);
    assert!(r.video.frames_per_dit.unwrap() < 2.0);
    let r = decode(&frames("SLOW", 8.0, &p), &p);
    assert!(!r.video.speed_exceeds_frame_rate, "{:?}", r.video);
}

#[test]
fn bad_y4m_is_an_error() {
    assert!(decode_y4m(&b"RIFF...."[..], &DecoderConfig::default(), &VideoConfig::default()).is_err());
    assert!(decode_y4m(&b"YUV4MPEG2 W4 H2 F10:1 C420p12\n"[..], &DecoderConfig::default(), &VideoConfig::default()).is_err());
}
