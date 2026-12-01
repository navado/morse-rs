use morse_decoder::{detect, merge_glitches, Envelope, KeyEvent};

fn square(runs: &[(bool, usize)]) -> Envelope {
    let mut v = Vec::new();
    for &(on, n) in runs {
        v.extend(std::iter::repeat_n(if on { 1.0 } else { 0.02 }, n));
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

/// The straightforward quadratic version `merge_glitches` replaced.
fn merge_glitches_reference(events: &[KeyEvent], min_s: f64) -> Vec<KeyEvent> {
    let mut ev = events.to_vec();
    while let Some((i, _)) = ev.iter().enumerate().filter(|(_, e)| e.dur_s < min_s).min_by(|a, b| a.1.dur_s.total_cmp(&b.1.dur_s)) {
        if ev.len() == 1 {
            break;
        }
        if i == 0 || i == ev.len() - 1 {
            let j = if i == 0 { 1 } else { i - 1 };
            let (a, b) = (i.min(j), i.max(j));
            let merged = KeyEvent { on: ev[j].on, start_s: ev[a].start_s, dur_s: ev[a].dur_s + ev[b].dur_s };
            ev.splice(a..=b, [merged]);
        } else {
            let merged = KeyEvent { on: ev[i - 1].on, start_s: ev[i - 1].start_s, dur_s: ev[i - 1].dur_s + ev[i].dur_s + ev[i + 1].dur_s };
            ev.splice(i - 1..=i + 1, [merged]);
        }
    }
    ev
}

#[test]
fn glitch_merging_matches_the_reference_on_random_runs() {
    let mut x = 12345u64;
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..300 {
        let n = 1 + (rnd() % 60) as usize;
        let mut t = 0.0;
        let mut on = rnd() % 2 == 0;
        let ev: Vec<KeyEvent> = (0..n)
            .map(|_| {
                // millisecond grid, so equal durations (ties) are common
                let d = (1 + rnd() % 40) as f64 / 1000.0;
                let e = KeyEvent { on, start_s: t, dur_s: d };
                t += d;
                on = !on;
                e
            })
            .collect();
        let min_s = (1 + rnd() % 20) as f64 / 1000.0;
        let (a, b) = (merge_glitches(&ev, min_s), merge_glitches_reference(&ev, min_s));
        assert_eq!(a.len(), b.len(), "{ev:?} {min_s}");
        for (p, q) in a.iter().zip(&b) {
            assert_eq!(p.on, q.on);
            assert!((p.start_s - q.start_s).abs() < 1e-9 && (p.dur_s - q.dur_s).abs() < 1e-9, "{a:?} vs {b:?}");
        }
    }
}
