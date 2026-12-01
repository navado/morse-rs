//! Compiles the C example and the latency probe against `include/morse.h`
//! and the freshly built `libmorse`, then runs them on synthetic audio.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use morse_bind::fixtures::{write_all, Fixture};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Directory holding the cdylib built for this test run: target/<profile>/deps
/// or target/<profile>. The test binary sits in target/<profile>/deps, or,
/// with cargo's newer build-dir layout, in
/// target/<profile>/build/<pkg>/<hash>/out, so walk up from it.
fn lib_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let names = ["libmorse.dylib", "libmorse.so"];
    exe.ancestors()
        .skip(1)
        .flat_map(|d| [d.to_path_buf(), d.join("deps")])
        .find(|d| names.iter().any(|n| d.join(n).exists()))
        .unwrap_or_else(|| panic!("libmorse not built near {}", exe.display()))
}

fn tmp() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("morse-ffi");
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cc_available() -> bool {
    Command::new("cc").arg("--version").output().is_ok_and(|o| o.status.success())
}

fn compile(src: &Path, out: &Path) {
    let lib = lib_dir();
    let st = Command::new("cc")
        .args(["-std=c99", "-Wall", "-Wextra", "-Werror", "-O1", "-I"])
        .arg(crate_dir().join("include"))
        .arg(src)
        .arg("-L")
        .arg(&lib)
        .arg("-lmorse")
        .arg(format!("-Wl,-rpath,{}", lib.display()))
        .arg("-o")
        .arg(out)
        .status()
        .unwrap();
    assert!(st.success(), "cc failed for {}", src.display());
}

fn fixtures() -> &'static [Fixture] {
    static FX: OnceLock<Vec<Fixture>> = OnceLock::new();
    FX.get_or_init(|| write_all(&tmp().join("fixtures")).unwrap())
}

#[test]
fn c_example_decodes_wav_and_stream() {
    if !cc_available() {
        eprintln!("cc not found: skipped");
        return;
    }
    let exe = tmp().join("decode");
    compile(&crate_dir().join("examples/decode.c"), &exe);
    let f = &fixtures()[0];
    let o = Command::new(&exe).arg(&f.wav_path).arg(r#"{"beam":16}"#).arg(&f.f32_path).arg(f.sr.to_string()).output().unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{s}\n{}", String::from_utf8_lossy(&o.stderr));
    assert!(s.contains(r#""text":"PARIS CQ DE W1ABC K""#), "{s}");
    assert!(s.contains("stream text: PARIS CQ DE W1ABC K"), "{s}");
    assert!(s.contains(r#""kind":"final""#), "{s}");
    // errors come back through morse_last_error
    let o = Command::new(&exe).arg(&f.wav_path).arg(r#"{"bogus":1}"#).output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("unknown config key `bogus`"));
}

#[test]
fn c_session_snapshot_resume_priors() {
    if !cc_available() {
        eprintln!("cc not found: skipped");
        return;
    }
    let exe = tmp().join("session");
    compile(&crate_dir().join("tests/session.c"), &exe);
    let f = &fixtures()[0];
    let o = Command::new(&exe).arg(&f.f32_path).arg(f.sr.to_string()).output().unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{s}\n{}", String::from_utf8_lossy(&o.stderr));
    let line = |k: &str| s.lines().find_map(|l| l.strip_prefix(&format!("{k}\t"))).unwrap_or_else(|| panic!("no {k} line in {s}")).to_string();
    for k in ["cold", "resumed", "manual"] {
        assert_eq!(line(k), f.text, "{k}");
    }
    let snap = line("snapshot");
    assert!(snap.starts_with(r#"{"version":1,"#), "{snap}");
    assert!(snap.contains(r#""carrier_hz":"#) && snap.contains(r#""wpm":"#), "{snap}");
    assert!(line("batch").contains(&format!("\"text\":\"{}\"", f.text)));
    assert!(line("error").contains("newer"));
}

#[test]
fn c_stream_latency_within_200ms() {
    if !cc_available() {
        eprintln!("cc not found: skipped");
        return;
    }
    let exe = tmp().join("latency");
    compile(&crate_dir().join("tests/latency.c"), &exe);
    for f in fixtures() {
        let o = Command::new(&exe).arg(&f.f32_path).arg(f.sr.to_string()).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let mut first = vec![f64::NAN; f.gap_ends.len()];
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let (t, text) = line.split_once('\t').unwrap_or((line, ""));
            f.observe(text, t.parse().unwrap(), &mut first);
        }
        let (warm, cold) = f.check_latency(&first).unwrap();
        println!("C {}: warm max {:.0} ms, cold max {:.0} ms", f.name, warm * 1e3, cold * 1e3);
    }
}
