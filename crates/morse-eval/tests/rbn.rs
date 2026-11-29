use morse_eval::{call_tokens, load_rbn, spots_in, ClipWindow};

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rbn.csv")
}

#[test]
fn parses_cw_spots_only() {
    let s = load_rbn(&fixture()).unwrap();
    assert_eq!(s.len(), 4);
    assert_eq!(s[0].dx, "YT7X");
    assert!((s[0].freq_khz - 7012.0).abs() < 1e-9);
    assert_eq!(s[0].wpm, Some(34.0));
    assert_eq!(s[0].minute_utc, "2026-11-29 22:33");
}

#[test]
fn matches_passband_and_time() {
    let s = load_rbn(&fixture()).unwrap();
    // USB dial 7010, filter 0.3-3.0 kHz, clip 22:33:34 for 60 s, +-5 min
    let w = ClipWindow { lo_khz: 7010.3, hi_khz: 7013.0, start_utc: "2026-11-29T22:33:34Z".into(), seconds: 60.0, slack_min: 5 };
    let calls: Vec<&str> = spots_in(&s, &w).iter().map(|s| s.dx.as_str()).collect();
    assert_eq!(calls, ["YT7X"]); // J38W too early, OE1EMS outside passband, PA3ABC other band
}

#[test]
fn call_shaped_tokens() {
    assert_eq!(call_tokens("CQ TEST YT7X YT7X 5NN 14 TU DL1ABC/P EE 9A5W"), ["YT7X", "DL1ABC/P", "9A5W"]);
}
