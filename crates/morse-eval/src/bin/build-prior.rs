//! Build the decoder's character prior.
//!
//! build-prior --english data/corpus/*.txt --out crates/morse-decoder/assets/prior-en-ham.bin
//!
//! English: plain text files (Project Gutenberg headers and footers are cut).
//! Ham traffic is generated (`hamtext`). The test corpus must not be passed.

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::Parser;
use morse_decoder::Prior;
use morse_eval::ham_corpus;

#[derive(Parser)]
struct Args {
    #[arg(long, num_args = 1..)]
    english: Vec<PathBuf>,
    #[arg(long)]
    out: PathBuf,
    /// Characters of generated ham traffic.
    #[arg(long, default_value_t = 1_500_000)]
    ham_chars: usize,
    /// Weight of ham traffic relative to English.
    #[arg(long, default_value_t = 1.0)]
    ham_weight: f64,
}

fn strip_gutenberg(t: &str) -> &str {
    let start = t.find("*** START").and_then(|i| t[i..].find('\n').map(|j| i + j + 1)).unwrap_or(0);
    let end = t.find("*** END").unwrap_or(t.len()).max(start);
    &t[start..end]
}

fn main() -> Result<()> {
    let a = Args::parse();
    let mut texts = vec![];
    for p in &a.english {
        if p.to_string_lossy().contains("datasets/corpus") {
            bail!("{} is the test corpus; it must not train the prior", p.display());
        }
        texts.push(std::fs::read_to_string(p)?);
    }
    let english: Vec<&str> = texts.iter().map(|t| strip_gutenberg(t)).collect();
    let ham = ham_corpus(a.ham_chars, 7);
    let mut input: Vec<(&str, f64)> = english.iter().map(|t| (*t, 1.0)).collect();
    input.push((&ham, a.ham_weight));
    let prior = Prior::train(&input);
    let bytes = prior.to_bytes();
    std::fs::write(&a.out, &bytes)?;
    println!("{} English chars, {} ham chars -> {} ({} bytes)", english.iter().map(|t| t.len()).sum::<usize>(), ham.len(), a.out.display(), bytes.len());
    Ok(())
}
