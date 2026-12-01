use std::io::Write;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use morse_decoder::{
    check_carrier, decode_american, decode_at, decode_pcm_channels, read_wav, register_code_pack, register_pack, registered_code_packs, registered_packs, ActiveCodes, ActivePacks,
    ChannelMode, CodePack, DecoderConfig, MediumMode, Pack, StreamConfig, StreamDecoder, TokenInfo,
};
use morse_decoder::{now_unix_ms, Priors, SessionState, SnapshotOptions, DEFAULT_HALF_LIFE_S};

mod listen;
mod media;

mod bundled {
    include!(concat!(env!("OUT_DIR"), "/bundled.rs"));
}

/// Language pack options shared by `decode`, `stream` and `listen`.
#[derive(clap::Args)]
struct PackArgs {
    /// Language packs to read with, comma-separated (e.g. `ru,el`; see
    /// `morse packs list`). The built-in `en` (ITU Latin, ham English) is
    /// added unless `--no-latin`; each segment takes the best alphabet.
    #[arg(long, value_delimiter = ',')]
    packs: Vec<String>,
    /// Extra pack files (.mpk) to load.
    #[arg(long)]
    pack_file: Vec<PathBuf>,
    /// Do not add the built-in `en` to `--packs`.
    #[arg(long)]
    no_latin: bool,
    /// Cost of an alphabet switch at a word gap, nats.
    #[arg(long)]
    switch_penalty: Option<f32>,
    /// Code packs, comma-separated (e.g. `ham-q,contest`; `ham` = ham-q,
    /// ham-abbr, callsign, contest; `none` = off): complete codes score
    /// higher and are listed with their meaning (`--explain`, `--json`).
    #[arg(long, value_delimiter = ',')]
    codes: Option<Vec<String>>,
    /// Extra code pack files (.mcp) to load.
    #[arg(long)]
    code_file: Vec<PathBuf>,
    /// Bonus per complete code token in the beam search, nats.
    #[arg(long)]
    code_weight: Option<f32>,
}

/// Register the bundled packs and any `--pack-file`.
fn load_packs(files: &[PathBuf]) -> Result<()> {
    for (name, bytes) in bundled::BUNDLED {
        let p = Pack::from_bytes(bytes).map_err(|e| anyhow::anyhow!("bundled pack {name}: {e}"))?;
        register_pack(p);
    }
    for f in files {
        let p = Pack::from_bytes(&std::fs::read(f)?).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
        register_pack(p);
    }
    Ok(())
}

impl PackArgs {
    fn config(&self) -> Result<DecoderConfig> {
        load_packs(&self.pack_file)?;
        let mut cfg = DecoderConfig::default();
        if !self.packs.is_empty() {
            let mut ids: Vec<String> = if self.no_latin { vec![] } else { vec!["en".into()] };
            ids.extend(self.packs.iter().cloned());
            cfg.packs = ActivePacks::from_ids(&ids).map_err(|e| anyhow::anyhow!("{e} (see `morse packs list`)"))?;
        }
        if let Some(p) = self.switch_penalty {
            cfg.switch_penalty = p;
        }
        for f in &self.code_file {
            let p = CodePack::from_bytes(&std::fs::read(f)?).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
            register_code_pack(p);
        }
        if let Some(c) = &self.codes {
            cfg.codes = ActiveCodes::from_ids(c).map_err(|e| anyhow::anyhow!("{e} (see `morse packs list`)"))?;
        }
        if let Some(w) = self.code_weight {
            cfg.code_weight = w;
        }
        Ok(cfg)
    }
}

/// Session state options of `stream`: snapshot, resume, manual priors.
#[derive(clap::Args)]
struct SessionArgs {
    /// Write the decoder's learned state (carrier, speed, levels,
    /// alphabets; no audio) to this JSON file at the end.
    #[arg(long)]
    snapshot: Option<PathBuf>,
    /// Leave the last decoded characters out of `--snapshot`.
    #[arg(long)]
    no_text_context: bool,
    /// Start from a snapshot (JSON, or the binary form) instead of cold.
    #[arg(long)]
    resume: Option<PathBuf>,
    /// Half-life of the snapshot's beliefs, seconds (default 600).
    #[arg(long)]
    half_life: Option<f64>,
    /// Manual prior: speed, WPM (overrides the snapshot's).
    #[arg(long)]
    wpm: Option<f32>,
    /// Manual prior: carrier frequency, Hz (overrides the snapshot's).
    #[arg(long)]
    carrier: Option<f32>,
    /// Manual prior: alphabet (pack id, table id or script, e.g. `cyrillic`).
    #[arg(long)]
    alphabet: Option<String>,
}

impl SessionArgs {
    fn priors(&self) -> Result<Priors> {
        let mut p = match &self.resume {
            Some(f) => {
                let s = SessionState::from_bytes(&std::fs::read(f)?).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
                let el = s.elapsed_s(now_unix_ms()).unwrap_or(0.0);
                let p = Priors::from_session(&s, el, self.half_life.unwrap_or(DEFAULT_HALF_LIFE_S));
                eprintln!("resume: {:.0} s old, weight {:.2}, carrier {:?} Hz, {:?} WPM", el, p.weight, p.carrier_hz, p.wpm);
                p
            }
            None => Priors::default(),
        };
        if self.wpm.is_some() || self.carrier.is_some() {
            // a manual value is a fresh, full-strength belief
            p.weight = 1.0;
        }
        p.wpm = self.wpm.or(p.wpm);
        p.carrier_hz = self.carrier.or(p.carrier_hz);
        p.alphabet = self.alphabet.clone().or(p.alphabet);
        p.pack_ids().map_err(|e| anyhow::anyhow!("{e} (see `morse packs list`)"))?;
        Ok(p)
    }
}

/// Morse decoder.
#[derive(Parser)]
#[command(name = "morse", version)]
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
        #[command(flatten)]
        packs: PackArgs,
        /// Read American (railroad) Morse timing and codes (tone .wav input).
        #[arg(long)]
        american: bool,
        /// After the text, list the recognised code tokens with their
        /// meaning (needs code packs: `--codes`).
        #[arg(long)]
        explain: bool,
        /// Decode the carrier at this frequency, Hz, instead of searching
        /// (a pinned channel; .wav input).
        #[arg(long)]
        freq: Option<f32>,
        /// Decode several channels and print one line per channel
        /// (frequency, level, text): `all`, or the strongest N (.wav input).
        #[arg(long)]
        channels: Option<String>,
    },
    /// Feed a WAV file through the streaming decoder and print each event as
    /// a JSON line (as fast as possible, not paced to real time). Tone input
    /// only: keyboard taps are decoded in batch (`decode`).
    Stream {
        file: PathBuf,
        /// Chunk size pushed between polls, milliseconds.
        #[arg(long, default_value_t = 20)]
        chunk_ms: u32,
        #[command(flatten)]
        packs: PackArgs,
        #[command(flatten)]
        session: SessionArgs,
        /// Lock on the carrier at this frequency, Hz, instead of searching.
        #[arg(long)]
        freq: Option<f32>,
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
        #[command(flatten)]
        packs: PackArgs,
    },
    /// Language and code packs.
    Packs {
        #[command(subcommand)]
        cmd: PacksCmd,
    },
}

#[derive(Subcommand)]
enum PacksCmd {
    /// List the available language packs (built in, bundled, and
    /// `--pack-file`) and code packs.
    List {
        #[arg(long)]
        pack_file: Vec<PathBuf>,
    },
}

/// One line per recognised code token: time, text, kind, meaning.
fn print_tokens(tokens: &[TokenInfo]) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    for t in tokens {
        let value = t.value.as_deref().filter(|v| *v != t.text && !t.meaning.contains(*v)).map(|v| format!(" [{v}]")).unwrap_or_default();
        writeln!(out, "{:>7.2}s  {:<10} {:<12} {}{value}", t.start_s, t.text, t.kind, t.meaning)?;
    }
    Ok(())
}

/// A closed stdout (`morse ... | head`) is not an error: stop quietly with
/// status 0, as other Unix tools do.
fn is_broken_pipe(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe))
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        if is_broken_pipe(&e) {
            std::process::exit(0);
        }
        eprintln!("Error: {e:?}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    // unlocked: `listen` writes from its own code path
    let mut stdout = std::io::stdout();
    match cli.cmd {
        Cmd::Packs { cmd: PacksCmd::List { pack_file } } => {
            load_packs(&pack_file)?;
            writeln!(stdout, "{:<4} {:<12} {:<10} {:>8}  name", "id", "table", "kind", "bytes")?;
            for p in registered_packs() {
                let size = if p.is_builtin() { "built-in".to_string() } else { p.to_bytes().len().to_string() };
                writeln!(stdout, "{:<4} {:<12} {:<10} {:>8}  {}", p.id, p.table.id, format!("{:?}", p.kind()).to_lowercase(), size, p.name)?;
            }
            writeln!(stdout, "\ncode packs (--codes):")?;
            writeln!(stdout, "{:<9} {:<12} {:>6} {:>8} {:>8}  name", "id", "alphabet", "tokens", "patterns", "bytes")?;
            for p in registered_code_packs() {
                let pats = if p.prefixes.is_empty() { p.patterns.len().to_string() } else { format!("{}+{}pfx", p.patterns.len(), p.prefixes.len()) };
                writeln!(stdout, "{:<9} {:<12} {:>6} {:>8} {:>8}  {}", p.id, p.alphabet, p.tokens.len(), pats, p.byte_len(), p.name)?;
            }
        }
        Cmd::Decode { file, json, medium, packs, american, explain, freq, channels } => {
            let cfg = packs.config()?;
            if freq.is_some() || channels.is_some() {
                anyhow::ensure!(!american, "--american cannot be combined with --freq or --channels");
                anyhow::ensure!(freq.is_none() || channels.is_none(), "use either --freq or --channels");
                anyhow::ensure!(media::is_wav(&file), "--freq and --channels read .wav input");
                let pcm = read_wav(&file)?;
                if let Some(f) = freq {
                    check_carrier("--freq", f, pcm.sr).map_err(anyhow::Error::msg)?;
                    let r = decode_at(&pcm, f, &cfg);
                    if json {
                        writeln!(stdout, "{}", serde_json::to_string_pretty(&r)?)?;
                    } else {
                        writeln!(stdout, "{}", r.text)?;
                        if explain {
                            print_tokens(&r.tokens)?;
                        }
                        for w in &r.warnings {
                            eprintln!("warning: {w}");
                        }
                    }
                    return Ok(());
                }
                let mode = match channels.as_deref() {
                    Some("all") => ChannelMode::All,
                    Some(n) => ChannelMode::TopN { n: n.parse().map_err(|_| anyhow::anyhow!("--channels takes `all` or a count, not {n:?}"))?, min_snr_db: 0.0 },
                    None => unreachable!("checked above"),
                };
                let chans = decode_pcm_channels(&pcm, &DecoderConfig { channels: mode, ..cfg });
                if json {
                    writeln!(stdout, "{}", serde_json::to_string_pretty(&chans)?)?;
                } else {
                    for c in &chans {
                        writeln!(stdout, "{:>8.1} Hz {:>6.1} dB  {}", c.channel.freq_hz, c.channel.snr_db, c.result.text)?;
                    }
                }
                return Ok(());
            }
            if american {
                let r = decode_american(&read_wav(&file)?, &cfg);
                if json {
                    writeln!(stdout, "{}", serde_json::to_string_pretty(&r)?)?;
                } else {
                    writeln!(stdout, "{}", r.text)?;
                    if explain {
                        print_tokens(&r.tokens)?;
                    }
                }
                return Ok(());
            }
            let r = media::decode_media(&file, &cfg, medium)?;
            if json {
                let v = serde_json::to_value(&r)?;
                writeln!(stdout, "{}", serde_json::to_string_pretty(&v)?)?;
            } else {
                writeln!(stdout, "{}", r.primary.text)?;
                if explain {
                    print_tokens(&r.primary.tokens)?;
                }
                for w in &r.primary.warnings {
                    eprintln!("warning: {w}");
                }
                if let Some(v) = r.video.as_ref().filter(|v| v.speed_exceeds_frame_rate) {
                    eprintln!("warning: speed exceeds the frame rate ({:.0} fps decodes up to {:.0} WPM)", v.fps, v.max_wpm);
                }
            }
        }
        Cmd::Stream { file, chunk_ms, packs, session, freq } => {
            let cfg = packs.config()?;
            let priors = session.priors()?;
            let pcm = read_wav(&file)?;
            let scfg = StreamConfig { decoder: cfg, ..Default::default() };
            let mut d = match freq {
                Some(f) => {
                    check_carrier("--freq", f, pcm.sr).map_err(anyhow::Error::msg)?;
                    StreamDecoder::pinned_with_priors(pcm.sr, scfg, f, &priors)
                }
                None => StreamDecoder::with_priors(pcm.sr, scfg, &priors),
            };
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
            if let Some(path) = &session.snapshot {
                let s = d.snapshot_with(SnapshotOptions { text_context: !session.no_text_context, ..Default::default() });
                std::fs::write(path, s.to_json_pretty() + "\n")?;
            }
        }
        Cmd::Listen { wav, realtime, speed, chunk_ms, json, no_redecode, window, seconds, packs } => {
            let decoder = packs.config()?;
            listen::run(listen::ListenOpts { wav, realtime, speed, chunk_ms, json, no_redecode, window_s: window, seconds, decoder })?;
        }
    }
    Ok(())
}
