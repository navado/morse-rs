//! A closed stdout (`morse ... | head`) ends the command quietly with
//! status 0 instead of a "failed printing to stdout" panic.
use std::process::{Command, Stdio};

fn closed_stdout() -> std::io::PipeWriter {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    writer
}

#[test]
fn packs_list_into_a_closed_pipe_exits_quietly() {
    let out = Command::new(env!("CARGO_BIN_EXE_morse")).args(["packs", "list"]).stdout(closed_stdout()).stderr(Stdio::piped()).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "status {:?}, stderr: {err}", out.status);
    assert!(err.is_empty(), "stderr: {err}");
}

#[test]
fn decode_json_into_a_closed_pipe_exits_quietly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cq.wav");
    let s = morse_core::timeline(&morse_core::encode("CQ", morse_core::EncodeOpts::default()).unwrap(), &morse_core::TimingParams::default()).unwrap();
    let x = morse_synth::render_audio(&s, &morse_synth::ToneParams::default(), &morse_synth::ChannelParams::default(), 8000, 0.5).unwrap();
    morse_synth::write_wav(&path, &x, 8000).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_morse")).args(["decode", "--json"]).arg(&path).stdout(closed_stdout()).stderr(Stdio::piped()).output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "status {:?}, stderr: {err}", out.status);
    assert!(err.is_empty(), "stderr: {err}");
}

#[test]
fn other_errors_still_fail() {
    let out = Command::new(env!("CARGO_BIN_EXE_morse")).args(["decode", "no-such-file.wav"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("Error:"));
}
