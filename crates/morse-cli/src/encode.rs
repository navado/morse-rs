//! `morse encode`: text to Morse audio (WAV or headerless PCM) or video
//! (Y4M of a flashing light) on stdout.
//!
//! Each word is rendered on its own and written at once, so a player at the
//! other end of the pipe starts before the whole text is rendered, and text
//! read from stdin is sent line by line as it arrives. Words are joined by
//! a word gap (half of it rendered on each side of a word).

use std::io::{self, BufRead, IsTerminal, Seek, SeekFrom, Write};

use anyhow::{bail, Context, Result};
use morse_core::{american_timeline, encode, encode_with, timeline, CodeTable, CoreError, EncodeOpts, KeySpan, TimingParams};
use morse_synth::{frames_per_dit, render_audio, render_frames, ChannelParams, ToneParams, VideoParams};

use crate::pipe::{stdout_regular_file, wav_header, write_samples, SampleFormat};

/// Video pixel format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum PixFmt {
    /// YUV 4:2:0 with neutral chroma (`C420jpeg`): what most encoders want.
    #[value(name = "420")]
    Yuv420,
    /// Grey only (`Cmono`), a third smaller.
    Mono,
}

#[derive(clap::Args, Debug)]
pub struct EncodeArgs {
    /// Text to send (words joined by spaces; `<SK>`, `<AR>`... are
    /// prosigns). Without it, stdin is read and sent line by line.
    text: Vec<String>,
    /// Speed, WPM (default 20; 12 with --video, which needs 2 frames per dit).
    #[arg(long)]
    wpm: Option<f32>,
    /// Farnsworth: overall speed, WPM, below --wpm (characters keep --wpm,
    /// the gaps are stretched).
    #[arg(long)]
    farnsworth: Option<f32>,
    /// Tone frequency, Hz.
    #[arg(long, default_value_t = 700.0)]
    freq: f32,
    /// Tone amplitude, 0..1.
    #[arg(long, default_value_t = 0.5)]
    volume: f32,
    /// Sample rate, Hz.
    #[arg(long, default_value_t = 8000)]
    rate: u32,
    /// Add white noise at this SNR, dB in 500 Hz (test signals; audio only).
    #[arg(long)]
    snr: Option<f32>,
    /// Timing jitter, fraction of a dit (hand keying; test signals).
    #[arg(long, default_value_t = 0.0)]
    jitter: f32,
    /// Seed of the noise and the jitter.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Code table: `itu` (default), `american`, or a national table such as
    /// `cyrillic-ru`, `greek`, `latin-de`, `wabun`, `skats` (see
    /// `morse_core::TABLES`).
    #[arg(long, alias = "alphabet")]
    table: Option<String>,
    /// Silence before and after the message, seconds.
    #[arg(long, default_value_t = 0.5)]
    lead: f32,
    /// Headerless PCM (see --format) instead of WAV.
    #[arg(long, conflicts_with = "video")]
    raw: bool,
    /// Sample format of the WAV or raw output.
    #[arg(long, value_enum, default_value = "s16le")]
    format: SampleFormat,
    /// Y4M video of a flashing light instead of audio.
    #[arg(long)]
    video: bool,
    /// Video frame rate.
    #[arg(long, default_value_t = 30.0)]
    fps: f32,
    /// Video frame size, WxH.
    #[arg(long, default_value = "160x120")]
    size: String,
    /// Video pixel format.
    #[arg(long, value_enum, default_value = "420")]
    pix: PixFmt,
    /// Write even when stdout is a terminal.
    #[arg(long)]
    force: bool,
}

/// Where the words come from.
enum Text {
    Args(String),
    Stdin,
}

struct Renderer {
    a: EncodeArgs,
    table: Option<CodeTable>,
    american: bool,
    timing: TimingParams,
    /// Half a word gap: the silence on each side of a rendered word.
    half_gap: f32,
    tone: ToneParams,
    video: Option<VideoParams>,
    n: u64,
    warned: Vec<char>,
}

fn parse_size(s: &str) -> Result<(u16, u16)> {
    let (w, h) = s.split_once(['x', 'X']).with_context(|| format!("--size {s:?}: expected WxH, e.g. 320x240"))?;
    let (w, h): (u16, u16) = (w.trim().parse().context("--size width")?, h.trim().parse().context("--size height")?);
    anyhow::ensure!((16..=4096).contains(&w) && (16..=4096).contains(&h), "--size {w}x{h}: each side must be 16..=4096");
    Ok((w, h))
}

impl Renderer {
    fn new(a: EncodeArgs) -> Result<Self> {
        let wpm = a.wpm.unwrap_or(if a.video { 12.0 } else { 20.0 });
        let timing = TimingParams { wpm, farnsworth_wpm: a.farnsworth, jitter: a.jitter, seed: a.seed, ..Default::default() };
        timing.validate()?;
        let (table, american) = match a.table.as_deref() {
            None | Some("itu") => (None, false),
            Some("american") => (None, true),
            Some(id) => {
                let t = CodeTable::builtin(id).with_context(|| format!("unknown table {id:?} (see morse_core::TABLES: itu, american, cyrillic-ru, greek, ...)"))?;
                (Some(t), false)
            }
        };
        // a word gap: the key-up span between two dits ("E E")
        let probe = timeline(&encode("E E", EncodeOpts::default())?, &TimingParams { jitter: 0.0, ..timing })?;
        let gap = probe.iter().find(|s| !s.on).map_or(7.0 * 1.2 / wpm as f64, |s| s.dur_s);
        let tone = ToneParams { freq_hz: a.freq, amplitude: a.volume, ..Default::default() };
        anyhow::ensure!(a.lead.is_finite() && (0.0..=60.0).contains(&a.lead), "--lead must be 0..=60 s");
        let video = if a.video {
            anyhow::ensure!(a.snr.is_none(), "--snr applies to audio, not --video");
            let (width, height) = parse_size(&a.size)?;
            if a.pix == PixFmt::Yuv420 {
                anyhow::ensure!(width % 2 == 0 && height % 2 == 0, "--size {width}x{height}: 4:2:0 needs even sides (or --pix mono)");
            }
            let side = (width.min(height) / 4).max(4);
            let p = VideoParams { fps: a.fps, width, height, roi: ((width - side) / 2, (height - side) / 2, side, side), ..Default::default() };
            let fpd = frames_per_dit(a.fps, wpm);
            if fpd < 2.0 {
                eprintln!("warning: {fpd:.1} frames per dit at {wpm} WPM and {} fps; decoding needs 2 (lower --wpm or raise --fps)", a.fps);
            }
            Some(p)
        } else {
            // validate the tone and the channel once, before any output
            render_audio(&[], &tone, &ChannelParams { snr_db: a.snr, ..Default::default() }, a.rate, 0.0)?;
            None
        };
        Ok(Self { a, table, american, timing, half_gap: (gap / 2.0) as f32, tone, video, n: 0, warned: Vec::new() })
    }

    /// Key spans of one word; `None` when nothing in it can be sent.
    fn spans(&mut self, word: &str) -> Result<Option<Vec<KeySpan>>> {
        self.n += 1;
        let t = TimingParams { seed: self.timing.seed.wrapping_add(self.n.wrapping_mul(0x9e37_79b9)), ..self.timing };
        let el = if self.american {
            return match american_timeline(word, &t) {
                Ok(s) => Ok(Some(s)),
                Err(CoreError::Empty) => Ok(None),
                Err(CoreError::UnsupportedChar(c)) => {
                    self.warn(c);
                    Ok(None)
                }
                Err(e) => Err(e.into()),
            };
        } else {
            match &self.table {
                None => encode(word, EncodeOpts { skip_unsupported: true }),
                Some(tb) => encode_with(word, tb, None, true),
            }
        };
        match el {
            Ok(el) => {
                let bad: Vec<char> = word.chars().filter(|c| !self.sendable(*c)).collect();
                bad.into_iter().for_each(|c| self.warn(c));
                Ok(Some(timeline(&el, &t)?))
            }
            Err(CoreError::Empty) => {
                word.chars().for_each(|c| self.warn(c));
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn sendable(&self, c: char) -> bool {
        if matches!(c, '<' | '>') || c.is_whitespace() {
            return true;
        }
        // national tables normalise and compose (kana, jamo): no per-character check
        self.table.is_some() || morse_core::itu_code(c).is_some()
    }

    fn warn(&mut self, c: char) {
        if !self.warned.contains(&c) && !c.is_whitespace() {
            self.warned.push(c);
            let hint = if self.table.is_none() && !c.is_ascii() { " (see --table)" } else { "" };
            eprintln!("warning: {c:?} has no Morse code in this table, skipped{hint}");
        }
    }

    fn channel(&self) -> ChannelParams {
        ChannelParams { snr_db: self.a.snr, seed: self.a.seed ^ self.n.wrapping_mul(0x2545_f491_4f6c_dd1d), ..Default::default() }
    }

    /// Audio of one word with half a word gap on each side.
    fn word_audio(&mut self, word: &str) -> Result<Vec<f32>> {
        match self.spans(word)? {
            Some(s) => Ok(render_audio(&s, &self.tone, &self.channel(), self.a.rate, self.half_gap)?),
            None => Ok(Vec::new()),
        }
    }

    /// `secs` of silence (noise with --snr).
    fn pad_audio(&mut self, secs: f32) -> Result<Vec<f32>> {
        self.n += 1;
        Ok(render_audio(&[], &self.tone, &self.channel(), self.a.rate, secs / 2.0)?)
    }

    fn word_frames(&mut self, word: &str) -> Result<Vec<Vec<u8>>> {
        let p = self.video.expect("video");
        match self.spans(word)? {
            Some(s) => Ok(render_frames(&s, &p, self.half_gap)?),
            None => Ok(Vec::new()),
        }
    }

    fn pad_frames(&self, secs: f32) -> Result<Vec<Vec<u8>>> {
        Ok(render_frames(&[], &self.video.expect("video"), secs / 2.0)?)
    }
}

/// The words of every line of stdin, a line at a time.
fn for_each_line(mut f: impl FnMut(&str) -> Result<()>) -> Result<()> {
    let stdin = io::stdin();
    let mut line = String::new();
    let mut lock = stdin.lock();
    loop {
        line.clear();
        if lock.read_line(&mut line).context("read stdin")? == 0 {
            return Ok(());
        }
        f(&line)?;
    }
}

fn video_header(p: &VideoParams, pix: PixFmt) -> String {
    let rate = if p.fps.fract() == 0.0 { format!("{}:1", p.fps as u32) } else { format!("{}:1000", (p.fps * 1000.0).round() as u32) };
    let cs = match pix {
        PixFmt::Yuv420 => "420jpeg",
        PixFmt::Mono => "mono",
    };
    format!("YUV4MPEG2 W{} H{} F{rate} Ip A1:1 C{cs}\n", p.width, p.height)
}

fn write_frames(out: &mut impl Write, frames: &[Vec<u8>], p: &VideoParams, pix: PixFmt) -> io::Result<()> {
    let chroma = if pix == PixFmt::Yuv420 { vec![128u8; 2 * (p.width as usize).div_ceil(2) * (p.height as usize).div_ceil(2)] } else { Vec::new() };
    for f in frames {
        out.write_all(b"FRAME\n")?;
        out.write_all(f)?;
        out.write_all(&chroma)?;
    }
    Ok(())
}

pub fn run(a: EncodeArgs) -> Result<()> {
    if io::stdout().is_terminal() && !a.force {
        bail!("stdout is a terminal: pipe it (`| aplay`, `| play -t wav -`, `| ffplay -`) or redirect it (`> out.wav`), or pass --force");
    }
    let text = if a.text.is_empty() { Text::Stdin } else { Text::Args(a.text.join(" ")) };
    if let Text::Args(t) = &text {
        anyhow::ensure!(!t.trim().is_empty(), "nothing to encode");
    }
    let mut r = Renderer::new(a)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    let lead = r.a.lead;
    if let Some(p) = r.video {
        let pix = r.a.pix;
        out.write_all(video_header(&p, pix).as_bytes())?;
        write_frames(&mut out, &r.pad_frames(lead)?, &p, pix)?;
        out.flush()?;
        let line = |r: &mut Renderer, out: &mut io::BufWriter<io::StdoutLock>, l: &str| -> Result<()> {
            for w in l.split_whitespace() {
                write_frames(out, &r.word_frames(w)?, &p, pix)?;
                out.flush()?;
            }
            Ok(())
        };
        match &text {
            Text::Args(t) => line(&mut r, &mut out, t)?,
            Text::Stdin => for_each_line(|l| line(&mut r, &mut out, l))?,
        }
        write_frames(&mut out, &r.pad_frames(lead)?, &p, pix)?;
        out.flush()?;
        return Ok(());
    }
    let (fmt, sr, wav) = (r.a.format, r.a.rate, !r.a.raw);
    match &text {
        Text::Args(t) => {
            // known in advance: an exact WAV header
            let mut x = r.pad_audio(lead)?;
            for w in t.split_whitespace() {
                x.extend(r.word_audio(w)?);
            }
            x.extend(r.pad_audio(lead)?);
            if wav {
                out.write_all(&wav_header(sr, fmt, Some((x.len() * fmt.bytes()) as u64)))?;
            }
            write_samples(&mut out, &x, fmt)?;
            out.flush()?;
        }
        Text::Stdin => {
            let file = if wav { stdout_regular_file() } else { None };
            let start = file.as_ref().map(|mut f| f.stream_position().unwrap_or(1));
            if wav {
                out.write_all(&wav_header(sr, fmt, None))?;
            }
            let mut bytes = write_samples(&mut out, &r.pad_audio(lead)?, fmt)?;
            out.flush()?;
            for_each_line(|l| {
                for w in l.split_whitespace() {
                    bytes += write_samples(&mut out, &r.word_audio(w)?, fmt)?;
                }
                out.flush()?;
                Ok(())
            })?;
            bytes += write_samples(&mut out, &r.pad_audio(lead)?, fmt)?;
            out.flush()?;
            // redirected to a file: fix the header's sizes
            if let (Some(mut f), Some(0)) = (file, start) {
                f.seek(SeekFrom::Start(0))?;
                f.write_all(&wav_header(sr, fmt, Some(bytes)))?;
                f.seek(SeekFrom::End(0))?;
            }
        }
    }
    Ok(())
}
