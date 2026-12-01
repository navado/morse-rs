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

/// A stand-in ffmpeg (shell script): the probe reports one video stream;
/// the video run executes `video_body`.
#[cfg(unix)]
fn fake_ffmpeg(dir: &std::path::Path, video_body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("ffmpeg");
    let script = format!("#!/bin/sh\ncase \"$*\" in\n  *yuv4mpegpipe*) {video_body};;\n  *) echo '  Stream #0:0: Video: h264' >&2; exit 1;;\nesac\n");
    std::fs::write(&p, script).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// Run `morse decode` with a fake ffmpeg; panics if it takes over `limit_s`.
#[cfg(unix)]
fn run_with_fake(ffmpeg: &std::path::Path, timeout_s: &str, limit_s: u64) -> std::process::Output {
    let dir = ffmpeg.parent().unwrap();
    let input = dir.join("clip.mp4");
    std::fs::write(&input, b"not really an mp4").unwrap();
    let mut child = morse()
        .args(["decode", "--json"])
        .arg(&input)
        .env("MORSE_FFMPEG", ffmpeg)
        .env("MORSE_FFMPEG_TIMEOUT_S", timeout_s)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let t0 = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if t0.elapsed().as_secs() > limit_s {
            let _ = child.kill();
            panic!("morse decode hung for over {limit_s} s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

#[cfg(unix)]
#[test]
fn ffmpeg_flooding_stderr_does_not_hang() {
    let dir = tempfile::tempdir().unwrap();
    // 300 KB of stderr (several pipe buffers) before any frame data
    let ff = fake_ffmpeg(dir.path(), "head -c 300000 /dev/zero | tr '\\0' x >&2; printf 'YUV4MPEG2 W8 H8 F10:1 Cmono\\n'; exit 0");
    let out = run_with_fake(&ff, "60", 30);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["source"], "video");
    assert_eq!(v["video"]["frames"], 0);
}

#[cfg(unix)]
#[test]
fn stuck_ffmpeg_is_killed_at_the_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let ff = fake_ffmpeg(dir.path(), "exec sleep 60");
    let t0 = std::time::Instant::now();
    let out = run_with_fake(&ff, "1", 20);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("timed out"), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(t0.elapsed().as_secs() < 10);
}
