//! M2 acceptance: CER < 1 % on clean / >= 12 dB audio without jitter, 5-60 WPM.
use morse_decoder::{decode_file, DecoderConfig};
use morse_synth::{expand_matrix, generate, Matrix};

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

#[test]
fn m2_acceptance_clean_and_12db() {
    let m: Matrix = serde_json::from_str(
        r#"{"seed": 77, "words_per_case": [5, 10], "repeats": 2,
            "wpm": [5, 12, 20, 30, 45, 60], "snr_db": [null, 30, 12], "jitter": [0.0], "lead_s": 0.5}"#,
    )
    .unwrap();
    let corpus = include_str!("../../../datasets/corpus/en.txt");
    let dir = tempfile::tempdir().unwrap();
    let cases = expand_matrix(&m, corpus).unwrap();
    let mut total = 0.0;
    for c in &cases {
        let t = generate(c, dir.path()).unwrap();
        let r = decode_file(&dir.path().join(&t.media[0]), &DecoderConfig::default()).unwrap();
        let e = cer(&t.text, &r.text);
        assert!(e < 0.05, "{}: {e:.3} | {} | {}", c.id, t.text, r.text);
        total += e;
    }
    let mean = total / cases.len() as f64;
    assert!(mean < 0.01, "mean CER {mean:.4} over {} cases", cases.len());
}
