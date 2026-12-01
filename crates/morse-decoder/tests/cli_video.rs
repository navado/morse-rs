//! `morse decode` routes by extension: .y4m to the video front end, other
//! containers through ffmpeg (skipped when ffmpeg is not installed).
use std::process::Command;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_synth::{render_frames, write_y4m, VideoParams};

fn morse() -> Command {
    Command::new(env!("CARGO_BIN_EXE_morse"))
}

#[test]
fn decode_y4m_json_has_video_metadata() {
    let p = VideoParams { noise_std: 2.0, invert: true, ..Default::default() };
    let spans = timeline(&encode("CQ M6", EncodeOpts::default()).unwrap(), &TimingParams { wpm: 12.0, ..Default::default() }).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("light.y4m");
    write_y4m(&path, &render_frames(&spans, &p, 0.5).unwrap(), &p).unwrap();
    let out = morse().args(["decode", "--json"]).arg(&path).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["text"], "CQ M6");
    assert_eq!(v["source"], "video");
    assert_eq!(v["video"]["polarity"], "dark");
    assert_eq!(v["video"]["max_wpm"], 18.0);
    assert!(v["video"]["roi"].is_array());
}

fn ffmpeg_available() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success()) || std::path::Path::new("/opt/homebrew/bin/ffmpeg").is_file()
}

#[test]
fn decode_mp4_demo_through_ffmpeg() {
    if !ffmpeg_available() {
        eprintln!("ffmpeg not installed: skipped");
        return;
    }
    let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/media/video-demo.mp4");
    let out = morse().args(["decode", "--json", demo]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["text"], "CQ TEST");
    // the light and the soundtrack both decode
    assert_eq!(v["tracks"]["video"]["text"], "CQ TEST");
    assert_eq!(v["tracks"]["audio"]["text"], "CQ TEST");
    assert!(v["video"]["fps"].as_f64().unwrap() > 29.0);
}

#[test]
fn missing_ffmpeg_is_a_clear_error() {
    let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/media/video-demo.mp4");
    let out = morse().args(["decode", demo]).env("MORSE_FFMPEG", "/nonexistent/ffmpeg").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("needs ffmpeg"));
}
