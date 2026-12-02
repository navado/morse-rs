//! Pipe mode: `morse encode` to stdout, `morse decode -` and `morse stream -`
//! from stdin, connected by real OS pipes between processes.
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const TEXT: &str = "TEST DE W1AW";

fn morse() -> Command {
    Command::new(env!("CARGO_BIN_EXE_morse"))
}

fn spawn(args: &[&str], stdin: Stdio) -> Child {
    morse().args(args).stdin(stdin).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
}

/// `morse <enc> | morse <dec>`: (decoder stdout, decoder stderr).
fn pipeline(enc: &[&str], dec: &[&str]) -> (String, String) {
    let mut e = morse().args(enc).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let d = spawn(dec, Stdio::from(e.stdout.take().unwrap())).wait_with_output().unwrap();
    let eo = e.wait_with_output().unwrap();
    assert!(eo.status.success(), "encode {enc:?}: {}", String::from_utf8_lossy(&eo.stderr));
    let (out, err) = (String::from_utf8_lossy(&d.stdout).into_owned(), String::from_utf8_lossy(&d.stderr).into_owned());
    assert!(d.status.success(), "decode {dec:?}: {err}");
    (out, err)
}

fn encoded(args: &[&str]) -> Vec<u8> {
    let o = morse().arg("encode").args(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}

/// Run `morse args` with `input` on stdin.
fn feed(args: &[&str], input: &[u8]) -> std::process::Output {
    let mut c = spawn(args, Stdio::piped());
    let mut w = c.stdin.take().unwrap();
    let data = input.to_vec();
    let t = std::thread::spawn(move || {
        let _ = w.write_all(&data);
    });
    let o = c.wait_with_output().unwrap();
    t.join().unwrap();
    o
}

// ---------------------------------------------------------------- decode -

#[test]
fn wav_round_trip_decode() {
    let (out, _) = pipeline(&["encode", TEXT], &["decode", "-"]);
    assert_eq!(out.trim(), TEXT);
}

#[test]
fn input_flag_and_json() {
    let (out, _) = pipeline(&["encode", "--wpm", "25", TEXT], &["decode", "--json", "--input", "-"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["text"], TEXT);
    assert_eq!(v["source"], "audio");
    assert!((v["wpm"].as_f64().unwrap() - 25.0).abs() < 2.5, "{v}");
}

#[test]
fn raw_s16le_round_trip_decode() {
    let (out, _) = pipeline(&["encode", "--raw", TEXT], &["decode", "--raw", "-"]);
    assert_eq!(out.trim(), TEXT);
}

#[test]
fn raw_f32le_round_trip_decode() {
    let (out, _) = pipeline(&["encode", "--raw", "--format", "f32le", "--rate", "16000", TEXT], &["decode", "--raw", "--format", "f32le", "--rate", "16000", "-"]);
    assert_eq!(out.trim(), TEXT);
}

#[test]
fn raw_stereo_u8_round_trip_decode() {
    // interleave the mono u8 stream into two channels
    let mono = encoded(&["--raw", "--format", "u8", TEXT]);
    let stereo: Vec<u8> = mono.iter().flat_map(|&b| [b, b]).collect();
    let o = feed(&["decode", "--raw", "--format", "u8", "--raw-channels", "2", "-"], &stereo);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), TEXT);
}

#[test]
fn y4m_round_trip_decode() {
    let (out, _) = pipeline(&["encode", "--video", TEXT], &["decode", "--json", "-"]);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["text"], TEXT);
    assert_eq!(v["source"], "video");
}

#[test]
fn y4m_mono_round_trip_decode() {
    let (out, _) = pipeline(&["encode", "--video", "--pix", "mono", "--size", "96x64", "--fps", "25", "CQ"], &["decode", "--medium", "light", "-"]);
    assert_eq!(out.trim(), "CQ");
}

#[test]
fn noisy_jittered_farnsworth_prosign() {
    let (out, _) = pipeline(&["encode", "--snr", "8", "--jitter", "0.08", "CQ DE DL1ABC <SK>"], &["decode", "-"]);
    assert_eq!(out.trim(), "CQ DE DL1ABC <SK>");
    let (out, _) = pipeline(&["encode", "--wpm", "20", "--farnsworth", "12", "PARIS PARIS"], &["decode", "-"]);
    assert_eq!(out.trim(), "PARIS PARIS");
}

#[test]
fn national_table() {
    let (out, _) = pipeline(&["encode", "--table", "cyrillic-ru", "ПРИВЕТ МИР"], &["decode", "--packs", "ru", "-"]);
    assert_eq!(out.trim(), "ПРИВЕТ МИР");
}

/// Text on stdin is sent line by line under a WAV header of unknown length
/// (0xFFFFFFFF), which the reader takes as "to the end of input".
#[test]
fn stdin_text_streams_a_wav_of_unknown_length() {
    let mut e = spawn(&["encode"], Stdio::piped());
    e.stdin.take().unwrap().write_all(b"TEST\nDE W1AW\n").unwrap();
    let o = e.wait_with_output().unwrap();
    assert!(o.status.success());
    assert_eq!(&o.stdout[4..8], &[0xff; 4]);
    assert_eq!(&o.stdout[40..44], &[0xff; 4]);
    let d = feed(&["decode", "-"], &o.stdout);
    assert_eq!(String::from_utf8_lossy(&d.stdout).trim(), TEXT);
}

/// A WAV saved from a pipe keeps the placeholder sizes; `decode FILE` and
/// `stream FILE` read it to the end of the file, as they do on stdin.
#[test]
fn wav_file_with_placeholder_sizes_decodes() {
    let mut e = spawn(&["encode"], Stdio::piped());
    e.stdin.take().unwrap().write_all(b"TEST DE W1AW\n").unwrap();
    let o = e.wait_with_output().unwrap();
    assert_eq!(&o.stdout[40..44], &[0xff; 4]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("piped.wav");
    std::fs::write(&path, &o.stdout).unwrap();
    for args in [&["decode"][..], &["decode", "--channels", "1"][..]] {
        let d = morse().args(args).arg(&path).output().unwrap();
        assert!(d.status.success(), "{args:?}: {}", String::from_utf8_lossy(&d.stderr));
        assert!(String::from_utf8_lossy(&d.stdout).contains(TEXT), "{args:?}: {}", String::from_utf8_lossy(&d.stdout));
    }
    let s = morse().arg("stream").arg(&path).output().unwrap();
    assert!(s.status.success());
    assert_eq!(stream_text(&String::from_utf8_lossy(&s.stderr)), TEXT);
}

/// Redirected to a file (`> out.wav`), the header is fixed at the end so
/// any WAV reader opens it.
#[test]
fn stdin_text_to_a_file_gets_exact_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.wav");
    let mut e = morse().arg("encode").stdin(Stdio::piped()).stdout(std::fs::File::create(&path).unwrap()).spawn().unwrap();
    e.stdin.take().unwrap().write_all(b"TEST DE W1AW\n").unwrap();
    assert!(e.wait().unwrap().success());
    let b = std::fs::read(&path).unwrap();
    assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()) as usize, b.len() - 44);
    let o = morse().arg("decode").arg(&path).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), TEXT);
}

// ---------------------------------------------------------------- stream -

fn stream_text(err: &str) -> String {
    err.lines().last().unwrap_or("").trim().to_string()
}

#[test]
fn wav_round_trip_stream() {
    let (out, err) = pipeline(&["encode", TEXT], &["stream", "-"]);
    assert_eq!(stream_text(&err), TEXT);
    assert!(out.lines().all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()));
    assert!(out.contains(r#""kind":"partial""#));
}

#[test]
fn raw_s16le_round_trip_stream() {
    let (_, err) = pipeline(&["encode", "--raw", TEXT], &["stream", "--raw", "-"]);
    assert_eq!(stream_text(&err), TEXT);
}

#[test]
fn raw_f32le_round_trip_stream() {
    let (_, err) = pipeline(&["encode", "--raw", "--format", "f32le", "--rate", "11025", TEXT], &["stream", "--raw", "--format", "f32le", "--rate", "11025", "-"]);
    assert_eq!(stream_text(&err), TEXT);
}

#[test]
fn y4m_round_trip_stream() {
    let (out, err) = pipeline(&["encode", "--video", TEXT], &["stream", "-"]);
    assert_eq!(stream_text(&err), TEXT);
    assert!(out.contains(r#""kind":"light""#), "{out}");
}

/// Events come out while the input is still open: write the first half,
/// wait for a decoded character, then send the rest.
#[test]
fn stream_prints_before_end_of_input() {
    let wav = encoded(&["--raw", "CQ CQ CQ DE W1AW W1AW K"]);
    let mut c = spawn(&["stream", "--raw", "-"], Stdio::piped());
    let mut w = c.stdin.take().unwrap();
    let half = wav.len() / 2;
    w.write_all(&wav[..half]).unwrap();
    w.flush().unwrap();
    let (tx, rx) = mpsc::channel();
    let out = c.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        for l in BufReader::new(out).lines() {
            let l = l.unwrap();
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut got = String::new();
    while !got.contains(r#""kind":"partial""#) {
        let left = deadline.checked_duration_since(Instant::now()).expect("no event before end of input");
        got = rx.recv_timeout(left).expect("no event before end of input");
    }
    assert!(got.contains(r#""text":"C""#), "{got}");
    w.write_all(&wav[half..]).unwrap();
    drop(w);
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success());
    let _ = reader.join();
    assert_eq!(stream_text(&String::from_utf8_lossy(&o.stderr)), "CQ CQ CQ DE W1AW W1AW K");
}

/// Endless input: 30 min of noise through `stream -` completes, and (on
/// Linux, where /proc shows it) the peak memory stays far below the size
/// of the input.
#[test]
fn stream_long_noise_bounded() {
    let secs = 30 * 60;
    let mut c = morse().args(["stream", "--raw", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let mut w = c.stdin.take().unwrap();
    let mut rng = 0x1234_5678_9abc_def0u64;
    let mut block = vec![0u8; 8000 * 2];
    for _ in 0..secs {
        for i in 0..block.len() / 2 {
            // roughly Gaussian: sum of four uniforms
            let mut v = 0i32;
            for _ in 0..4 {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                v += (rng >> 52) as i32 - 2048;
            }
            block[2 * i..2 * i + 2].copy_from_slice(&(v as i16).to_le_bytes());
        }
        w.write_all(&block).unwrap();
    }
    let hwm_kb = std::fs::read_to_string(format!("/proc/{}/status", c.id()))
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("VmHWM:")).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()));
    drop(w);
    let o = c.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    if let Some(kb) = hwm_kb {
        // input: 28.8 MB as s16, 57.6 MB as f32 samples
        assert!(kb < 40_000, "peak RSS {kb} kB");
    }
}

// ---------------------------------------------------------------- pipes, errors

fn closed_reader_after(cmd: &[&str], n: usize) -> std::process::Output {
    let mut c = spawn(cmd, Stdio::null());
    let mut out = c.stdout.take().unwrap();
    let mut buf = vec![0u8; n];
    out.read_exact(&mut buf).unwrap();
    drop(out); // `| head -c n`
    c.wait_with_output().unwrap()
}

#[test]
fn encode_into_head_exits_quietly() {
    for args in [&["encode", "CQ CQ CQ DE W1AW W1AW W1AW K"][..], &["encode", "--video", "CQ CQ CQ DE W1AW K"], &["encode", "--raw", "--format", "f32le", "CQ CQ CQ"]] {
        let o = closed_reader_after(args, 100);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{args:?}: status {:?}, stderr: {err}", o.status);
        assert!(err.is_empty(), "{args:?}: {err}");
    }
}

#[test]
fn stream_into_head_exits_quietly() {
    let wav = encoded(&["CQ CQ CQ DE W1AW W1AW K"]);
    let mut c = spawn(&["stream", "-"], Stdio::piped());
    let mut w = c.stdin.take().unwrap();
    let t = std::thread::spawn(move || {
        let _ = w.write_all(&wav);
    });
    let mut out = BufReader::new(c.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    drop(out);
    let o = c.wait_with_output().unwrap();
    t.join().unwrap();
    assert!(o.status.success(), "status {:?}, stderr: {}", o.status, String::from_utf8_lossy(&o.stderr));
}

fn fails_with(args: &[&str], input: &[u8], msg: &str) {
    let o = feed(args, input);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(1), "{args:?}: {err}");
    assert!(err.contains(msg), "{args:?}: {err}");
}

#[test]
fn bad_input_is_a_clear_error() {
    fails_with(&["decode", "-"], b"hello, this is not audio", "not WAV (RIFF) or Y4M");
    fails_with(&["stream", "-"], b"hello, this is not audio", "add --raw");
    fails_with(&["decode", "-"], b"", "no input");
    fails_with(&["decode", "-"], b"RIFF\xff\xff\xff\xffWAVE", "no data chunk");
    fails_with(&["stream", "-"], b"RIFF\x00\x00\x00\x00AVI LIST", "not a RIFF/WAVE");
    let mut odd = b"RIFF\xff\xff\xff\xffWAVEfmt \x10\x00\x00\x00".to_vec();
    odd.extend_from_slice(&[0x55, 0, 1, 0, 0x40, 0x1f, 0, 0, 0, 0, 0, 0, 2, 0, 16, 0]); // MP3 tag
    fails_with(&["decode", "-"], &odd, "unsupported WAV sample format");
    fails_with(&["decode", "-"], b"YUV4MPEG2 W0 H0 F30:1\n", "missing or zero W/H");
    fails_with(&["stream", "-"], b"YUV4MPEG2 W16 H16 F30:1 Cmono\nFRAME\nshort", "truncated frame");
    fails_with(&["decode", "--raw", "--rate", "100", "-"], b"\0\0", "--rate");
    // raw options without --raw are a usage error (status 2), not ignored
    let o = feed(&["decode", "--rate", "16000", "-"], &encoded(&["CQ"]));
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--raw"));
}

#[test]
fn medium_mismatch_is_an_error() {
    let wav = encoded(&["CQ"]);
    fails_with(&["decode", "--medium", "light", "-"], &wav, "needs video");
    fails_with(&["stream", "--medium", "taps", "-"], &wav, "decoded in batch");
    let y4m = encoded(&["--video", "CQ"]);
    fails_with(&["decode", "--medium", "tone", "-"], &y4m, "Y4M video");
    fails_with(&["decode", "--freq", "700", "-"], &y4m, "read audio");
}

#[test]
fn encode_rejects_bad_options() {
    for (args, msg) in [
        (&["encode", "--size", "15x9", "--video", "E"][..], "16..=4096"),
        (&["encode", "--size", "161x120", "--video", "E"], "even sides"),
        (&["encode", "--table", "klingon", "E"], "unknown table"),
        (&["encode", "--freq", "5000", "E"], "freq_hz"),
        (&["encode", "--video", "--snr", "10", "E"], "audio"),
        (&["encode", "   "], "nothing to encode"),
    ] {
        let o = morse().args(args).stdout(Stdio::piped()).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {err}");
        assert!(err.contains(msg), "{args:?}: {err}");
        assert!(o.stdout.is_empty(), "{args:?} wrote output");
    }
}

// ---------------------------------------------------------------- ffmpeg

fn ffmpeg() -> Option<std::path::PathBuf> {
    let ok = |p: &std::path::Path| Command::new(p).arg("-version").output().is_ok_and(|o| o.status.success());
    ["ffmpeg", "/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/usr/bin/ffmpeg"].iter().map(std::path::PathBuf::from).find(|p| ok(p))
}

/// Through ffmpeg as a filter in the middle of the pipe (resampled stereo
/// WAV, raw s16le, an H.264 round trip). Skipped without ffmpeg.
#[test]
fn through_ffmpeg() {
    let Some(ff) = ffmpeg() else {
        eprintln!("ffmpeg not installed: skipped");
        return;
    };
    let via = |enc: &[&str], ff_args: &[&str], dec: &[&str]| -> String {
        let mut e = morse().args(enc).stdout(Stdio::piped()).spawn().unwrap();
        let mut f =
            Command::new(&ff).args(["-v", "error", "-nostdin", "-i", "-"]).args(ff_args).stdin(Stdio::from(e.stdout.take().unwrap())).stdout(Stdio::piped()).spawn().unwrap();
        let d = spawn(dec, Stdio::from(f.stdout.take().unwrap())).wait_with_output().unwrap();
        assert!(e.wait().unwrap().success() && f.wait().unwrap().success());
        assert!(d.status.success(), "{}", String::from_utf8_lossy(&d.stderr));
        String::from_utf8_lossy(&d.stdout).trim().to_string()
    };
    assert_eq!(via(&["encode", TEXT], &["-ar", "44100", "-ac", "2", "-f", "wav", "-"], &["decode", "-"]), TEXT);
    assert_eq!(via(&["encode", TEXT], &["-ar", "22050", "-f", "s16le", "-"], &["decode", "--raw", "--rate", "22050", "-"]), TEXT);
    assert_eq!(via(&["encode", "--video", "CQ"], &["-pix_fmt", "gray", "-f", "yuv4mpegpipe", "-"], &["decode", "-"]), "CQ");
}
