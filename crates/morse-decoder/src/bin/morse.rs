use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use morse_decoder::{decode_file, DecoderConfig};

/// Morse decoder.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Decode a WAV file and print the text.
    Decode {
        file: PathBuf,
        /// Print the full result as JSON.
        #[arg(long)]
        json: bool,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Decode { file, json } => {
            let r = decode_file(&file, &DecoderConfig::default())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("{}", r.text);
            }
        }
    }
    Ok(())
}
