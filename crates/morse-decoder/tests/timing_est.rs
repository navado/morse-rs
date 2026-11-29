mod common;
use common::spans;
use morse_core::{encode, EncodeOpts, TimingParams};
use morse_decoder::{classify, estimate, KeyEvent};

fn events(text: &str, p: TimingParams) -> Vec<KeyEvent> {
    let mut ev = vec![KeyEvent { on: false, start_s: 0.0, dur_s: 0.5 }];
    for s in spans(text, p) {
        ev.push(KeyEvent { on: s.on, start_s: s.start_s + 0.5, dur_s: s.dur_s });
    }
    let end = ev.last().map(|e| e.start_s + e.dur_s).unwrap();
    ev.push(KeyEvent { on: false, start_s: end, dur_s: 0.5 });
    ev
}

fn check(text: &str, p: TimingParams, tol: f32) {
    let ev = events(text, p);
    let est = estimate(&ev).expect("estimate");
    assert!((est.wpm / p.wpm - 1.0).abs() < tol, "{text} @ {}: got {}", p.wpm, est.wpm);
    assert_eq!(classify(&ev, &est), encode(text, EncodeOpts::default()).unwrap(), "{text} @ {}", p.wpm);
}

#[test]
fn paris_all_speeds() {
    for wpm in [5.0, 12.0, 20.0, 35.0, 60.0] {
        check("PARIS PARIS", TimingParams { wpm, ..Default::default() }, 0.05);
    }
}

#[test]
fn only_dits_or_only_dahs() {
    check("EEEE EEEE", TimingParams { wpm: 20.0, ..Default::default() }, 0.10);
    check("TTTT TTTT", TimingParams { wpm: 20.0, ..Default::default() }, 0.10);
    check("MOM TOM", TimingParams { wpm: 25.0, ..Default::default() }, 0.10);
}

#[test]
fn farnsworth() {
    check("PARIS PARIS CQ", TimingParams { wpm: 18.0, farnsworth_wpm: Some(10.0), ..Default::default() }, 0.05);
}

#[test]
fn moderate_jitter() {
    check("CQ CQ DE W1ABC W1ABC K", TimingParams { wpm: 22.0, jitter: 0.1, seed: 3, ..Default::default() }, 0.10);
}

#[test]
fn no_marks_is_none() {
    assert!(estimate(&[KeyEvent { on: false, start_s: 0.0, dur_s: 1.0 }]).is_none());
}

/// Contest pattern: tight word gaps (5 units) and long pauses between
/// transmissions, as measured on real WebSDR recordings.
#[test]
fn word_gaps_with_long_pauses_between_overs() {
    let p = TimingParams { wpm: 32.0, ..Default::default() };
    let u = 1.2 / 32.0;
    let mut ev = vec![KeyEvent { on: false, start_s: 0.0, dur_s: 0.5 }];
    let mut t = 0.5;
    let mut want = vec![];
    for over in 0..6 {
        if over > 0 {
            // listening pause of 25-60 units between overs
            let pause = (25.0 + 7.0 * over as f64) * u;
            ev.push(KeyEvent { on: false, start_s: t, dur_s: pause });
            t += pause;
            want.push(morse_core::Element::Gap7);
        }
        let el = encode("TEST LZ9W", EncodeOpts::default()).unwrap();
        for s in spans("TEST LZ9W", p) {
            // shorten word gaps to 5 units (contest keyer spacing)
            let d = if !s.on && s.dur_s > 6.0 * u { 5.0 * u } else { s.dur_s };
            ev.push(KeyEvent { on: s.on, start_s: t, dur_s: d });
            t += d;
        }
        want.extend(el);
    }
    ev.push(KeyEvent { on: false, start_s: t, dur_s: 0.5 });
    let est = estimate(&ev).unwrap();
    assert!(est.word_split_s / u > 3.5 && est.word_split_s / u < 5.0, "word split {:.2} u", est.word_split_s / u);
    assert_eq!(classify(&ev, &est), want);
}
