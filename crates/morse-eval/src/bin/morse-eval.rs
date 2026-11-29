use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Parser;
use morse_eval::{report, run, Decoder, OracleDecoder};

/// Score a decoder on a generated dataset.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Dataset directory produced by morse-synth.
    #[arg(long)]
    data: PathBuf,
    /// Decoder to run. Available: oracle.
    #[arg(long, default_value = "oracle")]
    decoder: String,
    /// Markdown report path; a .json with per-case results is written next to it.
    #[arg(long)]
    out: PathBuf,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let dec: Box<dyn Decoder> = match a.decoder.as_str() {
        "oracle" => Box::new(OracleDecoder),
        other => bail!("unknown decoder {other:?}; available: oracle"),
    };
    let results = run(&a.data, dec.as_ref())?;
    let rep = report(dec.name(), &results);
    std::fs::write(&a.out, rep.to_markdown())?;
    std::fs::write(a.out.with_extension("json"), serde_json::to_string_pretty(&serde_json::json!({ "report": rep, "cases": results }))?)?;
    println!("{} cases, mean CER {:.2}% -> {}", rep.overall.count, rep.overall.mean_cer * 100.0, a.out.display());
    Ok(())
}
