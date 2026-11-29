//! For each case in a dataset dir: CER-ish check vs truth text, misfit, peak.
//! `cargo run --example confidence -- DIR`
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).expect("dir"));
    let mut rows = vec![];
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "wav") {
            let truth: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p.with_extension("truth.json")).unwrap()).unwrap();
            let r = morse_decoder::decode_file(&p, &Default::default()).unwrap();
            let ok = r.text == truth["text"].as_str().unwrap();
            rows.push((r.timing_misfit.unwrap_or(f32::NAN), r.snr_db.unwrap_or(f32::NAN), ok, p.file_name().unwrap().to_string_lossy().to_string()));
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    for r in rows {
        println!("{:.3}\t{:.1}\t{}\t{}", r.0, r.1, if r.2 { "ok" } else { "--" }, r.3);
    }
}
