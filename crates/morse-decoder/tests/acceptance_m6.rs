//! M6 acceptance: the video front end on the M1 video cases within the
//! frame-rate limit (>= 2 frames per dit) and on a subset of the m6 matrix
//! (moving light, auto-exposure, mains flicker, rolling shutter, inverted
//! polarity, steady and blinking distractors, a small light).
//!
//! Achieved when written: 0.00 % CER on every case of both sets. The gates
//! leave margin: mean < 1 %, no case above 10 %.
use morse_core::{encode, timeline, EncodeOpts};
use morse_decoder::{decode_frames, DecoderConfig, VideoConfig};
use morse_synth::{expand_matrix, frames_per_dit, render_frames, CaseSpec, Matrix};

fn cer(r: &str, h: &str) -> f64 {
    let (r, h): (Vec<char>, Vec<char>) = (r.chars().collect(), h.chars().collect());
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for (i, a) in r.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, b) in h.iter().enumerate() {
            cur.push((prev[j] + (a != b) as usize).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len().max(1) as f64
}

const CORPUS: &str = include_str!("../../../datasets/corpus/en.txt");

fn run(cases: &[CaseSpec]) -> f64 {
    assert!(!cases.is_empty());
    let mut total = 0.0;
    for c in cases {
        let v = c.video.expect("video case");
        let spans = timeline(&encode(&c.text, EncodeOpts::default()).unwrap(), &c.timing).unwrap();
        let f = render_frames(&spans, &v, c.lead_s).unwrap();
        let r = decode_frames(f.iter().map(|x| x.as_slice()), v.width as usize, v.height as usize, v.fps, &DecoderConfig::default(), &VideoConfig::default());
        let e = cer(&c.text, &r.result.text);
        assert!(e < 0.10, "{}: CER {e:.3} | {} | {}", c.id, c.text, r.result.text);
        total += e;
    }
    total / cases.len() as f64
}

fn within_limit(c: &CaseSpec) -> bool {
    c.video.is_some_and(|v| frames_per_dit(v.fps, c.timing.wpm) >= 2.0)
}

#[test]
fn m6_acceptance_m1_video_within_frame_rate() {
    let m: Matrix = serde_json::from_str(include_str!("../../../datasets/m1-matrix.json")).unwrap();
    let cases: Vec<CaseSpec> = expand_matrix(&m, CORPUS).unwrap().into_iter().filter(within_limit).collect();
    assert_eq!(cases.len(), 7);
    let mean = run(&cases);
    assert!(mean < 0.01, "mean CER {mean:.4} over {} M1 video cases", cases.len());
}

#[test]
fn m6_acceptance_conditions_subset() {
    let mut m: Matrix = serde_json::from_str(include_str!("../../../datasets/m6-matrix.json")).unwrap();
    m.repeats = 1;
    m.wpm = vec![12.0, 18.0];
    m.words_per_case = (3, 5);
    let cases: Vec<CaseSpec> = expand_matrix(&m, CORPUS).unwrap().into_iter().filter(within_limit).collect();
    assert_eq!(cases.len(), 40);
    let mean = run(&cases);
    assert!(mean < 0.01, "mean CER {mean:.4} over {} m6 cases", cases.len());
}
