//! CLI media routing: WAV to the audio path, Y4M to the video front end,
//! other containers (.mp4, .mov, .mkv, ...) through an optional `ffmpeg`
//! subprocess: the first video stream as grey Y4M (piped), the first audio
//! stream as 8 kHz mono WAV. Both tracks are decoded; the better-scored one
//! is the primary result.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};
use morse_decoder::{decode_file, decode_pcm, decode_y4m, decode_y4m_file, is_y4m, read_wav, DecodeResult, DecoderConfig, Status, VideoConfig, VideoMeta};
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
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("wav"))
}

/// `ffmpeg` from `MORSE_FFMPEG`, the `PATH`, or the usual install places.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("MORSE_FFMPEG").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].iter().map(PathBuf::from))
        .map(|d| d.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" }))
        .find(|p| p.is_file())
}

/// (has video, has audio) from ffmpeg's stream listing.
fn probe(ffmpeg: &Path, file: &Path) -> Result<(bool, bool)> {
    let out = Command::new(ffmpeg).args(["-hide_banner", "-nostdin", "-i"]).arg(file).stdin(Stdio::null()).output().context("run ffmpeg")?;
    let err = String::from_utf8_lossy(&out.stderr);
    let streams: Vec<&str> = err.lines().filter(|l| l.trim_start().starts_with("Stream #")).collect();
    if streams.is_empty() {
        bail!("ffmpeg cannot read {}: {}", file.display(), err.lines().last().unwrap_or(""));
    }
    // attached cover pictures are video streams too, but not a recording
    let v = streams.iter().any(|l| l.contains("Video:") && !l.contains("attached pic"));
    Ok((v, streams.iter().any(|l| l.contains("Audio:"))))
}

fn ffmpeg_video(ffmpeg: &Path, file: &Path, cfg: &DecoderConfig) -> Result<morse_decoder::VideoDecode> {
    let mut child = Command::new(ffmpeg)
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(file)
        .args(["-map", "0:v:0", "-pix_fmt", "gray", "-f", "yuv4mpegpipe", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("run ffmpeg")?;
    let stdout = child.stdout.take().context("ffmpeg stdout")?;
    let res = decode_y4m(stdout, cfg, &VideoConfig::default());
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let status = child.wait()?;
    if !status.success() {
        bail!("ffmpeg video decode failed: {}", err.trim());
    }
    Ok(res?)
}

fn ffmpeg_audio(ffmpeg: &Path, file: &Path, cfg: &DecoderConfig) -> Result<DecodeResult> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!("morse-{}-{nanos}.wav", std::process::id()));
    let out = Command::new(ffmpeg)
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(file)
        .args(["-map", "0:a:0", "-ac", "1", "-ar", "8000", "-c:a", "pcm_s16le", "-f", "wav"])
        .arg(&tmp)
        .stdin(Stdio::null())
        .output()
        .context("run ffmpeg")?;
    let res = if out.status.success() { read_wav(&tmp).map(|p| decode_pcm(&p, cfg)).map_err(anyhow::Error::from) } else { Err(anyhow::anyhow!("ffmpeg audio decode failed: {}", String::from_utf8_lossy(&out.stderr).trim())) };
    let _ = std::fs::remove_file(&tmp);
    res
}

/// Decode any supported media file.
pub fn decode_media(file: &Path, cfg: &DecoderConfig) -> Result<MediaDecode> {
    if is_wav(file) {
        let r = decode_file(file, cfg)?;
        return Ok(MediaDecode { primary: r.clone(), source: "audio", video: None, tracks: Tracks { video: None, audio: Some(r) } });
    }
    if is_y4m(file) {
        let v = decode_y4m_file(file, cfg)?;
        return Ok(MediaDecode { primary: v.result.clone(), source: "video", video: Some(v.video), tracks: Tracks { video: Some(v.result), audio: None } });
    }
    let ffmpeg = find_ffmpeg().with_context(|| {
        format!("{} needs ffmpeg to decode (not found in PATH or MORSE_FFMPEG); install it, or convert to .wav / .y4m first", file.display())
    })?;
    let (has_v, has_a) = probe(&ffmpeg, file)?;
    if !has_v && !has_a {
        bail!("{}: no audio or video stream", file.display());
    }
    let v = if has_v { Some(ffmpeg_video(&ffmpeg, file, cfg)?) } else { None };
    let a = if has_a { Some(ffmpeg_audio(&ffmpeg, file, cfg)?) } else { None };
    let use_audio = match (&v, &a) {
        (Some(v), Some(a)) => rank(a) < rank(&v.result),
        (None, Some(_)) => true,
        _ => false,
    };
    let primary = if use_audio { a.clone().expect("audio") } else { v.as_ref().expect("video").result.clone() };
    Ok(MediaDecode { primary, source: if use_audio { "audio" } else { "video" }, video: v.as_ref().map(|v| v.video.clone()), tracks: Tracks { video: v.map(|v| v.result), audio: a } })
}
