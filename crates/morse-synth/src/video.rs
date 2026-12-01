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
    /// Light motion, px/s (x, y); the light bounces off the frame edges.
    pub motion_px_s: (f32, f32),
    /// Reactive auto-exposure: 0 = off, 1 = the gain fully tracks the mean
    /// frame brightness back to its first-frame value (time constant 0.4 s),
    /// so a big light turning on dims the whole picture.
    pub ae_react: f32,
    /// Room light flicker frequency (mains: 100 or 120 Hz); 0 = none.
    pub flicker_hz: f32,
    /// Flicker modulation depth of the room light, 0..=1.
    pub flicker_depth: f32,
    /// Exposure per row, seconds; 0 = the whole frame interval.
    pub exposure_s: f32,
    /// Rolling shutter: rows are read out one after another over the frame
    /// interval, so flicker shows as moving horizontal bands.
    pub rolling_shutter: bool,
    /// Light is lit while the key is up (dark marks).
    pub invert: bool,
    /// A steady bright lamp: x, y, w, h (level 250).
    pub steady_light: Option<(u16, u16, u16, u16)>,
    /// A periodic blinker (level `on_level`): x, y, w, h, period s, duty 0..1.
    pub blinker: Option<(u16, u16, u16, u16, f32, f32)>,
}

impl Default for VideoParams {
    fn default() -> Self {
        Self {
            fps: 30.0,
            width: 160,
            height: 120,
            roi: (70, 50, 20, 20),
            on_level: 230,
            off_level: 30,
            background: 60,
            exposure_drift: 0.0,
            noise_std: 0.0,
            seed: 0,
            motion_px_s: (0.0, 0.0),
            ae_react: 0.0,
            flicker_hz: 0.0,
            flicker_depth: 0.0,
            exposure_s: 0.0,
            rolling_shutter: false,
            invert: false,
            steady_light: None,
            blinker: None,
        }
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

/// Share of `[a, b)` during which a square wave of `period` and `duty` is on
/// (on at the start of each period).
fn periodic_fraction(a: f64, b: f64, period: f64, duty: f64) -> f64 {
    let on = duty.clamp(0.0, 1.0) * period;
    let cum = |t: f64| (t / period).floor() * on + (t.rem_euclid(period)).min(on);
    (cum(b) - cum(a)) / (b - a)
}

/// Mean of `1 + depth cos(2 pi f t)` over `[a, a + e)`: room light under mains flicker.
fn flicker_mean(a: f64, e: f64, f: f64, depth: f64) -> f64 {
    if f <= 0.0 || depth == 0.0 {
        return 1.0;
    }
    let w = 2.0 * std::f64::consts::PI * f;
    1.0 + depth * ((w * (a + e)).sin() - (w * a).sin()) / (w * e)
}

/// Triangle-wave bounce of `x` into `0..=max`.
fn bounce(x: f64, max: f64) -> f64 {
    if max <= 0.0 {
        return 0.0;
    }
    let m = x.rem_euclid(2.0 * max);
    if m > max {
        2.0 * max - m
    } else {
        m
    }
}

fn check_box(name: &str, b: (u16, u16, u16, u16), p: &VideoParams) -> Result<(), SynthError> {
    let (x0, y0, w, h) = b;
    if w == 0 || h == 0 || x0 as u32 + w as u32 > p.width as u32 || y0 as u32 + h as u32 > p.height as u32 {
        return Err(SynthError::InvalidParam(format!("{name} {b:?} outside {}x{}", p.width, p.height)));
    }
    Ok(())
}

fn inside(x: usize, y: usize, b: (usize, usize, usize, usize)) -> bool {
    x >= b.0 && x < b.0 + b.2 && y >= b.1 && y < b.1 + b.3
}

/// Render frames covering `lead + timeline + lead`. Each frame integrates the
/// light over its exposure (default: the whole frame interval, global
/// shutter). Optional effects: a moving light, reactive auto-exposure, room
/// light flicker with a rolling shutter, inverted polarity, a steady lamp and
/// a periodic blinker as distractors.
pub fn render_frames(spans: &[KeySpan], p: &VideoParams, lead_s: f32) -> Result<Vec<Vec<u8>>, SynthError> {
    if !(1.0..=240.0).contains(&p.fps) {
        return Err(SynthError::InvalidParam(format!("fps {} outside 1..=240", p.fps)));
    }
    check_box("roi", p.roi, p)?;
    if let Some(b) = p.steady_light {
        check_box("steady_light", b, p)?;
    }
    if let Some((x, y, w, h, per, duty)) = p.blinker {
        check_box("blinker", (x, y, w, h), p)?;
        if per <= 0.0 || !(0.0..=1.0).contains(&duty) {
            return Err(SynthError::InvalidParam("blinker period > 0 and duty 0..=1 required".into()));
        }
    }
    if p.noise_std < 0.0 || !(0.0..=1.0).contains(&p.exposure_drift) {
        return Err(SynthError::InvalidParam("noise_std >= 0 and exposure_drift 0..=1 required".into()));
    }
    if !(0.0..=1.0).contains(&p.ae_react) || !(0.0..=1.0).contains(&p.flicker_depth) || p.flicker_hz < 0.0 || p.exposure_s < 0.0 {
        return Err(SynthError::InvalidParam("ae_react and flicker_depth 0..=1, flicker_hz and exposure_s >= 0 required".into()));
    }
    let lead = lead_s.max(0.0) as f64;
    let end = spans.last().map(|s| s.start_s + s.dur_s).unwrap_or(0.0);
    let fps = p.fps as f64;
    let frame_t = 1.0 / fps;
    let expo = if p.exposure_s > 0.0 { (p.exposure_s as f64).min(frame_t) } else { frame_t };
    let readout = if p.rolling_shutter { frame_t - expo } else { 0.0 };
    let n = ((2.0 * lead + end) * fps - 1e-9).ceil().max(0.0) as usize;
    let mut rng = rand::rngs::StdRng::seed_from_u64(p.seed);
    let noise = Normal::new(0.0, p.noise_std as f64).expect("validated");
    let (pw, ph) = (p.width as usize, p.height as usize);
    let (rx, ry, rw, rh) = (p.roi.0 as f64, p.roi.1 as f64, p.roi.2 as usize, p.roi.3 as usize);
    let steady = p.steady_light.map(|b| (b.0 as usize, b.1 as usize, b.2 as usize, b.3 as usize));
    let blink = p.blinker.map(|b| ((b.0 as usize, b.1 as usize, b.2 as usize, b.3 as usize), b.4 as f64, b.5 as f64));
    let (on_l, off_l, bg_l) = (p.on_level as f64, p.off_level as f64, p.background as f64);
    let ae_alpha = 1.0 - (-1.0 / (fps * 0.4)).exp();
    let (mut ae_gain, mut ae_target) = (1.0f64, None::<f64>);
    let mut raw = vec![0.0f64; pw * ph];
    let mut frames = Vec::with_capacity(n);
    for k in 0..n {
        let a = k as f64 / fps - lead;
        let t_mid = k as f64 / fps + 0.5 * frame_t;
        // light position this frame
        let lx = bounce(rx + p.motion_px_s.0 as f64 * t_mid, (pw - rw) as f64).round() as usize;
        let ly = bounce(ry + p.motion_px_s.1 as f64 * t_mid, (ph - rh) as f64).round() as usize;
        let light_box = (lx, ly, rw, rh);
        let drift = 1.0 + p.exposure_drift as f64 * (2.0 * std::f64::consts::PI * (k as f64 / fps) / 10.0).sin();
        let mut prev_row: Option<(f64, f64, f64)> = None;
        for y in 0..ph {
            let row_a = a + readout * y as f64 / ph as f64;
            if prev_row.is_none_or(|r| r.0 != row_a) {
                let mut frac = on_fraction(spans, row_a, row_a + expo);
                if p.invert {
                    frac = 1.0 - frac;
                }
                let room = flicker_mean(row_a + lead, expo, p.flicker_hz as f64, p.flicker_depth as f64);
                prev_row = Some((row_a, frac, room));
            }
            let (_, frac, room) = prev_row.expect("set");
            let light = off_l * room + frac * (on_l - off_l);
            let bgv = bg_l * room;
            let blink_on = blink.map(|(_, per, duty)| periodic_fraction(row_a + lead, row_a + lead + expo, per, duty));
            for x in 0..pw {
                let mut v = if inside(x, y, light_box) { light } else { bgv };
                if let Some(b) = steady {
                    if inside(x, y, b) {
                        v = 250.0;
                    }
                }
                if let (Some((b, _, _)), Some(f)) = (blink, blink_on) {
                    if inside(x, y, b) {
                        v = off_l * room + f * (on_l - off_l);
                    }
                }
                raw[y * pw + x] = v;
            }
        }
        let mut gain = drift;
        if p.ae_react > 0.0 {
            let m = raw.iter().sum::<f64>() / raw.len() as f64;
            let target = *ae_target.get_or_insert(m);
            gain *= 1.0 + p.ae_react as f64 * (ae_gain - 1.0);
            // the camera reacts to what it just measured (one frame late)
            ae_gain += ae_alpha * (target / (m * drift).max(1e-3) - ae_gain);
        }
        let mut f = vec![0u8; pw * ph];
        for (o, &r) in f.iter_mut().zip(raw.iter()) {
            let mut v = r * gain;
            if p.noise_std > 0.0 {
                v += noise.sample(&mut rng);
            }
            *o = v.round().clamp(0.0, 255.0) as u8;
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
