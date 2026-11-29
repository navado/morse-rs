use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use morse_synth::{expand_matrix, generate, Matrix};

/// Generate a synthetic Morse dataset (WAV/Y4M + truth JSON) from a condition matrix.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Matrix JSON file.
    #[arg(long)]
    matrix: PathBuf,
    /// Output directory (created if missing).
    #[arg(long)]
    out: PathBuf,
    /// Generate only the first N cases.
    #[arg(long)]
    limit: Option<usize>,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let m: Matrix = serde_json::from_str(&std::fs::read_to_string(&a.matrix).with_context(|| format!("read {}", a.matrix.display()))?)
        .context("parse matrix")?;
    let corpus_path = m.corpus.as_ref().context("matrix needs a \"corpus\" path")?;
    let corpus_path = a.matrix.parent().unwrap_or(std::path::Path::new(".")).join(corpus_path);
    let corpus = std::fs::read_to_string(&corpus_path).with_context(|| format!("read corpus {}", corpus_path.display()))?;
    let mut cases = expand_matrix(&m, &corpus)?;
    if let Some(n) = a.limit {
        cases.truncate(n);
    }
    std::fs::create_dir_all(&a.out)?;
    let mut ids = Vec::new();
    let mut audio_s = 0.0;
    for c in &cases {
        let t = generate(c, &a.out).with_context(|| format!("case {}", c.id))?;
        audio_s += t.duration_s;
        ids.push(t.id);
    }
    std::fs::write(a.out.join("manifest.json"), serde_json::to_string_pretty(&serde_json::json!({ "matrix": m.name, "cases": ids }))?)?;
    println!("{} cases, {:.1} min of signal -> {}", cases.len(), audio_s / 60.0, a.out.display());
    Ok(())
}
