use morse_synth::{expand_matrix, generate, Matrix, Truth};

const CORPUS: &str = "the quick brown fox jumps over the lazy dog. pack my box with five dozen liquor jugs! cq cq de test k";

fn small() -> Matrix {
    serde_json::from_str(
        r#"{
        "name": "t", "seed": 5, "words_per_case": [2, 4],
        "wpm": [12, 20], "snr_db": [null, 10], "jitter": [0.0],
        "video_fps": [30], "lead_s": 0.3
    }"#,
    )
    .unwrap()
}

#[test]
fn matrix_expands_cartesian_product() {
    let cases = expand_matrix(&small(), CORPUS).unwrap();
    let audio: Vec<_> = cases.iter().filter(|c| c.video.is_none()).collect();
    assert_eq!(audio.len(), 4);
    assert_eq!(cases.len() - audio.len(), 2); // video: 2 wpm x 1 fps
    assert!(audio.iter().any(|c| c.tags.contains(&"wpm=20".to_string()) && c.tags.contains(&"snr=10".to_string())));
    assert!(audio.iter().any(|c| c.tags.contains(&"snr=clean".to_string())));
    let ids: std::collections::HashSet<_> = cases.iter().map(|c| &c.id).collect();
    assert_eq!(ids.len(), cases.len(), "ids unique");
    for c in &cases {
        let n = c.text.split_whitespace().count();
        assert!((2..=4).contains(&n), "{}", c.text);
        assert_eq!(c.text, c.text.to_uppercase());
    }
    assert_eq!(expand_matrix(&small(), CORPUS).unwrap(), cases, "deterministic");
}

#[test]
fn generate_writes_media_and_truth() {
    let dir = tempfile::tempdir().unwrap();
    let cases = expand_matrix(&small(), CORPUS).unwrap();
    for c in &cases {
        let t = generate(c, dir.path()).unwrap();
        for m in &t.media {
            assert!(dir.path().join(m).exists(), "{m}");
        }
        let back: Truth = serde_json::from_str(&std::fs::read_to_string(dir.path().join(format!("{}.truth.json", c.id))).unwrap()).unwrap();
        assert_eq!(back, t);
        assert!(t.duration_s > 0.0);
    }
    let v = cases.iter().find(|c| c.video.is_some() && c.tags.contains(&"wpm=20".to_string())).unwrap();
    let t = generate(v, dir.path()).unwrap();
    assert!(t.warnings.iter().any(|w| w.starts_with("frames_per_dit<2")), "{:?}", t.warnings);
}

#[test]
fn empty_corpus_is_error() {
    assert!(expand_matrix(&small(), "  é  ").is_err());
}
