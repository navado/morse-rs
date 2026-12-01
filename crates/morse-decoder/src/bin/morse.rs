use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use morse_decoder::{read_wav, DecoderConfig, MediumMode, StreamConfig, StreamDecoder};

#[path = "../cli/media.rs"]
mod media;
#[path = "../cli/listen.rs"]
mod listen;

/// Morse decoder.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Decode a file and print the text: .wav (audio), .y4m (video), or
    /// .mp4/.mov/.mkv/... through ffmpeg (video and soundtrack both decoded,
    /// the better-scored one printed).
    Decode {
        file: PathBuf,
        /// Print the full result as JSON (video input: with the light's
        /// position, polarity and frame-rate limit).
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
    /// Live decoding with a rolling window and background re-decode: the
    /// default microphone (builds with `--features capture`), or a WAV file
    /// through the same live path. Prints partial and final text (or every
    /// session event as a JSON line with --json). Enter re-decodes the
    /// window; Ctrl-D stops.
    Listen {
        /// Read this WAV file instead of the microphone.
        #[arg(long)]
        wav: Option<PathBuf>,
        /// Pace the file in real time (see --speed).
        #[arg(long)]
        realtime: bool,
        /// With --realtime: play the file at this multiple of real time.
        #[arg(long, default_value_t = 1.0)]
        speed: f64,
        /// File chunk size, milliseconds.
        #[arg(long, default_value_t = 20)]
        chunk_ms: u32,
        /// One JSON object per event, then {"kind":"done","text":...}.
        #[arg(long)]
        json: bool,
        /// Live decoder only (no window re-decode).
        #[arg(long)]
        no_redecode: bool,
        /// Rolling window, seconds; older text is final.
        #[arg(long, default_value_t = 30.0)]
        window: f64,
        /// Stop after this many seconds of audio.
        #[arg(long)]
        seconds: Option<f64>,
    },
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Decode { file, json, medium } => {
            let r = media::decode_media(&file, &DecoderConfig::default(), medium)?;
            if json {
                let v = serde_json::to_value(&r)?;
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("{}", r.primary.text);
                if let Some(v) = r.video.as_ref().filter(|v| v.speed_exceeds_frame_rate) {
                    eprintln!(
                        "warning: speed exceeds the frame rate ({:.0} fps decodes up to {:.0} WPM)",
                        v.fps, v.max_wpm
                    );
                }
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
        Cmd::Listen { wav, realtime, speed, chunk_ms, json, no_redecode, window, seconds } => {
            listen::run(listen::ListenOpts { wav, realtime, speed, chunk_ms, json, no_redecode, window_s: window, seconds })?;
        }
    }
    Ok(())
}
