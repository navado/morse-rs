use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use morse_decoder::{decode_pcm_as, read_wav, DecoderConfig, MediumMode, StreamConfig, StreamDecoder};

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
        /// Keying medium: `auto` classifies (tone or keyboard taps), `tone`
        /// or `taps` forces a front end.
        #[arg(long, default_value = "auto")]
        medium: MediumMode,
    },
    /// Feed a WAV file through the streaming decoder and print each event as
    /// a JSON line (as fast as possible, not paced to real time). Tone input
    /// only: keyboard taps are decoded in batch (`decode`).
    Stream {
        file: PathBuf,
        /// Chunk size pushed between polls, milliseconds.
        #[arg(long, default_value_t = 20)]
        chunk_ms: u32,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Decode { file, json, medium } => {
            let (medium, r) = decode_pcm_as(&read_wav(&file)?, &DecoderConfig::default(), medium);
            if json {
                let mut v = serde_json::to_value(&r)?;
                v["medium"] = serde_json::to_value(medium)?;
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("{}", r.text);
            }
        }
        Cmd::Stream { file, chunk_ms } => {
            let pcm = read_wav(&file)?;
            let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
            let chunk = ((pcm.sr as u64 * chunk_ms.max(1) as u64 / 1000) as usize).max(1);
            let mut out = std::io::stdout().lock();
            let mut emit = |t: f64, evs: Vec<morse_decoder::StreamEvent>| -> Result<()> {
                for e in evs {
                    let mut v = serde_json::to_value(&e)?;
                    v["t"] = serde_json::json!((t * 1000.0).round() / 1000.0);
                    writeln!(out, "{v}")?;
                }
                Ok(())
            };
            let mut n = 0usize;
            for c in pcm.samples.chunks(chunk) {
                d.push(c);
                n += c.len();
                emit(n as f64 / pcm.sr as f64, d.poll())?;
            }
            emit(n as f64 / pcm.sr as f64, d.flush())?;
            eprintln!("{}", d.final_text());
        }
    }
    Ok(())
}
