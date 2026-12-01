use morse_core::KeySpan;
use morse_synth::{frames_per_dit, render_frames, write_y4m, VideoParams};

fn params() -> VideoParams {
    VideoParams {
        fps: 10.0,
        width: 160,
        height: 120,
        roi: (70, 50, 20, 20),
        on_level: 230,
        off_level: 30,
        background: 60,
        exposure_drift: 0.0,
        noise_std: 0.0,
        seed: 1,
        ..Default::default()
    }
}

fn roi_mean(f: &[u8], p: &VideoParams) -> f64 {
    let (x0, y0, w, h) = p.roi;
    let mut s = 0u64;
    for y in y0..y0 + h {
        for x in x0..x0 + w {
            s += f[y as usize * p.width as usize + x as usize] as u64;
        }
    }
    s as f64 / (w as u64 * h as u64) as f64
}

#[test]
fn partial_exposure_gives_midlevel() {
    let p = params();
    // frame 0 [0,0.1): off; frame 1 [0.1,0.2): half on; frame 2 fully on
    let spans = vec![KeySpan { on: false, start_s: 0.0, dur_s: 0.15 }, KeySpan { on: true, start_s: 0.15, dur_s: 0.15 }];
    let f = render_frames(&spans, &p, 0.0).unwrap();
    assert_eq!(f.len(), 3);
    assert!((roi_mean(&f[0], &p) - 30.0).abs() < 1.0);
    assert!((roi_mean(&f[1], &p) - 130.0).abs() < 2.0);
    assert!((roi_mean(&f[2], &p) - 230.0).abs() < 1.0);
    assert_eq!(f[1][0], 60);
    assert_eq!(f[1].len(), 160 * 120);
}

#[test]
fn fpd() {
    assert!((frames_per_dit(30.0, 20.0) - 1.8).abs() < 1e-6);
}

#[test]
fn y4m_header() {
    let p = VideoParams { fps: 30.0, ..params() };
    let spans = vec![KeySpan { on: true, start_s: 0.0, dur_s: 0.1 }];
    let f = render_frames(&spans, &p, 0.0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.y4m");
    write_y4m(&path, &f, &p).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"YUV4MPEG2 W160 H120 F30:1"));
    assert_eq!(bytes.len(), bytes.iter().position(|&b| b == b'\n').unwrap() + 1 + f.len() * (6 + 160 * 120));
}

#[test]
fn invalid_roi_rejected() {
    let p = VideoParams { roi: (150, 0, 20, 20), ..params() };
    assert!(render_frames(&[KeySpan { on: true, start_s: 0.0, dur_s: 0.1 }], &p, 0.0).is_err());
}

#[test]
fn noise_is_seeded() {
    let p = VideoParams { noise_std: 4.0, exposure_drift: 0.2, ..params() };
    let s = vec![KeySpan { on: true, start_s: 0.0, dur_s: 1.0 }];
    assert_eq!(render_frames(&s, &p, 0.1).unwrap(), render_frames(&s, &p, 0.1).unwrap());
}
