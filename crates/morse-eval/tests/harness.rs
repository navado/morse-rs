use morse_eval::{report, run, Decoder, OracleDecoder};
use morse_synth::{expand_matrix, generate, Matrix};

fn dataset() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let m: Matrix = serde_json::from_str(r#"{"seed":1,"words_per_case":[2,3],"wpm":[12,20],"snr_db":[null,6],"jitter":[0.0],"lead_s":0.2}"#).unwrap();
    for c in expand_matrix(&m, "cq cq de test k the quick brown fox").unwrap() {
        generate(&c, dir.path()).unwrap();
    }
    dir
}

struct Silent;
impl Decoder for Silent {
    fn name(&self) -> &str {
        "silent"
    }
    fn decode_file(&self, _: &std::path::Path) -> anyhow::Result<String> {
        Ok(String::new())
    }
}

#[test]
fn oracle_scores_zero() {
    let d = dataset();
    let r = run(d.path(), &OracleDecoder).unwrap();
    assert_eq!(r.len(), 4);
    assert!(r.iter().all(|c| c.cer == 0.0 && c.error.is_none()));
    assert!(r.iter().all(|c| c.rtf >= 0.0 && c.signal_s > 0.0));
    let rep = report("oracle", &r);
    let wpm_rows: Vec<_> = rep.groups.iter().filter(|g| g.key == "wpm").collect();
    assert_eq!(wpm_rows.len(), 2);
    assert_eq!(rep.overall.count, 4);
    let md = rep.to_markdown();
    assert!(md.contains("| wpm | 12 |"), "{md}");
}

#[test]
fn silent_decoder_scores_one() {
    let d = dataset();
    let r = run(d.path(), &Silent).unwrap();
    assert!(r.iter().all(|c| c.cer == 1.0));
    assert_eq!(report("silent", &r).overall.mean_cer, 1.0);
}
