//! `morse decode --freq / --channels` and `morse stream --freq`.
use std::process::Command;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_synth::{render_audio, write_wav, ChannelParams, QrmTone, ToneParams};

fn morse() -> Command {
    Command::new(env!("CARGO_BIN_EXE_morse"))
}

/// Two stations: 700 Hz (wanted) and 1100 Hz, 6 dB weaker, other text.
fn two_stations(dir: &std::path::Path) -> std::path::PathBuf {
    let s = timeline(&encode("CQ DE DL1ABC K", EncodeOpts::default()).unwrap(), &TimingParams { wpm: 20.0, ..Default::default() }).unwrap();
    let qrm = vec![QrmTone { freq_hz: 1100.0, rel_db: -6.0, wpm: 18.0, text: "TEST SM5XYZ".into() }];
    let x = render_audio(&s, &ToneParams::default(), &ChannelParams { snr_db: Some(20.0), seed: 2, qrm, ..Default::default() }, 8000, 0.5).unwrap();
    let p = dir.join("two.wav");
    write_wav(&p, &x, 8000).unwrap();
    p
}

fn run(args: &[&str], p: &std::path::Path) -> (String, String) {
    let out = morse().args(args).arg(p).output().unwrap();
    assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    (String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

#[test]
fn freq_pins_a_channel_and_channels_lists_them() {
    let dir = tempfile::tempdir().unwrap();
    let p = two_stations(dir.path());
    assert_eq!(run(&["decode"], &p).0.trim(), "CQ DE DL1ABC K");
    assert_eq!(run(&["decode", "--freq", "1100"], &p).0.trim(), "TEST SM5XYZ");
    assert_eq!(run(&["stream", "--freq", "1100"], &p).1.trim(), "TEST SM5XYZ");
    let (out, _) = run(&["decode", "--channels", "all"], &p);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    let hz = |l: &str| l.split_whitespace().next().unwrap().parse::<f32>().unwrap();
    assert!((hz(lines[0]) - 700.0).abs() < 3.0 && lines[0].ends_with("CQ DE DL1ABC K"), "{out}");
    assert!((hz(lines[1]) - 1100.0).abs() < 3.0 && lines[1].ends_with("TEST SM5XYZ"), "{out}");
    let (j, _) = run(&["decode", "--channels", "1", "--json"], &p);
    let v: serde_json::Value = serde_json::from_str(&j).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    let bad = morse().args(["decode", "--freq", "5000"]).arg(&p).output().unwrap();
    assert!(!bad.status.success());
}
