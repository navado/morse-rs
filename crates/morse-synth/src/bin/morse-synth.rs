use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use morse_core::TimingParams;
use morse_synth::{case_spans, expand_matrix, generate, render_audio, write_wav, CaseSpec, ChannelParams, Matrix, ToneParams};

/// Generate a synthetic Morse dataset (WAV/Y4M + truth JSON) from a
/// condition matrix, or one WAV from `--text`.
///
/// morse-synth --matrix datasets/m1-matrix.json --out out/m1
/// morse-synth --text "ПРИВЕТ МИР" --table cyrillic-ru --wav ru.wav [--wpm 20] [--snr 12]
/// morse-synth --text "<DO> カナ <SN>" --table wabun --wav ja.wav
/// morse-synth --text "AMERICAN MORSE" --table american --wav am.wav
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Matrix JSON file (its optional "table" sets the code table).
    #[arg(long, required_unless_present = "text")]
    matrix: Option<PathBuf>,
    /// Output directory (created if missing).
    #[arg(long, required_unless_present = "text")]
    out: Option<PathBuf>,
    /// Generate only the first N cases.
    #[arg(long)]
    limit: Option<usize>,
    /// One text to render instead of a matrix.
    #[arg(long)]
    text: Option<String>,
    /// Code table of `--text` (see morse_core::TABLES; `american` uses
    /// American Morse timing).
    #[arg(long)]
    table: Option<String>,
    /// WAV file for `--text`.
    #[arg(long, requires = "text")]
    wav: Option<PathBuf>,
    #[arg(long, default_value_t = 20.0)]
    wpm: f32,
    /// SNR in dB (default: no noise).
    #[arg(long)]
    snr: Option<f32>,
    #[arg(long, default_value_t = 0.0)]
    jitter: f32,
    #[arg(long, default_value_t = 1)]
    seed: u64,
}

fn main() -> Result<()> {
    let a = Args::parse();
    if let Some(text) = &a.text {
        let wav = a.wav.clone().context("--text needs --wav")?;
        let case = CaseSpec {
            id: "text".into(),
            tags: vec![],
            text: text.clone(),
            timing: TimingParams { wpm: a.wpm, jitter: a.jitter, seed: a.seed, ..Default::default() },
            tone: ToneParams::default(),
            channel: ChannelParams { snr_db: a.snr, seed: a.seed ^ 0x9e37_79b9, ..Default::default() },
            video: None,
            sr: 8000,
            lead_s: 0.5,
            taps: None,
            table: a.table.clone(),
        };
        let spans = case_spans(&case)?;
        let x = render_audio(&spans, &case.tone, &case.channel, case.sr, case.lead_s)?;
        write_wav(&wav, &x, case.sr)?;
        println!("{:.1} s -> {}", x.len() as f64 / case.sr as f64, wav.display());
        return Ok(());
    }
    let matrix = a.matrix.as_ref().context("--matrix")?;
    let out = a.out.as_ref().context("--out")?;
    let m: Matrix = serde_json::from_str(&std::fs::read_to_string(matrix).with_context(|| format!("read {}", matrix.display()))?)
        .context("parse matrix")?;
    let corpus_path = m.corpus.as_ref().context("matrix needs a \"corpus\" path")?;
    let corpus_path = matrix.parent().unwrap_or(std::path::Path::new(".")).join(corpus_path);
    let corpus = std::fs::read_to_string(&corpus_path).with_context(|| format!("read corpus {}", corpus_path.display()))?;
    let mut cases = expand_matrix(&m, &corpus)?;
    if let Some(n) = a.limit {
        cases.truncate(n);
    }
    std::fs::create_dir_all(out)?;
    let mut ids = Vec::new();
    let mut audio_s = 0.0;
    for c in &cases {
        let t = generate(c, out).with_context(|| format!("case {}", c.id))?;
        audio_s += t.duration_s;
        ids.push(t.id);
    }
    std::fs::write(out.join("manifest.json"), serde_json::to_string_pretty(&serde_json::json!({ "matrix": m.name, "cases": ids }))?)?;
    println!("{} cases, {:.1} min of signal -> {}", cases.len(), audio_s / 60.0, out.display());
    Ok(())
}
