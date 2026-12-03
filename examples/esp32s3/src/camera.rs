//! Live camera: grey QQVGA (160x120) frames from the `esp32-camera` driver
//! go to the live session, which finds the keyed light and decodes it. The
//! light search runs in the session's background thread, so frames keep
//! flowing while it works.
//!
//! Pins: Seeed XIAO ESP32S3 Sense by default, ESP32-S3-EYE with the
//! `s3eye` feature. For another board, change `PINS`.
use esp_idf_svc::sys::{self, camera};

use crate::{live_config, TextLog};

/// pwdn, reset, xclk, sda, scl, d7..d0, vsync, href, pclk
struct Pins([i32; 16]);

#[cfg(not(feature = "s3eye"))]
const PINS: Pins = Pins([-1, -1, 10, 40, 39, 48, 11, 12, 14, 16, 18, 17, 15, 38, 47, 13]);
#[cfg(feature = "s3eye")]
const PINS: Pins = Pins([-1, -1, 15, 4, 5, 16, 17, 18, 12, 10, 8, 9, 11, 6, 7, 13]);

fn init() -> Result<(), sys::esp_err_t> {
    let p = PINS.0;
    let mut c = camera::camera_config_t {
        pin_pwdn: p[0],
        pin_reset: p[1],
        pin_xclk: p[2],
        pin_d7: p[5],
        pin_d6: p[6],
        pin_d5: p[7],
        pin_d4: p[8],
        pin_d3: p[9],
        pin_d2: p[10],
        pin_d1: p[11],
        pin_d0: p[12],
        pin_vsync: p[13],
        pin_href: p[14],
        pin_pclk: p[15],
        xclk_freq_hz: 20_000_000,
        ledc_timer: camera::ledc_timer_t_LEDC_TIMER_0,
        ledc_channel: camera::ledc_channel_t_LEDC_CHANNEL_0,
        pixel_format: camera::pixformat_t_PIXFORMAT_GRAYSCALE,
        frame_size: camera::framesize_t_FRAMESIZE_QQVGA,
        jpeg_quality: 12,
        fb_count: 2,
        fb_location: camera::camera_fb_location_t_CAMERA_FB_IN_PSRAM,
        grab_mode: camera::camera_grab_mode_t_CAMERA_GRAB_LATEST,
        ..Default::default()
    };
    c.__bindgen_anon_1.pin_sccb_sda = p[3];
    c.__bindgen_anon_2.pin_sccb_scl = p[4];
    let err = unsafe { camera::esp_camera_init(&c) };
    if err == sys::ESP_OK {
        Ok(())
    } else {
        Err(err)
    }
}

pub fn run() {
    if let Err(e) = init() {
        log::error!("camera init failed: {e:#x}");
        return;
    }
    log::info!("camera on: grey 160x120, decoding");
    let mut s = morse_decoder::live::LiveSession::new(live_config(true));
    let mut log = TextLog::new();
    let (mut frames, mut t_rate) = (0u32, unsafe { sys::esp_timer_get_time() });
    loop {
        let fb = unsafe { camera::esp_camera_fb_get() };
        if fb.is_null() {
            continue;
        }
        let f = unsafe { &*fb };
        // capture time of the frame, seconds on the camera clock
        let t = f.timestamp.tv_sec as f64 + f.timestamp.tv_usec as f64 * 1e-6;
        let luma = unsafe { std::slice::from_raw_parts(f.buf, f.len) };
        s.push_frame(t, luma, f.width, f.height);
        unsafe { camera::esp_camera_fb_return(fb) };
        log.apply(&s.poll());
        frames += 1;
        let now = unsafe { sys::esp_timer_get_time() };
        if now - t_rate >= 10_000_000 {
            log::info!("{:.1} fps", frames as f64 * 1e6 / (now - t_rate) as f64);
            (frames, t_rate) = (0, now);
        }
    }
}
