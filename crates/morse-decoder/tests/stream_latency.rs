mod common;
use common::render;
use morse_decoder::{StreamConfig, StreamDecoder};

/// Stream time at which each character's letter gap closes (3 units after
/// its last mark), from the truth spans (which start after a 0.5 s lead).
fn gap_ends(spans: &[morse_core::KeySpan], dit: f64) -> Vec<f64> {
    let mut out = vec![];
    for (i, s) in spans.iter().enumerate() {
        if !s.on {
            continue;
        }
        let next_off = spans.get(i + 1);
        let ends_char = next_off.is_none_or(|n| !n.on && n.dur_s > 2.0 * dit);
        if ends_char {
            out.push(0.5 + s.start_s + s.dur_s + 3.0 * dit);
        }
    }
    out
}

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f64 * p).round() as usize]
}

#[test]
fn partial_text_within_200ms_of_letter_gap() {
    let text = "PARIS CQ DE W1ABC K";
    let truth: Vec<char> = text.chars().filter(|c| *c != ' ').collect();
    let mut all = vec![];
    for wpm in [5.0f32, 20.0, 40.0] {
        for snr in [None, Some(12.0)] {
            let (mut pcm, spans) = render(text, wpm, 700.0, snr, 8000);
            let dit = 1.2 / wpm as f64;
            // the file must outlast the last letter gap
            pcm.samples.extend(std::iter::repeat_n(0.0, ((3.0 * dit + 0.3) * 8000.0) as usize));
            let ends = gap_ends(&spans, dit);
            assert_eq!(ends.len(), truth.len());
            let mut first_ok = vec![f64::NAN; truth.len()];
            let mut d = StreamDecoder::new(8000, StreamConfig::default());
            let chunk = 80; // 10 ms
            for (i, c) in pcm.samples.chunks(chunk).enumerate() {
                d.push(c);
                let _ = d.poll();
                let t = ((i + 1) * chunk) as f64 / 8000.0;
                let shown: Vec<char> = d.text().chars().filter(|c| *c != ' ').collect();
                for k in 0..truth.len() {
                    if first_ok[k].is_nan() && shown.len() > k && shown[..=k] == truth[..=k] {
                        first_ok[k] = t;
                    }
                }
            }
            let lat: Vec<f64> = first_ok.iter().zip(&ends).map(|(t, e)| t - e).collect();
            assert!(lat.iter().all(|l| l.is_finite()), "wpm={wpm} snr={snr:?} missing chars: {lat:?}");
            let warm: Vec<f64> = lat.iter().zip(&ends).filter(|(_, e)| **e >= 3.0).map(|(l, _)| *l).collect();
            let cold = lat.iter().zip(&ends).filter(|(_, e)| **e < 3.0).map(|(l, _)| *l).fold(f64::NEG_INFINITY, f64::max);
            let max = warm.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            println!("wpm={wpm} snr={snr:?} p50={:.3} p95={:.3} max={max:.3} cold_max={cold:.3} n={}", pct(&warm, 0.5), pct(&warm, 0.95), warm.len());
            assert!(max <= 0.2, "wpm={wpm} snr={snr:?} max latency {max:.3}: {lat:?}");
            assert!(cold <= 3.0, "wpm={wpm} snr={snr:?} cold-start latency {cold:.3}");
            all.extend(warm);
        }
    }
    println!("all: p50={:.3} p95={:.3} max={:.3}", pct(&all, 0.5), pct(&all, 0.95), pct(&all, 1.0));
}
