//! `morse listen --wav --realtime`: a file through the live path. Never
//! opens the microphone.
use std::process::Command;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_synth::{render_audio, write_wav, ChannelParams, ToneParams};

fn morse() -> Command {
    Command::new(env!("CARGO_BIN_EXE_morse"))
}

fn wav(dir: &std::path::Path, text: &str, wpm: f32) -> std::path::PathBuf {
    let s = timeline(&encode(text, EncodeOpts::default()).unwrap(), &TimingParams { wpm, ..Default::default() }).unwrap();
    let ch = ChannelParams { snr_db: Some(15.0), seed: 4, ..Default::default() };
    let x = render_audio(&s, &ToneParams::default(), &ch, 8000, 0.5).unwrap();
    let p = dir.join("live.wav");
    write_wav(&p, &x, 8000).unwrap();
    p
}

fn stream_final(p: &std::path::Path) -> String {
    let out = morse().arg("stream").arg(p).output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stderr).unwrap().trim().to_string()
}

fn listen_json(p: &std::path::Path, extra: &[&str]) -> (Vec<serde_json::Value>, String) {
    let out = morse().args(["listen", "--json", "--realtime", "--speed", "25", "--wav"]).arg(p).args(extra).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let lines: Vec<serde_json::Value> = String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let done = lines.last().unwrap();
    assert_eq!(done["kind"], "done");
    let text = done["text"].as_str().unwrap().to_string();
    // the host contract reproduces the final text
    let finals: String = lines.iter().filter(|v| v["kind"] == "final").map(|v| v["text"].as_str().unwrap()).collect();
    assert_eq!(finals, text);
    (lines, text)
}

#[test]
fn listen_wav_realtime_equals_stream_decode() {
    let dir = tempfile::tempdir().unwrap();
    let msg = "CQ CQ DE W1ABC W1ABC PSE K";
    let p = wav(dir.path(), msg, 22.0);
    let stream = stream_final(&p);
    assert_eq!(stream, msg);
    // live path only
    let (_, text) = listen_json(&p, &["--no-redecode"]);
    assert_eq!(text, stream);
    // with window re-decodes
    let (lines, text) = listen_json(&p, &[]);
    assert_eq!(text, stream);
    assert!(lines.iter().any(|v| v["kind"] == "redecode" && v["reason"] == "lock" && v["ok"] == true));
    assert!(lines.iter().any(|v| v["kind"] == "partial"));
}

#[test]
fn listen_text_output_has_partial_and_final_lines() {
    let dir = tempfile::tempdir().unwrap();
    let p = wav(dir.path(), "TEST DE M9", 25.0);
    let out = morse().args(["listen", "--wav"]).arg(&p).output().unwrap();
    assert!(out.status.success());
    let s = String::from_utf8(out.stdout).unwrap();
    assert!(s.lines().any(|l| l.contains("partial")), "{s}");
    assert!(s.lines().any(|l| l.contains("final")), "{s}");
    assert_eq!(s.lines().last().unwrap(), "text: TEST DE M9");
}

#[cfg(not(feature = "capture"))]
#[test]
fn listen_without_capture_feature_needs_a_file() {
    let out = morse().arg("listen").output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--features capture"));
}
