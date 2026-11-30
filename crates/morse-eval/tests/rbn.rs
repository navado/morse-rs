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

#[test]
fn unreadable_tokens_are_counted_not_dropped() {
    use morse_eval::unreadable_call_tokens;
    assert_eq!(unreadable_call_tokens("CQ *1IK LZ1IK YT*X E* ** 5NN T* ABCDEF*"), ["*1IK", "YT*X"]);
    assert!(call_tokens("*1IK").is_empty());
}

#[test]
fn chance_rate_counts_single_substitutions_spotted_that_day() {
    use morse_eval::chance_match_rate;
    // every substitution of the last letter of AB1C gives AB1x; the day has
    // all 25 of them, the other positions nothing: 1/4 of positions match
    let day_owned: Vec<String> = (b'A'..=b'Z').map(|c| format!("AB1{}", c as char)).collect();
    let day: std::collections::HashSet<&str> = day_owned.iter().map(String::as_str).collect();
    let r = chance_match_rate(&["AB1C".to_string()], &day, 4000, 1);
    assert!((r - 0.25).abs() < 0.03, "{r}");
    assert_eq!(chance_match_rate(&[], &day, 10, 1), 0.0);
}
