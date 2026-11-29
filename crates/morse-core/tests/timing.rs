use morse_core::{dit_s, encode, timeline, CoreError, EncodeOpts, KeySpan, TimingParams};

fn spans(text: &str, p: &TimingParams) -> Result<Vec<KeySpan>, CoreError> {
    timeline(&encode(text, EncodeOpts::default()).unwrap(), p)
}
fn total(s: &[KeySpan]) -> f64 {
    s.iter().map(|x| x.dur_s).sum()
}

#[test]
fn dit_length() {
    assert!((dit_s(20.0) - 0.06).abs() < 1e-12);
    assert!((dit_s(5.0) - 0.24).abs() < 1e-12);
}

#[test]
fn paris_is_fifty_units() {
    let s = spans("PARIS ", &TimingParams::default()).unwrap();
    assert!((total(&s) - 3.0).abs() < 1e-9, "{}", total(&s));
}

#[test]
fn farnsworth_stretches_gaps_only() {
    let p = TimingParams { wpm: 18.0, farnsworth_wpm: Some(10.0), ..Default::default() };
    let s = spans("PARIS ", &p).unwrap();
    assert!((total(&s) - 6.0).abs() < 1e-9, "{}", total(&s));
    let first_mark = s.iter().find(|x| x.on).unwrap();
    assert!((first_mark.dur_s - dit_s(18.0)).abs() < 1e-12);
}

#[test]
fn invalid_timing_rejected() {
    let p = TimingParams { wpm: 20.0, farnsworth_wpm: Some(25.0), ..Default::default() };
    assert!(matches!(spans("E", &p), Err(CoreError::InvalidTiming(_))));
    for wpm in [4.0, 61.0, f32::NAN] {
        let p = TimingParams { wpm, ..Default::default() };
        assert!(matches!(spans("E", &p), Err(CoreError::InvalidTiming(_))), "{wpm}");
    }
    let p = TimingParams { dah_ratio: 1.5, ..Default::default() };
    assert!(matches!(spans("E", &p), Err(CoreError::InvalidTiming(_))));
    let p = TimingParams { jitter: 0.5, ..Default::default() };
    assert!(matches!(spans("E", &p), Err(CoreError::InvalidTiming(_))));
}

#[test]
fn jitter_is_seeded() {
    let p = TimingParams { jitter: 0.2, seed: 7, ..Default::default() };
    let a = spans("CQ CQ DE K", &p).unwrap();
    let b = spans("CQ CQ DE K", &p).unwrap();
    assert_eq!(a, b);
    let c = spans("CQ CQ DE K", &TimingParams { seed: 8, ..p }).unwrap();
    assert_ne!(a, c);
}

#[test]
fn spans_contiguous_and_positive() {
    let p = TimingParams { jitter: 0.35, seed: 1, wpm: 60.0, ..Default::default() };
    let s = spans("THE QUICK BROWN FOX 0123", &p).unwrap();
    let mut t = 0.0;
    for x in &s {
        assert!(x.dur_s > 0.0);
        assert!((x.start_s - t).abs() < 1e-9);
        t += x.dur_s;
    }
    assert!(s[0].on);
}

#[test]
fn dah_ratio_applies() {
    let p = TimingParams { dah_ratio: 4.0, ..Default::default() };
    let s = spans("T", &p).unwrap();
    assert_eq!(s.len(), 1);
    assert!((s[0].dur_s - 4.0 * 0.06).abs() < 1e-12);
}
