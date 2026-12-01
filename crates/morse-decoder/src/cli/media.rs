//! CLI media routing: WAV to the audio path, Y4M to the video front end,
//! other containers (.mp4, .mov, .mkv, ...) through an optional `ffmpeg`
//! subprocess: the first video stream as grey Y4M (piped), the first audio
//! stream as 8 kHz mono WAV. Both tracks are decoded; the better-scored one
//! is the primary result.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use morse_decoder::{
    decode_pcm_as, decode_y4m, decode_y4m_file, is_y4m, read_wav, DecodeResult, DecoderConfig,
    Medium, MediumMode, Status, VideoConfig, VideoMeta,
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Tracks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<DecodeResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<DecodeResult>,
}

/// The primary result (flattened) plus where it came from and every track.
#[derive(Debug, Serialize)]
pub struct MediaDecode {
    #[serde(flatten)]
    pub primary: DecodeResult,
    /// "audio" or "video": the track the primary result comes from.
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoMeta>,
    pub tracks: Tracks,
    /// Keying medium of the audio track ("tone" or "taps"); none for video only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medium: Option<Medium>,
}

/// Lower is better: status first, then the timing misfit.
fn rank(r: &DecodeResult) -> f32 {
    let base = match r.status {
        Status::Ok => 0.0,
        Status::LowConfidence => 10.0,
        Status::NoSignal => 100.0,
    };
    base + r.timing_misfit.unwrap_or(5.0)
}

fn is_wav(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
}

/// `ffmpeg` from `MORSE_FFMPEG`, the `PATH`, or the usual install places.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MORSE_FFMPEG").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(
            ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
                .iter()
                .map(PathBuf::from),
        )
        .map(|d| {
            d.join(if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            })
        })
        .find(|p| p.is_file())
}

/// Default limit on one ffmpeg run; `MORSE_FFMPEG_TIMEOUT_S` overrides it.
const FFMPEG_TIMEOUT_S: f64 = 600.0;

/// Kept from ffmpeg's stderr (the rest is read and dropped).
const STDERR_KEEP: usize = 1 << 20;

fn ffmpeg_timeout() -> Duration {
    let s = std::env::var("MORSE_FFMPEG_TIMEOUT_S")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(FFMPEG_TIMEOUT_S);
    Duration::from_secs_f64(s)
}

/// An ffmpeg child process that cannot hang the CLI: its stderr is drained on
/// a thread (a full pipe would block ffmpeg), a watchdog kills it at the
/// deadline, and dropping it kills a child that is still running.
struct Supervised {
    child: Arc<Mutex<Child>>,
    stderr: Option<JoinHandle<String>>,
    watchdog: Option<(mpsc::Sender<()>, JoinHandle<bool>)>,
}

impl Supervised {
    fn spawn(cmd: &mut Command, timeout: Duration) -> Result<(Self, Option<ChildStdout>)> {
        let mut child = cmd
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("run ffmpeg")?;
        let stdout = child.stdout.take();
        let mut err = child.stderr.take().context("ffmpeg stderr")?;
        let stderr = std::thread::spawn(move || {
            let (mut kept, mut buf) = (Vec::new(), [0u8; 8192]);
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let room = STDERR_KEEP.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
            String::from_utf8_lossy(&kept).into_owned()
        });
        let child = Arc::new(Mutex::new(child));
        let (tx, rx) = mpsc::channel::<()>();
        let c = Arc::clone(&child);
        let watchdog = std::thread::spawn(move || match rx.recv_timeout(timeout) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = c.lock().map(|mut c| c.kill());
                true
            }
            _ => false,
        });
        Ok((
            Self {
                child,
                stderr: Some(stderr),
                watchdog: Some((tx, watchdog)),
            },
            stdout,
        ))
    }

    fn kill(&self) {
        if let Ok(mut c) = self.child.lock() {
            if matches!(c.try_wait(), Ok(None)) {
                let _ = c.kill();
            }
        }
    }

    /// Wait for the exit (the watchdog stays armed meanwhile); returns the
    /// exit status and stderr, or an error if the deadline killed it.
    fn finish(mut self, what: &str) -> Result<(ExitStatus, String)> {
        let status = loop {
            let st = self
                .child
                .lock()
                .map_err(|_| anyhow::anyhow!("ffmpeg lock"))?
                .try_wait()?;
            if let Some(st) = st {
                break st;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let timed_out = match self.watchdog.take() {
            Some((tx, h)) => {
                let _ = tx.send(());
                h.join().unwrap_or(false)
            }
            None => false,
        };
        let err = self
            .stderr
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        if timed_out {
            bail!("ffmpeg {what} timed out after {:.0} s (set MORSE_FFMPEG_TIMEOUT_S to allow longer)", ffmpeg_timeout().as_secs_f64());
        }
        Ok((status, err))
    }
}

impl Drop for Supervised {
    fn drop(&mut self) {
        self.kill();
        if let Ok(mut c) = self.child.lock() {
            let _ = c.wait();
        }
        if let Some((tx, h)) = self.watchdog.take() {
            let _ = tx.send(());
            let _ = h.join();
        }
        if let Some(h) = self.stderr.take() {
            let _ = h.join();
        }
    }
}

/// (has video, has audio) from ffmpeg's stream listing.
fn probe(ffmpeg: &Path, file: &Path) -> Result<(bool, bool)> {
    let (p, _) = Supervised::spawn(
        Command::new(ffmpeg)
            .args(["-hide_banner", "-nostdin", "-i"])
            .arg(file)
            .stdout(Stdio::null()),
        ffmpeg_timeout(),
    )?;
    let (_, err) = p.finish("probe")?;
    let streams: Vec<&str> = err
        .lines()
        .filter(|l| l.trim_start().starts_with("Stream #"))
        .collect();
    if streams.is_empty() {
        bail!(
            "ffmpeg cannot read {}: {}",
            file.display(),
            err.lines().last().unwrap_or("")
        );
    }
    // attached cover pictures are video streams too, but not a recording
    let v = streams
        .iter()
        .any(|l| l.contains("Video:") && !l.contains("attached pic"));
    Ok((v, streams.iter().any(|l| l.contains("Audio:"))))
}

fn ffmpeg_video(
    ffmpeg: &Path,
    file: &Path,
    cfg: &DecoderConfig,
) -> Result<morse_decoder::VideoDecode> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-i"])
        .arg(file)
        .args([
            "-map",
            "0:v:0",
            "-pix_fmt",
            "gray",
            "-f",
            "yuv4mpegpipe",
            "-",
        ])
        .stdout(Stdio::piped());
    let (p, stdout) = Supervised::spawn(&mut cmd, ffmpeg_timeout())?;
    let res = decode_y4m(
        stdout.context("ffmpeg stdout")?,
        cfg,
        &VideoConfig::default(),
    );
    if res.is_err() {
        p.kill(); // stopped reading early: do not leave ffmpeg writing
    }
    let (status, err) = p.finish("video decode")?;
    let v = res?;
    if !status.success() {
        bail!("ffmpeg video decode failed: {}", err.trim());
    }
    Ok(v)
}

fn ffmpeg_audio(
    ffmpeg: &Path,
    file: &Path,
    cfg: &DecoderConfig,
    mode: MediumMode,
) -> Result<(Medium, DecodeResult)> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("morse-{}-{nanos}.wav", std::process::id()));
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(file)
        .args([
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            "8000",
            "-c:a",
            "pcm_s16le",
            "-f",
            "wav",
        ])
        .arg(&tmp)
        .stdout(Stdio::null());
    let run =
        Supervised::spawn(&mut cmd, ffmpeg_timeout()).and_then(|(p, _)| p.finish("audio decode"));
    let res = match run {
        Ok((st, _)) if st.success() => read_wav(&tmp)
            .map(|p| decode_pcm_as(&p, cfg, mode))
            .map_err(anyhow::Error::from),
        Ok((_, err)) => Err(anyhow::anyhow!(
            "ffmpeg audio decode failed: {}",
            err.trim()
        )),
        Err(e) => Err(e),
    };
    let _ = std::fs::remove_file(&tmp);
    res
}

/// Decode any supported media file.
pub fn decode_media(file: &Path, cfg: &DecoderConfig, mode: MediumMode) -> Result<MediaDecode> {
    if is_wav(file) {
        let (medium, r) = decode_pcm_as(&read_wav(file)?, cfg, mode);
        return Ok(MediaDecode {
            primary: r.clone(),
            source: "audio",
            video: None,
            tracks: Tracks {
                video: None,
                audio: Some(r),
            },
            medium: Some(medium),
        });
    }
    if is_y4m(file) {
        let v = decode_y4m_file(file, cfg)?;
        return Ok(MediaDecode {
            primary: v.result.clone(),
            source: "video",
            video: Some(v.video),
            tracks: Tracks {
                video: Some(v.result),
                audio: None,
            },
            medium: None,
        });
    }
    let ffmpeg = find_ffmpeg().with_context(|| {
        format!("{} needs ffmpeg to decode (not found in PATH or MORSE_FFMPEG); install it, or convert to .wav / .y4m first", file.display())
    })?;
    let (has_v, has_a) = probe(&ffmpeg, file)?;
    if !has_v && !has_a {
        bail!("{}: no audio or video stream", file.display());
    }
    let v = if has_v {
        Some(ffmpeg_video(&ffmpeg, file, cfg)?)
    } else {
        None
    };
    let (medium, a) = if has_a {
        let (m, r) = ffmpeg_audio(&ffmpeg, file, cfg, mode)?;
        (Some(m), Some(r))
    } else {
        (None, None)
    };
    let use_audio = match (&v, &a) {
        (Some(v), Some(a)) => rank(a) < rank(&v.result),
        (None, Some(_)) => true,
        _ => false,
    };
    let primary = if use_audio {
        a.clone().expect("audio")
    } else {
        v.as_ref().expect("video").result.clone()
    };
    Ok(MediaDecode {
        primary,
        source: if use_audio { "audio" } else { "video" },
        video: v.as_ref().map(|v| v.video.clone()),
        tracks: Tracks {
            video: v.map(|v| v.result),
            audio: a,
        },
        medium,
    })
}
