//! morse-rs on an ESP32-S3, three parts:
//!
//! 1. Audio: an embedded 8 kHz clip goes to the stream decoder in 20 ms
//!    chunks, as a microphone or I2S codec would deliver it.
//! 2. Video benchmark: 160x120 grey frames of a keyed light are drawn on the
//!    chip (no camera needed) and fed to the live session at 15 and 25 fps.
//! 3. With the `camera` feature: the camera's grey QQVGA frames go to the
//!    live session forever and the decoded text is logged.
//!
//! Each benchmark prints the text, the speed against real time, the slowest
//! chunk or frame and the heap it used.
use esp_idf_svc::sys;
use morse_decoder::live::{LiveConfig, LiveEvent, LiveSession, LiveText};
use morse_decoder::{StreamConfig, StreamDecoder};

#[cfg(feature = "camera")]
mod camera;

static CLIP: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/clip.s16"));
static TRUTH: &str = include_str!(concat!(env!("OUT_DIR"), "/clip.txt"));
static KEYS8: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/keys8.f32"));
static KEYS15: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/keys15.f32"));
static VIDEO_TRUTH: &str = include_str!(concat!(env!("OUT_DIR"), "/video.txt"));
const SR: u32 = 8000;
const W: usize = 160;
const H: usize = 120;

fn free_heap() -> usize {
    unsafe { sys::heap_caps_get_free_size(sys::MALLOC_CAP_8BIT) }
}
fn min_free_heap() -> usize {
    unsafe { sys::heap_caps_get_minimum_free_size(sys::MALLOC_CAP_8BIT) }
}
fn now_us() -> i64 {
    unsafe { sys::esp_timer_get_time() }
}

/// Live-session settings that fit the chip: 32-cell grid, 15 s window,
/// 4 kHz tone. Measured on the desktop: about 2 MB peak heap and 0 % CER
/// from 8 WPM at 15 fps to 15 WPM at 25 fps.
pub fn live_config(background: bool) -> LiveConfig {
    let mut c = LiveConfig { window_s: 15.0, sample_rate: 4000, redecode: false, background, fusion: false, ..Default::default() };
    c.stream = StreamConfig::default();
    c.video.grid_w = 32;
    c
}

/// Logs the session's text whenever it changes.
pub struct TextLog {
    host: LiveText,
    shown: String,
}

impl TextLog {
    pub fn new() -> Self {
        Self { host: LiveText::default(), shown: String::new() }
    }

    pub fn apply(&mut self, evs: &[LiveEvent]) {
        for e in evs {
            match e {
                LiveEvent::Light { roi, polarity, .. } => log::info!("light at {roi:?} ({polarity:?})"),
                LiveEvent::LightLost { .. } => log::info!("light lost, searching"),
                _ => {}
            }
        }
        self.host.apply(evs);
        let t = self.host.text();
        if t != self.shown {
            log::info!("text: {}", t.trim());
            self.shown = t;
        }
    }

    pub fn text(&self) -> String {
        self.host.text()
    }
}

fn audio(name: &str, cfg: StreamConfig, pcm: &[f32]) {
    let before = free_heap();
    let low_before = min_free_heap();
    let t0 = now_us();
    let mut d = StreamDecoder::new(SR, cfg);
    let mut worst_chunk_us = 0i64;
    for c in pcm.chunks((SR / 50) as usize) {
        let t = now_us();
        d.push(c);
        let _ = d.poll();
        worst_chunk_us = worst_chunk_us.max(now_us() - t);
    }
    let _ = d.flush();
    let secs = (now_us() - t0) as f64 / 1e6;
    let dur = pcm.len() as f64 / SR as f64;
    let peak = before.saturating_sub(min_free_heap().min(low_before));
    log::info!(
        "audio, {name}: {dur:.1} s in {secs:.2} s = {:.2}x real time, worst 20 ms chunk {:.1} ms, peak heap ~{} KB",
        dur / secs,
        worst_chunk_us as f64 / 1000.0,
        peak / 1024
    );
    log::info!("audio, {name}: text {}", d.final_text().trim());
}

/// Key-down spans (start, duration) from a build-script file.
fn keys(b: &[u8]) -> Vec<(f32, f32)> {
    b.chunks_exact(8).map(|c| (f32::from_le_bytes([c[0], c[1], c[2], c[3]]), f32::from_le_bytes([c[4], c[5], c[6], c[7]]))).collect()
}

/// Share of the frame interval `[a, b)` the key is down.
fn on_share(keys: &[(f32, f32)], a: f32, b: f32) -> f32 {
    keys.iter().map(|&(s, d)| ((s + d).min(b) - s.max(a)).max(0.0)).sum::<f32>() / (b - a)
}

/// One grey frame: background 60, a 12x12 light at (50, 40) between 30
/// and 230 by the share of the frame it is lit, +-4 levels of noise.
fn draw(frame: &mut [u8], on: f32, rng: &mut u32) {
    for (i, px) in frame.iter_mut().enumerate() {
        let (x, y) = (i % W, i / W);
        let base = if (50..62).contains(&x) && (40..52).contains(&y) { 30.0 + 200.0 * on } else { 60.0 };
        *rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = ((*rng >> 24) as f32 / 255.0 - 0.5) * 8.0;
        *px = (base + noise).clamp(0.0, 255.0) as u8;
    }
}

fn video(fps: f32, wpm: u32, spans: &[(f32, f32)]) {
    let lead = 3.0f32;
    let end = spans.last().map_or(0.0, |k| k.0 + k.1) + 2.0 * lead;
    let n = (end * fps) as usize;
    let mut frame = vec![0u8; W * H];
    let mut rng = 1000u32;
    let before = free_heap();
    let low_before = min_free_heap();
    let mut s = LiveSession::new(live_config(false));
    let mut log = TextLog::new();
    let (mut busy_us, mut worst_us) = (0i64, 0i64);
    for k in 0..n {
        let (a, b) = (k as f32 / fps - lead, (k + 1) as f32 / fps - lead);
        draw(&mut frame, on_share(spans, a, b), &mut rng);
        let t0 = now_us();
        s.push_frame((k as f64 + 0.5) / fps as f64, &frame, W, H);
        let evs = s.poll();
        let dt = now_us() - t0;
        busy_us += dt;
        worst_us = worst_us.max(dt);
        log.apply(&evs);
    }
    log.apply(&s.finish());
    let peak = before.saturating_sub(min_free_heap().min(low_before));
    log::info!(
        "video {fps} fps, {wpm} WPM: {end:.0} s of frames, decoder busy {:.0} % of real time, mean {:.1} ms/frame (budget {:.0}), worst frame {:.0} ms, peak heap ~{} KB",
        100.0 * busy_us as f64 / 1e6 / end as f64,
        busy_us as f64 / 1000.0 / n as f64,
        1000.0 / fps,
        worst_us as f64 / 1000.0,
        peak / 1024
    );
    log::info!("video {fps} fps, {wpm} WPM: text {}", log.text().trim());
}

fn main() {
    sys::link_patches();
    esp_idf_svc::log::EspLogger::initialize_default();
    // the live session's background thread runs the light search
    std::env::set_var("RUST_MIN_STACK", "65536");
    log::info!("morse-rs on ESP32-S3: free heap {} KB (internal + PSRAM)", free_heap() / 1024);

    log::info!("audio sent: {TRUTH}");
    let pcm: Vec<f32> = CLIP.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
    let mut cfg = StreamConfig::default();
    cfg.history_s = 10.0;
    audio("history 10 s", cfg, &pcm);
    cfg.decoder.neural = false;
    audio("history 10 s, no net", cfg, &pcm);
    drop(pcm);

    log::info!("video sent: {VIDEO_TRUTH}");
    video(15.0, 8, &keys(KEYS8));
    video(25.0, 15, &keys(KEYS15));
    log::info!("benchmarks done");

    #[cfg(feature = "camera")]
    camera::run();

    loop {
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}
