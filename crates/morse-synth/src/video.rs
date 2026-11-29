use std::io::Write;
use std::path::Path;

use morse_core::{dit_s, KeySpan};
use rand::SeedableRng;
use rand_distr::{Distribution, Normal};
use serde::{Deserialize, Serialize};

use crate::error::SynthError;

/// A static camera filming one blinking light (grayscale).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoParams {
    pub fps: f32,
    pub width: u16,
    pub height: u16,
    /// Light region: x, y, w, h.
    pub roi: (u16, u16, u16, u16),
    pub on_level: u8,
    pub off_level: u8,
    pub background: u8,
    /// Auto-exposure wander: relative gain swing, slow sine (10 s period).
    pub exposure_drift: f32,
    /// Per-pixel Gaussian noise, gray levels.
    pub noise_std: f32,
    pub seed: u64,
}

impl Default for VideoParams {
    fn default() -> Self {
        Self { fps: 30.0, width: 160, height: 120, roi: (70, 50, 20, 20), on_level: 230, off_level: 30, background: 60, exposure_drift: 0.0, noise_std: 0.0, seed: 0 }
    }
}

/// How many frames one dit spans; below 2 decoding becomes unreliable.
pub fn frames_per_dit(fps: f32, wpm: f32) -> f32 {
    (fps as f64 * dit_s(wpm)) as f32
}

fn on_fraction(spans: &[KeySpan], a: f64, b: f64) -> f64 {
    let mut on = 0.0;
    for s in spans.iter().filter(|s| s.on) {
        let lo = a.max(s.start_s);
        let hi = b.min(s.start_s + s.dur_s);
        if hi > lo {
            on += hi - lo;
        }
    }
    on / (b - a)
}

/// Render frames covering `lead + timeline + lead`. Each frame integrates the
/// light over its whole interval (global shutter, full exposure).
pub fn render_frames(spans: &[KeySpan], p: &VideoParams, lead_s: f32) -> Result<Vec<Vec<u8>>, SynthError> {
    if !(1.0..=240.0).contains(&p.fps) {
        return Err(SynthError::InvalidParam(format!("fps {} outside 1..=240", p.fps)));
    }
    let (x0, y0, w, h) = p.roi;
    if w == 0 || h == 0 || x0 as u32 + w as u32 > p.width as u32 || y0 as u32 + h as u32 > p.height as u32 {
        return Err(SynthError::InvalidParam(format!("roi {:?} outside {}x{}", p.roi, p.width, p.height)));
    }
    if p.noise_std < 0.0 || !(0.0..=1.0).contains(&p.exposure_drift) {
        return Err(SynthError::InvalidParam("noise_std >= 0 and exposure_drift 0..=1 required".into()));
    }
    let lead = lead_s.max(0.0) as f64;
    let end = spans.last().map(|s| s.start_s + s.dur_s).unwrap_or(0.0);
    let fps = p.fps as f64;
    let n = ((2.0 * lead + end) * fps - 1e-9).ceil().max(0.0) as usize;
    let mut rng = rand::rngs::StdRng::seed_from_u64(p.seed);
    let noise = Normal::new(0.0, p.noise_std as f64).expect("validated");
    let (pw, ph) = (p.width as usize, p.height as usize);
    let mut frames = Vec::with_capacity(n);
    for k in 0..n {
        let a = k as f64 / fps - lead;
        let frac = on_fraction(spans, a, a + 1.0 / fps);
        let gain = 1.0 + p.exposure_drift as f64 * (2.0 * std::f64::consts::PI * (k as f64 / fps) / 10.0).sin();
        let light = (p.off_level as f64 + frac * (p.on_level as f64 - p.off_level as f64)) * gain;
        let bg = p.background as f64 * gain;
        let mut f = vec![0u8; pw * ph];
        for y in 0..ph {
            for x in 0..pw {
                let inside = x >= x0 as usize && x < (x0 + w) as usize && y >= y0 as usize && y < (y0 + h) as usize;
                let mut v = if inside { light } else { bg };
                if p.noise_std > 0.0 {
                    v += noise.sample(&mut rng);
                }
                f[y * pw + x] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
        frames.push(f);
    }
    Ok(frames)
}

/// Write grayscale frames as Y4M (`Cmono`), readable by ffmpeg.
pub fn write_y4m(path: &Path, frames: &[Vec<u8>], p: &VideoParams) -> Result<(), SynthError> {
    let rate = if p.fps.fract() == 0.0 {
        format!("{}:1", p.fps as u32)
    } else {
        format!("{}:1000", (p.fps * 1000.0).round() as u32)
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(out, "YUV4MPEG2 W{} H{} F{} Ip A1:1 Cmono", p.width, p.height, rate)?;
    for f in frames {
        out.write_all(b"FRAME\n")?;
        out.write_all(f)?;
    }
    out.flush()?;
    Ok(())
}
