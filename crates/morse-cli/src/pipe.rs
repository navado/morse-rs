//! Pipes: audio and video on stdin (and files read the same way), sample
//! formats, and WAV / Y4M headers for `morse encode` on stdout.
//!
//! Input is recognised by its first bytes: `RIFF`/`RF64` is WAV,
//! `YUV4MPEG2` is Y4M. Headerless PCM needs `--raw` with its rate, sample
//! format and channel count. A WAV written to a pipe cannot state its length
//! (writers put 0 or 0xFFFFFFFF there): such a data chunk is read to the end
//! of input.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};
use morse_decoder::{check_sample_rate, downmix, Pcm};

/// Sample format of headerless PCM (little-endian).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum SampleFormat {
    /// Signed 16-bit (`arecord -f S16_LE`, `ffmpeg -f s16le`).
    S16le,
    /// Signed 32-bit.
    S32le,
    /// 32-bit float (`ffmpeg -f f32le`, `pw-record --format f32`).
    F32le,
    /// Unsigned 8-bit.
    U8,
}

impl SampleFormat {
    fn enc(self) -> Enc {
        match self {
            Self::S16le => Enc::S16,
            Self::S32le => Enc::S32,
            Self::F32le => Enc::F32,
            Self::U8 => Enc::U8,
        }
    }

    pub fn bytes(self) -> usize {
        self.enc().bytes()
    }

    /// One sample, clamped to -1..=1, as little-endian bytes.
    pub fn put(self, v: f32, out: &mut Vec<u8>) {
        let v = if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        match self {
            Self::S16le => out.extend_from_slice(&((v * i16::MAX as f32).round() as i16).to_le_bytes()),
            Self::S32le => out.extend_from_slice(&((v as f64 * i32::MAX as f64).round() as i32).to_le_bytes()),
            Self::F32le => out.extend_from_slice(&v.to_le_bytes()),
            Self::U8 => out.push((v * 127.0 + 128.0).round().clamp(0.0, 255.0) as u8),
        }
    }
}

/// Stored sample encoding (WAV can carry more than `--raw` offers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Enc {
    U8,
    S16,
    S24,
    S32,
    F32,
    F64,
}

impl Enc {
    fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S32 | Self::F32 => 4,
            Self::F64 => 8,
        }
    }

    fn get(self, b: &[u8]) -> f32 {
        match self {
            Self::U8 => (b[0] as f32 - 128.0) / 128.0,
            Self::S16 => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            Self::S24 => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            Self::S32 => (i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64 / 2_147_483_648.0) as f32,
            Self::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Self::F64 => f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32,
        }
    }
}

/// Headerless PCM options of `decode` and `stream`.
#[derive(clap::Args, Debug, Clone)]
pub struct RawArgs {
    /// Input is headerless PCM (see --rate, --format, --raw-channels), as
    /// `arecord -t raw`, `parec`, `sox -t raw` or `ffmpeg -f s16le` write it.
    /// Without it the input must be WAV or Y4M.
    #[arg(long)]
    pub raw: bool,
    /// With --raw: sample rate, Hz.
    #[arg(long, requires = "raw", default_value_t = 8000)]
    pub rate: u32,
    /// With --raw: sample format.
    #[arg(long, requires = "raw", value_enum, default_value = "s16le")]
    pub format: SampleFormat,
    /// With --raw: interleaved channels (mixed to mono).
    #[arg(long, requires = "raw", default_value_t = 1)]
    pub raw_channels: u16,
}

/// A source of PCM read chunk by chunk (bounded memory).
pub struct PcmStream<R> {
    r: R,
    pub sr: u32,
    ch: usize,
    enc: Enc,
    /// Data bytes left when the header gave a length.
    remaining: Option<u64>,
    buf: Vec<u8>,
    eof: bool,
}

impl<R: Read> PcmStream<R> {
    fn frame_bytes(&self) -> usize {
        self.ch * self.enc.bytes()
    }

    /// The next mono samples: what one read returned (at most about
    /// `max_frames`), so a live pipe is decoded as it arrives. `None` at the
    /// end of input; a trailing partial frame is dropped.
    pub fn next_chunk(&mut self, max_frames: usize) -> io::Result<Option<Vec<f32>>> {
        let fb = self.frame_bytes();
        let mut tmp = vec![0u8; max_frames.max(1) * fb];
        loop {
            if self.eof {
                return Ok(None);
            }
            let mut want = tmp.len();
            if let Some(rem) = self.remaining {
                want = want.min(rem as usize);
                if want == 0 {
                    self.eof = true;
                    continue;
                }
            }
            let n = match self.r.read(&mut tmp[..want]) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    if crate::sigint::hit() {
                        self.eof = true;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            if n == 0 {
                self.eof = true;
                continue;
            }
            if let Some(rem) = &mut self.remaining {
                *rem -= n as u64;
            }
            self.buf.extend_from_slice(&tmp[..n]);
            let whole = self.buf.len() / fb * fb;
            if whole == 0 {
                continue;
            }
            let bs = self.enc.bytes();
            let inter: Vec<f32> = self.buf[..whole].chunks_exact(bs).map(|b| self.enc.get(b)).collect();
            self.buf.drain(..whole);
            return Ok(Some(if self.ch == 1 { inter } else { downmix(&inter, self.ch) }));
        }
    }

    /// Everything to the end of input.
    pub fn read_all(mut self) -> io::Result<Pcm> {
        let mut samples = Vec::new();
        let chunk = (self.sr as usize / 2).max(1);
        while let Some(x) = self.next_chunk(chunk)? {
            samples.extend_from_slice(&x);
        }
        Ok(Pcm { sr: self.sr, samples })
    }
}

pub type BoxRead = Box<dyn Read + Send>;

/// Opened input, recognised by its header (or `--raw`).
pub enum Input {
    Pcm(PcmStream<BoxRead>),
    /// A Y4M stream from its first byte.
    Y4m(BoxRead),
}

pub fn is_stdin(p: &Path) -> bool {
    p.as_os_str() == "-"
}

fn read_upto<R: Read>(r: &mut R, n: usize) -> io::Result<Vec<u8>> {
    let mut v = Vec::with_capacity(n);
    r.by_ref().take(n as u64).read_to_end(&mut v)?;
    Ok(v)
}

/// Open `path` (`-` = stdin) as a stream.
pub fn open(path: &Path, raw: &RawArgs) -> Result<Input> {
    let name = if is_stdin(path) { "stdin".to_string() } else { path.display().to_string() };
    let mut r: BoxRead = if is_stdin(path) { Box::new(io::stdin()) } else { Box::new(File::open(path).with_context(|| format!("open {name}"))?) };
    if raw.raw {
        check_sample_rate(raw.rate).map_err(|e| anyhow::anyhow!("--rate: {e}"))?;
        anyhow::ensure!((1..=64).contains(&raw.raw_channels), "--raw-channels must be 1..=64");
        return Ok(Input::Pcm(PcmStream { r, sr: raw.rate, ch: raw.raw_channels as usize, enc: raw.format.enc(), remaining: None, buf: Vec::new(), eof: false }));
    }
    let head = read_upto(&mut r, 9).with_context(|| format!("read {name}"))?;
    if head.is_empty() {
        bail!("{name}: no input");
    }
    let r: BoxRead = Box::new(io::Cursor::new(head.clone()).chain(r));
    if head.starts_with(b"RIFF") || head.starts_with(b"RF64") {
        return Ok(Input::Pcm(wav_stream(r).with_context(|| format!("{name}: WAV header"))?));
    }
    if head.starts_with(b"YUV4MPEG2") {
        return Ok(Input::Y4m(r));
    }
    bail!("{name}: not WAV (RIFF) or Y4M (YUV4MPEG2) input; for headerless PCM add --raw [--rate N --format s16le|s32le|f32le|u8 --raw-channels N]")
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Parse a WAV header up to the start of the samples.
fn wav_stream(mut r: BoxRead) -> Result<PcmStream<BoxRead>> {
    let mut riff = [0u8; 12];
    r.read_exact(&mut riff).context("truncated RIFF header")?;
    let rf64 = &riff[..4] == b"RF64";
    if !(&riff[..4] == b"RIFF" || rf64) || &riff[8..] != b"WAVE" {
        bail!("not a RIFF/WAVE file");
    }
    let mut fmt: Option<(u32, usize, Enc)> = None;
    loop {
        let mut h = [0u8; 8];
        r.read_exact(&mut h).context("no data chunk")?;
        let size = u32_at(&h, 4);
        match &h[..4] {
            b"fmt " => {
                anyhow::ensure!((16..=1024).contains(&size), "fmt chunk of {size} bytes");
                let b = read_upto(&mut r, (size + (size & 1)) as usize)?;
                anyhow::ensure!(b.len() as u32 >= size, "truncated fmt chunk");
                let mut tag = u16_at(&b, 0);
                if tag == 0xFFFE && size >= 26 {
                    tag = u16_at(&b, 24); // WAVE_FORMAT_EXTENSIBLE: sub-format GUID
                }
                let (ch, sr, bits) = (u16_at(&b, 2) as usize, u32_at(&b, 4), u16_at(&b, 14));
                let enc = match (tag, bits) {
                    (1, 8) => Enc::U8,
                    (1, 16) => Enc::S16,
                    (1, 24) => Enc::S24,
                    (1, 32) => Enc::S32,
                    (3, 32) => Enc::F32,
                    (3, 64) => Enc::F64,
                    _ => bail!("unsupported WAV sample format (tag {tag:#x}, {bits} bits): PCM 8/16/24/32-bit or float 32/64-bit only"),
                };
                anyhow::ensure!((1..=64).contains(&ch), "{ch} channels");
                check_sample_rate(sr).map_err(anyhow::Error::msg)?;
                fmt = Some((sr, ch, enc));
            }
            b"data" => {
                let (sr, ch, enc) = fmt.context("data chunk before fmt chunk")?;
                // a pipe writer cannot know the length: 0, 0xFFFFFFFF or
                // a near-maximum placeholder means "to the end"
                let remaining = if rf64 || size == 0 || size >= 0x7FFF_0000 { None } else { Some(size as u64) };
                return Ok(PcmStream { r, sr, ch, enc, remaining, buf: Vec::new(), eof: false });
            }
            id => {
                anyhow::ensure!(size != u32::MAX, "chunk {:?} of unknown length", String::from_utf8_lossy(id));
                let skip = size as u64 + (size & 1) as u64;
                let n = io::copy(&mut r.by_ref().take(skip), &mut io::sink())?;
                anyhow::ensure!(n == skip, "truncated {:?} chunk", String::from_utf8_lossy(id));
            }
        }
    }
}

/// A 44-byte WAV header for mono `fmt` samples; `data_bytes` `None`
/// writes the maximum sizes (length unknown, for a pipe).
pub fn wav_header(sr: u32, fmt: SampleFormat, data_bytes: Option<u64>) -> Vec<u8> {
    let bs = fmt.bytes() as u32;
    let data = data_bytes.map_or(u32::MAX, |n| n.min(u32::MAX as u64 - 36) as u32);
    let riff = data.saturating_add(36);
    let tag: u16 = if fmt == SampleFormat::F32le { 3 } else { 1 };
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&riff.to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&tag.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&sr.to_le_bytes());
    h.extend_from_slice(&(sr * bs).to_le_bytes());
    h.extend_from_slice(&(bs as u16).to_le_bytes());
    h.extend_from_slice(&(bs as u16 * 8).to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    h
}

/// Write `x` as `fmt` samples.
pub fn write_samples(out: &mut impl Write, x: &[f32], fmt: SampleFormat) -> io::Result<u64> {
    let mut b = Vec::with_capacity(x.len() * fmt.bytes());
    for &v in x {
        fmt.put(v, &mut b);
    }
    out.write_all(&b)?;
    Ok(b.len() as u64)
}

/// stdout as a `File` when it is a regular file (redirected with `>`), so a
/// streamed WAV header can be fixed at the end.
pub fn stdout_regular_file() -> Option<File> {
    #[cfg(unix)]
    let f = {
        use std::os::fd::AsFd;
        File::from(io::stdout().as_fd().try_clone_to_owned().ok()?)
    };
    #[cfg(windows)]
    let f = {
        use std::os::windows::io::AsHandle;
        File::from(io::stdout().as_handle().try_clone_to_owned().ok()?)
    };
    #[cfg(not(any(unix, windows)))]
    let f: File = return None;
    f.metadata().ok().filter(|m| m.is_file()).map(|_| f)
}
