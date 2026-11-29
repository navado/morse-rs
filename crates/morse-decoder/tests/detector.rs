use morse_decoder::{detect, merge_glitches, Envelope, KeyEvent};

fn square(runs: &[(bool, usize)]) -> Envelope {
    let mut v = Vec::new();
    for &(on, n) in runs {
        v.extend(std::iter::repeat(if on { 1.0 } else { 0.02 }).take(n));
    }
    Envelope { rate_hz: 1000.0, values: v }
}

fn shape(ev: &[KeyEvent]) -> Vec<(bool, i64)> {
    ev.iter().map(|e| (e.on, (e.dur_s * 1000.0).round() as i64)).collect()
}

#[test]
fn exact_runs() {
    let env = square(&[(false, 100), (true, 60), (false, 60), (true, 180), (false, 100)]);
    assert_eq!(shape(&detect(&env)), vec![(false, 100), (true, 60), (false, 60), (true, 180), (false, 100)]);
}

#[test]
fn marks_at_edges_kept() {
    let env = square(&[(true, 50), (false, 300), (true, 70)]);
    assert_eq!(shape(&detect(&env)), vec![(true, 50), (false, 300), (true, 70)]);
}

#[test]
fn flat_input_has_no_marks() {
    let env = Envelope { rate_hz: 1000.0, values: vec![0.3; 500] };
    assert!(detect(&env).iter().all(|e| !e.on));
    assert!(detect(&Envelope { rate_hz: 1000.0, values: vec![] }).is_empty());
}

#[test]
fn glitches_merged() {
    let env = square(&[(false, 100), (true, 60), (false, 3), (true, 60), (false, 100), (true, 2), (false, 100)]);
    let ev = merge_glitches(&detect(&env), 0.01);
    assert_eq!(shape(&ev), vec![(false, 100), (true, 123), (false, 202)]);
    let t: f64 = ev.iter().map(|e| e.dur_s).sum();
    assert!((t - 0.425).abs() < 1e-9);
}
