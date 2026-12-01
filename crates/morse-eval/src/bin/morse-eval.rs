use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Parser;
use morse_eval::{
    report, run_filtered, Decoder, M2Decoder, MediumDecoder, OracleDecoder, StreamingDecoder,
};

/// Score a decoder on a generated dataset.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Dataset directory produced by morse-synth.
    #[arg(long)]
    data: PathBuf,
    /// Decoder to run. Available: oracle, m2 (WAV through the audio path,
    /// Y4M through the M6 video front end), m3-stream (WAV only).
    #[arg(long, default_value = "oracle")]
    decoder: String,
    /// Markdown report path; a .json with per-case results is written next to it.
    #[arg(long)]
    out: PathBuf,
    /// Only score cases carrying all of these tags, e.g. `--filter kind=audio`.
    #[arg(long)]
    filter: Vec<String>,
    /// m2 / m3-stream: read elements with fixed thresholds instead of the lattice.
    #[arg(long)]
    no_lattice: bool,
    /// Decoder settings as JSON over the defaults, e.g. `{"soft_auto": false}`.
    #[arg(long)]
    config: Option<String>,
    /// m2: keying medium (auto classifies tone or keyboard taps; tone or
    /// taps forces a front end).
    #[arg(long, default_value = "auto")]
    medium: morse_decoder::MediumMode,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let mut cfg: morse_decoder::DecoderConfig = match &a.config {
        Some(j) => serde_json::from_str(j)?,
        None => Default::default(),
    };
    cfg.lattice &= !a.no_lattice;
    let dec: Box<dyn Decoder> = match a.decoder.as_str() {
        "oracle" => Box::new(OracleDecoder),
        "m2" if a.medium == morse_decoder::MediumMode::Auto => Box::new(M2Decoder(cfg)),
        "m2" => Box::new(MediumDecoder(cfg, a.medium)),
        "m3-stream" => Box::new(StreamingDecoder(morse_decoder::StreamConfig {
            decoder: cfg,
            ..Default::default()
        })),
        other => bail!("unknown decoder {other:?}; available: oracle, m2, m3-stream"),
    };
    let results = run_filtered(&a.data, dec.as_ref(), &a.filter)?;
    let rep = report(dec.name(), &results);
    std::fs::write(&a.out, rep.to_markdown())?;
    std::fs::write(
        a.out.with_extension("json"),
        serde_json::to_string_pretty(&serde_json::json!({ "report": rep, "cases": results }))?,
    )?;
    println!(
        "{} cases, mean CER {:.2}% -> {}",
        rep.overall.count,
        rep.overall.mean_cer * 100.0,
        a.out.display()
    );
    Ok(())
}
